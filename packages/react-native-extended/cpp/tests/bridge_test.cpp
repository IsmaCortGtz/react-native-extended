#include "../RnxExtendedBridge.h"
#include "../RnxNativeDownloader.h"

#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <functional>
#include <iostream>
#include <mutex>
#include <queue>
#include <string>
#include <thread>
#include <vector>

namespace {

std::vector<uint8_t> readFile(const std::string& path) {
  std::ifstream in(path, std::ios::binary | std::ios::ate);
  if (!in) {
    return {};
  }
  const auto end = in.tellg();
  in.seekg(0, std::ios::beg);
  std::vector<uint8_t> buf(static_cast<size_t>(end));
  if (!in.read(reinterpret_cast<char*>(buf.data()), end)) {
    return {};
  }
  return buf;
}

/** Single-threaded event loop simulating React Native's JS thread CallInvoker. */
class MockCallInvoker {
 public:
  void invokeAsync(std::function<void()> fn) {
    {
      std::lock_guard<std::mutex> lock(mu_);
      queue_.push(std::move(fn));
    }
    cv_.notify_one();
  }

  void drainUntil(const std::function<bool()>& done, int timeoutMs = 4000) {
    const auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(timeoutMs);
    while (!done()) {
      std::function<void()> task;
      {
        std::unique_lock<std::mutex> lock(mu_);
        if (queue_.empty()) {
          cv_.wait_until(lock, deadline);
        }
        if (!queue_.empty()) {
          task = std::move(queue_.front());
          queue_.pop();
        }
      }
      if (task) {
        task();
      } else if (std::chrono::steady_clock::now() >= deadline) {
        break;
      }
    }
  }

 private:
  std::mutex mu_;
  std::condition_variable cv_;
  std::queue<std::function<void()>> queue_;
};

int fail(const std::string& msg) {
  std::cerr << "bridge_test FAIL: " << msg << "\n";
  return 1;
}

} // namespace

