#pragma once

#include <cstdint>
#include <functional>
#include <memory>
#include <string>
#include <unordered_map>
#include <vector>

namespace rnx {

/** Envelope codec identifiers matching `rnx_ffi.h` and `docs/spec/abi.md`. */
enum class Codec : uint8_t {
  Raw = 0,
  Msgpack = 1,
  Json = 2,
};

/** Result of a synchronous JSON call returning either payload JSON or wire error JSON. */
struct JsonOutcome {
  bool ok = false;
  std::string json;
};

/** Result of a synchronous binary call returning raw bytes or wire error JSON. */
struct BytesOutcome {
  bool ok = false;
  std::vector<uint8_t> bytes;
  std::string errorJson;
};

/** Result delivered when a background WASM invocation finishes. */
struct InvokeOutcome {
  bool ok = false;
  Codec codec = Codec::Json;
  std::vector<uint8_t> payload;
  std::string metaJson;
  std::string errorJson;
};

using ValidationEventHandler = std::function<bool(const std::string& eventJson)>;
using JsonCompletionHandler = std::function<void(JsonOutcome outcome)>;
using HostCallHandler = std::function<void(
    uint64_t callId,
    const std::string& metaJson,
    std::vector<uint8_t> payload)>;
using InvokeCompletionHandler = std::function<void(InvokeOutcome outcome)>;

/**
 * Pure C++20 RAII wrapper over `rnx_ffi.h` with zero React Native header dependency.
 * Safe to invoke from the JS thread: validation and WASM execution always run on
 * dedicated Rust worker threads and never block the caller.
 */
class RnxExtendedBridge {
 public:
  RnxExtendedBridge();
  ~RnxExtendedBridge();

  RnxExtendedBridge(const RnxExtendedBridge&) = delete;
  RnxExtendedBridge& operator=(const RnxExtendedBridge&) = delete;
  RnxExtendedBridge(RnxExtendedBridge&&) = default;
  RnxExtendedBridge& operator=(RnxExtendedBridge&&) = default;

  /** Returns the underlying `rnx-core` version string. */
  std::string coreVersion() const;

  /** Registers a host function spec JSON under `"rnx_host"`. */
  JsonOutcome registerHostFunction(const std::string& specJson);

  /** Validates, compiles, and caches a `.wasm` module under `keyJson`. */
  JsonOutcome compileModule(const std::string& keyJson, const std::vector<uint8_t>& wasmBytes);

  /** Evicts all cached compiled modules for `extensionId`. */
  void invalidateExtension(const std::string& extensionId);

  /** Cooperatively aborts an active validation or WASM invocation by operation ID. */
  bool abortOperation(const std::string& operationId);

  /** Streams, validates, verifies, and atomically extracts a `.zip` file on a worker thread. */
  void validateAndExtractFileAsync(
      const std::string& operationId,
      const std::string& zipPath,
      const std::string& stagingRoot,
      const std::string& destDir,
      const std::string& optionsJson,
      ValidationEventHandler onEvent,
      JsonCompletionHandler onComplete);

  /** Validates, verifies, and atomically extracts an in-memory `.zip` buffer on a worker thread. */
  void validateAndExtractBytesAsync(
      const std::string& operationId,
      const std::vector<uint8_t>& zipBytes,
      const std::string& stagingRoot,
      const std::string& destDir,
      const std::string& optionsJson,
      ValidationEventHandler onEvent,
      JsonCompletionHandler onComplete);

  /** Promotes a previously staged directory into an active extension slot in `sandboxRoot`. */
  JsonOutcome storageCommitStaged(
      const std::string& sandboxRoot,
      const std::string& stagedDir,
      const std::string& summaryJson,
      const std::string& source);

  /** Deletes a staged directory strictly inside `<sandboxRoot>/staging`. Idempotent. */
  JsonOutcome storageCleanupStaged(
      const std::string& sandboxRoot,
      const std::string& stagedDir);

  /** Executes a WASM function on a dedicated Rust worker thread. */
  void invokeBytesAsync(
      const std::string& operationId,
      const std::string& keyJson,
      const std::vector<uint8_t>& wasmBytes,
      const std::string& requestJson,
      const std::vector<uint8_t>& payload,
      HostCallHandler onHostCall,
      InvokeCompletionHandler onComplete);

  /** Resolves a suspended host call identified by `callId`. */
  bool resolveHostCall(uint64_t callId, Codec codec, const std::vector<uint8_t>& payload);

  /** Rejects a suspended host call identified by `callId` with wire error JSON. */
  bool rejectHostCall(uint64_t callId, const std::string& errorJson);

  /** Atomically validates, extracts, and installs `zipPath` into `sandboxRoot`. */
  void storageInstallFromFileAsync(
      const std::string& operationId,
      const std::string& sandboxRoot,
      const std::string& zipPath,
      const std::string& optionsJson,
      const std::string& source,
      ValidationEventHandler onEvent,
      JsonCompletionHandler onComplete);

  /** Lists all installed extension records in `sandboxRoot`. */
  JsonOutcome storageList(const std::string& sandboxRoot);

  /** Returns the installed record JSON for `extensionId`, or `"null"`. */
  JsonOutcome storageGet(const std::string& sandboxRoot, const std::string& extensionId);

  /** Enables or disables an installed extension in `sandboxRoot`. */
  JsonOutcome storageSetEnabled(
      const std::string& sandboxRoot,
      const std::string& extensionId,
      bool enabled);

  /** Verifies stored files for `extensionId` according to `verifyOnLoad`. */
  JsonOutcome storageVerifyExtension(
      const std::string& sandboxRoot,
      const std::string& extensionId,
      const std::string& verifyOnLoad);

  /** Returns `{"uri":"file://..."}` for a declared asset path. */
  JsonOutcome storageGetAssetUri(
      const std::string& sandboxRoot,
      const std::string& extensionId,
      const std::string& relPath,
      const std::string& verifyOnLoad);

  /** Reads an `"asset"` or `"wasm"` file from sandbox storage. */
  BytesOutcome storageReadFile(
      const std::string& sandboxRoot,
      const std::string& extensionId,
      const std::string& relPath,
      const std::string& kind,
      const std::string& verifyOnLoad);

  /** Removes an installed extension from sandbox storage and evicts cached modules. */
  JsonOutcome storageUninstall(const std::string& sandboxRoot, const std::string& extensionId);

  /** Returns `true` if a platform-native streaming HTTP downloader is registered. */
  bool hasNativeDownloader() const;

  /**
   * Streams `url` to `destPath` on a background thread using the registered platform downloader
   * (iOS `NSURLSession` / Android `HttpURLConnection`). Emits `downloadProgress` events via
   * `onEvent` and respects `abortOperation(operationId)`.
   */
  void downloadToFileAsync(
      const std::string& operationId,
      const std::string& url,
      const std::string& destPath,
      const std::string& optionsJson,
      ValidationEventHandler onEvent,
      JsonCompletionHandler onComplete);

  /** Removes a temporary downloaded archive file. Idempotent. */
  bool removeTempFile(const std::string& path);

  /** Invokes an installed extension function on a dedicated Rust worker thread. */
  void invokeInstalledAsync(
      const std::string& operationId,
      const std::string& sandboxRoot,
      const std::string& extensionId,
      const std::string& functionName,
      const std::string& requestJson,
      const std::vector<uint8_t>& payload,
      HostCallHandler onHostCall,
      InvokeCompletionHandler onComplete);

  struct State;

 private:
  std::shared_ptr<State> state_;
};

} // namespace rnx