int main(int argc, char** argv) {
  if (argc < 2) {
    return fail("usage: bridge_test <corpus_dir>");
  }
  const std::string corpus = argv[1];
  rnx::RnxExtendedBridge bridge;
  if (bridge.coreVersion().empty()) {
    return fail("coreVersion() was empty");
  }

  MockCallInvoker jsLoop;

  // 1. Streaming ZIP validation from file:// URI with live events.
  {
    std::atomic<bool> done{false};
    std::atomic<int> events{0};
    rnx::JsonOutcome result;
    bridge.validateAndExtractFileAsync(
        "val-ok",
        "file://" + corpus + "/valid_unsigned.zip",
        corpus + "/cpp-staging",
        corpus + "/cpp-dest-ok",
        R"({"appVersion":"1.0.0"})",
        [&](const std::string&) {
          events.fetch_add(1);
          return true;
        },
        [&](rnx::JsonOutcome out) {
          jsLoop.invokeAsync([&, out = std::move(out)]() mutable {
            result = std::move(out);
            done.store(true);
          });
        });
    jsLoop.drainUntil([&] { return done.load(); });
    if (!done.load() || !result.ok || events.load() == 0 ||
        result.json.find("com.example.demo") == std::string::npos) {
      return fail("streaming validation failed: " + result.json);
    }
  }

  // 2. Cooperative mid-stream abort via abortOperation.
  {
    std::atomic<bool> done{false};
    rnx::JsonOutcome result;
    bridge.validateAndExtractFileAsync(
        "val-abort",
        "file://" + corpus + "/valid_unsigned.zip",
        corpus + "/cpp-staging",
        corpus + "/cpp-dest-abort",
        R"({"appVersion":"1.0.0"})",
        [&](const std::string& eventJson) {
          if (eventJson.find(R"("type":"entry")") != std::string::npos) {
            bridge.abortOperation("val-abort");
          }
          return true;
        },
        [&](rnx::JsonOutcome out) {
          jsLoop.invokeAsync([&, out = std::move(out)]() mutable {
            result = std::move(out);
            done.store(true);
          });
        });
    jsLoop.drainUntil([&] { return done.load(); });
    if (!done.load() || result.ok || result.json.find("OPERATION_ABORTED") == std::string::npos) {
      return fail("expected OPERATION_ABORTED, got: " + result.json);
    }
  }

  // Register host functions for WASM tests.
  auto r1 = bridge.registerHostFunction(
      R"({"name":"kv.get","requiredPermission":"kv.read","defaultCodec":"raw","isAsync":true})");
  auto r2 = bridge.registerHostFunction(
      R"({"name":"kv.transform","requiredPermission":"kv.write","defaultCodec":"raw","isAsync":true})");
  if (!r1.ok || !r2.ok) {
    return fail("registerHostFunction failed");
  }

  // 3. Bidirectional async host calls delivered over MockCallInvoker without blocking JS thread.
  {
    const auto chainWasm = readFile(corpus + "/host_chain.wasm");
    if (chainWasm.empty()) {
      return fail("missing host_chain.wasm");
    }
    std::atomic<bool> done{false};
    std::atomic<int> hostCalls{0};
    rnx::InvokeOutcome finalOut;

    const std::vector<uint8_t> seed = {'h', 'i'};
    bridge.invokeBytesAsync(
        "inv-chain",
        R"({"extensionId":"com.example.demo","functionName":"chain","sha256":"cpp-chain"})",
        chainWasm,
        R"({"extensionId":"com.example.demo","effectivePermissions":["kv.read","kv.write"],"codec":"raw","limits":{"maxMemoryPages":16,"maxTableElements":1024,"fuelLimit":1000000,"timeoutMs":3000,"maxPayloadBytes":1048576,"verifyOnLoad":"wasm-only"}})",
        seed,
        [&](uint64_t callId, const std::string&, std::vector<uint8_t>) {
          jsLoop.invokeAsync([&, callId] {
            const int n = hostCalls.fetch_add(1) + 1;
            const std::string replyStr = (n == 1) ? "step-1" : "done-2";
            std::vector<uint8_t> reply(replyStr.begin(), replyStr.end());
            bridge.resolveHostCall(callId, rnx::Codec::Raw, reply);
          });
        },
        [&](rnx::InvokeOutcome out) {
          jsLoop.invokeAsync([&, out = std::move(out)]() mutable {
            finalOut = std::move(out);
            done.store(true);
          });
        });

    jsLoop.drainUntil([&] { return done.load(); });
    const std::string got(finalOut.payload.begin(), finalOut.payload.end());
    if (!done.load() || !finalOut.ok || hostCalls.load() != 2 || got != "done-2") {
      return fail("chained async host call failed: ok=" + std::to_string(finalOut.ok) +
                  " got=" + got + " err=" + finalOut.errorJson);
    }
  }

  // 4. Concurrent counter.wasm calls prove zero state leakage across threads.
  {
    const auto counterWasm = readFile(corpus + "/counter.wasm");
    if (counterWasm.empty()) {
      return fail("missing counter.wasm");
    }
    const int total = 4;
    std::atomic<int> completed{0};
    std::atomic<bool> failed{false};
    for (int i = 0; i < total; ++i) {
      bridge.invokeBytesAsync(
          "cnt-" + std::to_string(i),
          R"({"extensionId":"com.example.demo","functionName":"counter","sha256":"cpp-cnt"})",
          counterWasm,
          R"({"extensionId":"com.example.demo","effectivePermissions":[],"codec":"raw","limits":{"maxMemoryPages":16,"maxTableElements":1024,"fuelLimit":1000000,"timeoutMs":2000,"maxPayloadBytes":1048576,"verifyOnLoad":"wasm-only"}})",
          {},
          nullptr,
          [&](rnx::InvokeOutcome out) {
            if (!out.ok || out.payload.size() != 8) {
              failed.store(true);
            } else {
              uint32_t g = 0;
              uint32_t m = 0;
              std::memcpy(&g, out.payload.data(), 4);
              std::memcpy(&m, out.payload.data() + 4, 4);
              if (g != 1 || m != 1) {
                failed.store(true);
              }
            }
            jsLoop.invokeAsync([&] { completed.fetch_add(1); });
          });
    }
    jsLoop.drainUntil([&] { return completed.load() == total; });
    if (completed.load() != total || failed.load()) {
      return fail("concurrent counter isolation check failed");
    }
  }

  // 5. Timeout when async host call never resolves.
  {
    std::atomic<bool> done{false};
    rnx::InvokeOutcome timeoutOut;
    bridge.invokeBytesAsync(
        "inv-timeout",
        R"({"extensionId":"com.example.demo","functionName":"chain","sha256":"cpp-chain"})",
        {},
        R"({"extensionId":"com.example.demo","effectivePermissions":["kv.read","kv.write"],"codec":"raw","limits":{"maxMemoryPages":16,"maxTableElements":1024,"fuelLimit":1000000,"timeoutMs":150,"maxPayloadBytes":1048576,"verifyOnLoad":"wasm-only"}})",
        {'x'},
        [](uint64_t, const std::string&, std::vector<uint8_t>) {},
        [&](rnx::InvokeOutcome out) {
          jsLoop.invokeAsync([&, out = std::move(out)]() mutable {
            timeoutOut = std::move(out);
            done.store(true);
          });
        });
    jsLoop.drainUntil([&] { return done.load(); });
    if (!done.load() || timeoutOut.ok ||
        timeoutOut.errorJson.find("WASM_TIMEOUT") == std::string::npos) {
      return fail("expected WASM_TIMEOUT, got: " + timeoutOut.errorJson);
    }
  }

  // 6. Full sandbox lifecycle: install -> getAssetUri -> readFile -> invokeInstalled -> tamper -> uninstall.
  {
    const std::string sandbox = corpus + "/cpp-sandbox";
    std::atomic<bool> done{false};
    rnx::JsonOutcome installOut;
    bridge.storageInstallFromFileAsync(
        "inst-1",
        sandbox,
        "file://" + corpus + "/valid_unsigned.zip",
        R"({"appVersion":"1.0.0"})",
        "local://test",
        nullptr,
        [&](rnx::JsonOutcome out) {
          jsLoop.invokeAsync([&, out = std::move(out)]() mutable {
            installOut = std::move(out);
            done.store(true);
          });
        });
    jsLoop.drainUntil([&] { return done.load(); });
    if (!done.load() || !installOut.ok ||
        installOut.json.find("com.example.demo") == std::string::npos) {
      return fail("storageInstallFromFileAsync failed: " + installOut.json);
    }

    auto uriRes = bridge.storageGetAssetUri(
        sandbox,
        "com.example.demo",
        "assets/hello.txt",
        "all");
    if (!uriRes.ok || uriRes.json.find("file://") == std::string::npos) {
      return fail("storageGetAssetUri failed: " + uriRes.json);
    }

    auto assetBytes = bridge.storageReadFile(
        sandbox,
        "com.example.demo",
        "assets/hello.txt",
        "asset",
        "all");
    const std::string assetText(assetBytes.bytes.begin(), assetBytes.bytes.end());
    if (!assetBytes.ok || assetText != "hello-v1") {
      return fail("storageReadFile failed: " + assetBytes.errorJson);
    }

    // Invoke installed echo function.
    done.store(false);
    rnx::InvokeOutcome echoOut;
    const std::string reqBody = R"({"hello":"sandbox"})";
    bridge.invokeInstalledAsync(
        "inst-echo",
        sandbox,
        "com.example.demo",
        "echo",
        R"({"codec":"json","limits":{"maxMemoryPages":16,"maxTableElements":1024,"fuelLimit":1000000,"timeoutMs":2000,"maxPayloadBytes":1048576,"verifyOnLoad":"wasm-only"}})",
        std::vector<uint8_t>(reqBody.begin(), reqBody.end()),
        nullptr,
        [&](rnx::InvokeOutcome out) {
          jsLoop.invokeAsync([&, out = std::move(out)]() mutable {
            echoOut = std::move(out);
            done.store(true);
          });
        });
    jsLoop.drainUntil([&] { return done.load(); });
    const std::string echoText(echoOut.payload.begin(), echoOut.payload.end());
    if (!done.load() || !echoOut.ok || echoText != reqBody) {
      return fail("invokeInstalledAsync echo failed: " + echoOut.errorJson);
    }

    // Parse activeSlot from installOut JSON to tamper the stored .wasm file on disk.
    const std::string slotKey = R"("activeSlot":")";
    const auto pos = installOut.json.find(slotKey);
    if (pos == std::string::npos) {
      return fail("missing activeSlot in record JSON");
    }
    const auto start = pos + slotKey.size();
    const auto end = installOut.json.find('"', start);
    const std::string slot = installOut.json.substr(start, end - start);

    // Find extension directory under sandbox/extensions/<dir>/<slot>/wasm/echo.wasm.
    const std::string uriKey = R"("uri":"file://)";
    const auto upos = uriRes.json.find(uriKey);
    const auto ustart = upos + uriKey.size();
    const auto uend = uriRes.json.find("/assets/hello.txt", ustart);
    const std::string slotPath = uriRes.json.substr(ustart, uend - ustart);
    {
      std::ofstream tamper(slotPath + "/wasm/echo.wasm", std::ios::binary | std::ios::trunc);
      tamper << "corrupted";
    }
    (void)slot;

    // Warm cache MUST still reject tampered .wasm with STORAGE_CORRUPTED (1410).
    done.store(false);
    rnx::InvokeOutcome tamperOut;
    bridge.invokeInstalledAsync(
        "inst-echo-tamper",
        sandbox,
        "com.example.demo",
        "echo",
        R"({"codec":"json","limits":{"maxMemoryPages":16,"maxTableElements":1024,"fuelLimit":1000000,"timeoutMs":2000,"maxPayloadBytes":1048576,"verifyOnLoad":"wasm-only"}})",
        std::vector<uint8_t>(reqBody.begin(), reqBody.end()),
        nullptr,
        [&](rnx::InvokeOutcome out) {
          jsLoop.invokeAsync([&, out = std::move(out)]() mutable {
            tamperOut = std::move(out);
            done.store(true);
          });
        });
    jsLoop.drainUntil([&] { return done.load(); });
    if (!done.load() || tamperOut.ok ||
        tamperOut.errorJson.find("STORAGE_CORRUPTED") == std::string::npos) {
      return fail("expected STORAGE_CORRUPTED on tampered wasm, got: " + tamperOut.errorJson);
    }

    auto unRes = bridge.storageUninstall(sandbox, "com.example.demo");
    if (!unRes.ok) {
      return fail("storageUninstall failed: " + unRes.json);
    }
    auto getAfter = bridge.storageGet(sandbox, "com.example.demo");
    if (!getAfter.ok || getAfter.json != "null") {
      return fail("expected null record after uninstall, got: " + getAfter.json);
    }
  }

  // 7. Two-phase byte staging: validateAndExtractBytesAsync -> cleanup -> re-stage -> commit.
  {
    const auto zipBytes = readFile(corpus + "/valid_unsigned.zip");
    if (zipBytes.empty()) {
      return fail("missing valid_unsigned.zip");
    }
    const std::string sandbox = corpus + "/cpp-staged-sandbox";
    const std::string stagingRoot = sandbox + "/staging";
    const std::string dropDir = stagingRoot + "/stage-drop";
    const std::string commitDir = stagingRoot + "/stage-commit";

    std::atomic<bool> done{false};
    rnx::JsonOutcome stageOut;
    bridge.validateAndExtractBytesAsync(
        "stage-bytes-drop",
        zipBytes,
        stagingRoot,
        dropDir,
        R"({"appVersion":"1.0.0"})",
        nullptr,
        [&](rnx::JsonOutcome out) {
          jsLoop.invokeAsync([&, out = std::move(out)]() mutable {
            stageOut = std::move(out);
            done.store(true);
          });
        });
    jsLoop.drainUntil([&] { return done.load(); });
    if (!done.load() || !stageOut.ok) {
      return fail("validateAndExtractBytesAsync (drop) failed: " + stageOut.json);
    }
    auto cleanRes = bridge.storageCleanupStaged(sandbox, dropDir);
    if (!cleanRes.ok) {
      return fail("storageCleanupStaged failed: " + cleanRes.json);
    }

    done.store(false);
    stageOut = {};
    bridge.validateAndExtractBytesAsync(
        "stage-bytes-commit",
        zipBytes,
        stagingRoot,
        commitDir,
        R"({"appVersion":"1.0.0"})",
        nullptr,
        [&](rnx::JsonOutcome out) {
          jsLoop.invokeAsync([&, out = std::move(out)]() mutable {
            stageOut = std::move(out);
            done.store(true);
          });
        });
    jsLoop.drainUntil([&] { return done.load(); });
    if (!done.load() || !stageOut.ok) {
      return fail("validateAndExtractBytesAsync (commit) failed: " + stageOut.json);
    }
    auto commitRes =
        bridge.storageCommitStaged(sandbox, commitDir, stageOut.json, "bytes://cpp-test");
    if (!commitRes.ok || commitRes.json.find("com.example.demo") == std::string::npos) {
      return fail("storageCommitStaged failed: " + commitRes.json);
    }
    auto getCommitted = bridge.storageGet(sandbox, "com.example.demo");
    if (!getCommitted.ok || getCommitted.json.find("com.example.demo") == std::string::npos) {
      return fail("storageGet after commitStaged failed: " + getCommitted.json);
    }
  }

  // 7. Native streaming downloader registration, progress, maxBytes, abort, and cleanup.
  {
    const std::string dlPath = corpus + "/cpp-mock-download.zip";
    rnx::setPlatformDownloader(
        [](const rnx::DownloadRequest& req,
           const rnx::DownloadProgressCallback& onProgress) -> rnx::DownloadResult {
          std::ofstream out(req.destPath, std::ios::binary | std::ios::trunc);
          if (!out) {
            rnx::DownloadResult r;
            r.ok = false;
            r.errorJson = rnx::formatDownloadErrorJson("RNX_E_IO", "Failed to open dest");
            return r;
          }
          const std::string chunk(1024, 'A');
          uint64_t written = 0;
          for (int i = 0; i < 4; ++i) {
            written += chunk.size();
            if (req.maxBytes > 0 && written > req.maxBytes) {
              rnx::DownloadResult r;
              r.ok = false;
              r.errorJson = rnx::formatDownloadErrorJson("RNX_E_LIMIT_EXCEEDED", "Too large");
              return r;
            }
            out.write(chunk.data(), static_cast<std::streamsize>(chunk.size()));
            if (!onProgress(written, 4096)) {
              rnx::DownloadResult r;
              r.ok = false;
              r.errorJson = rnx::formatDownloadErrorJson("RNX_E_ABORTED", "Aborted");
              return r;
            }
          }
          out.close();
          rnx::DownloadResult r;
          r.ok = true;
          r.statusCode = 200;
          r.bytesWritten = written;
          r.totalBytes = 4096;
          return r;
        });

    if (!bridge.hasNativeDownloader()) {
      return fail("expected hasNativeDownloader() == true");
    }

    // 7a. Success with progress events.
    std::atomic<bool> done{false};
    std::atomic<int> progressEvents{0};
    rnx::JsonOutcome dlOut;
    bridge.downloadToFileAsync(
        "dl-ok",
        "https://example.com/demo.zip",
        dlPath,
        R"({"maxBytes":8192,"timeoutMs":5000})",
        [&](const std::string& ev) {
          if (ev.find("\"downloadProgress\"") != std::string::npos) {
            progressEvents.fetch_add(1);
          }
          return true;
        },
        [&](rnx::JsonOutcome out) {
          jsLoop.invokeAsync([&, out = std::move(out)]() mutable {
            dlOut = std::move(out);
            done.store(true);
          });
        });
    jsLoop.drainUntil([&] { return done.load(); });
    if (!done.load() || !dlOut.ok || progressEvents.load() != 4) {
      return fail("downloadToFileAsync success failed: " + dlOut.json);
    }
    if (!bridge.removeTempFile(dlPath)) {
      return fail("removeTempFile failed");
    }

    // 7b. maxBytes enforcement removes partial file.
    done.store(false);
    bridge.downloadToFileAsync(
        "dl-too-big",
        "https://example.com/big.zip",
        dlPath,
        R"({"maxBytes":2048,"timeoutMs":5000})",
        nullptr,
        [&](rnx::JsonOutcome out) {
          jsLoop.invokeAsync([&, out = std::move(out)]() mutable {
            dlOut = std::move(out);
            done.store(true);
          });
        });
    jsLoop.drainUntil([&] { return done.load(); });
    if (!done.load() || dlOut.ok || dlOut.json.find("RNX_E_LIMIT_EXCEEDED") == std::string::npos) {
      return fail("downloadToFileAsync maxBytes failed: " + dlOut.json);
    }
    if (std::ifstream(dlPath).good()) {
      return fail("partial temp file was not cleaned up on maxBytes error");
    }

    // 7c. Abort via event callback returning false.
    done.store(false);
    progressEvents.store(0);
    bridge.downloadToFileAsync(
        "dl-abort",
        "https://example.com/abort.zip",
        dlPath,
        R"({"maxBytes":8192,"timeoutMs":5000})",
        [&](const std::string&) {
          return progressEvents.fetch_add(1) == 0; // abort on 2nd chunk
        },
        [&](rnx::JsonOutcome out) {
          jsLoop.invokeAsync([&, out = std::move(out)]() mutable {
            dlOut = std::move(out);
            done.store(true);
          });
        });
    jsLoop.drainUntil([&] { return done.load(); });
    if (!done.load() || dlOut.ok || dlOut.json.find("RNX_E_ABORTED") == std::string::npos) {
      return fail("downloadToFileAsync abort failed: " + dlOut.json);
    }
    if (std::ifstream(dlPath).good()) {
      return fail("partial temp file was not cleaned up on abort");
    }

    rnx::setPlatformDownloader(nullptr);
  }

  std::cout << "bridge_test PASS\n";
  return 0;
}
