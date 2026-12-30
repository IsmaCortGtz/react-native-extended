#include "RnxExtendedBridge.h"

#include "RnxNativeDownloader.h"
#include "include/rnx_ffi.h"

#include <atomic>
#include <cstdio>
#include <filesystem>
#include <mutex>
#include <sstream>
#include <thread>
#include <utility>

namespace rnx {

namespace {

std::string takeOwnedString(char* ptr) {
  if (ptr == nullptr) {
    return {};
  }
  std::string out(ptr);
  rnx_string_free(ptr);
  return out;
}

JsonOutcome consumeJsonResult(RnxJsonResult res) {
  JsonOutcome out;
  out.ok = res.ok;
  if (res.json != nullptr) {
    out.json.assign(res.json);
  }
  rnx_json_result_free(&res);
  return out;
}

BytesOutcome consumeBytesResult(RnxBytesResult res) {
  BytesOutcome out;
  out.ok = res.ok;
  if (res.data.ptr != nullptr && res.data.len > 0) {
    out.bytes.assign(res.data.ptr, res.data.ptr + res.data.len);
  }
  if (res.error_json != nullptr) {
    out.errorJson.assign(res.error_json);
  }
  rnx_bytes_result_free(&res);
  return out;
}

Codec codecFromByte(uint8_t value) {
  switch (value) {
    case RNX_CODEC_RAW:
      return Codec::Raw;
    case RNX_CODEC_MSGPACK:
      return Codec::Msgpack;
    default:
      return Codec::Json;
  }
}

} // namespace

namespace {

std::mutex& downloaderMutex() {
  static std::mutex mu;
  return mu;
}

PlatformDownloaderFn& downloaderStorage() {
  static PlatformDownloaderFn fn;
  return fn;
}

std::string jsonEscape(const std::string& input) {
  std::string out;
  out.reserve(input.size() + 8);
  for (char c : input) {
    switch (c) {
      case '"':
        out += "\\\"";
        break;
      case '\\':
        out += "\\\\";
        break;
      case '\b':
        out += "\\b";
        break;
      case '\f':
        out += "\\f";
        break;
      case '\n':
        out += "\\n";
        break;
      case '\r':
        out += "\\r";
        break;
      case '\t':
        out += "\\t";
        break;
      default:
        out += c;
        break;
    }
  }
  return out;
}

uint64_t extractJsonUInt64(const std::string& json, const std::string& key, uint64_t fallback) {
  const std::string token = "\"" + key + "\"";
  const auto pos = json.find(token);
  if (pos == std::string::npos) {
    return fallback;
  }
  auto colon = json.find(':', pos + token.size());
  if (colon == std::string::npos) {
    return fallback;
  }
  size_t i = colon + 1;
  while (i < json.size() && (json[i] == ' ' || json[i] == '\t' || json[i] == '\n' || json[i] == '\r')) {
    ++i;
  }
  if (i >= json.size() || json[i] < '0' || json[i] > '9') {
    return fallback;
  }
  uint64_t val = 0;
  while (i < json.size() && json[i] >= '0' && json[i] <= '9') {
    val = val * 10 + static_cast<uint64_t>(json[i] - '0');
    ++i;
  }
  return val;
}

std::vector<std::pair<std::string, std::string>> extractJsonHeaders(const std::string& json) {
  std::vector<std::pair<std::string, std::string>> headers;
  const std::string token = "\"headers\"";
  const auto pos = json.find(token);
  if (pos == std::string::npos) {
    return headers;
  }
  auto openBrace = json.find('{', pos + token.size());
  if (openBrace == std::string::npos) {
    return headers;
  }
  size_t i = openBrace + 1;
  auto readQuoted = [&](std::string& out) -> bool {
    while (i < json.size() && (json[i] == ' ' || json[i] == '\t' || json[i] == '\n' || json[i] == '\r' || json[i] == ',')) {
      ++i;
    }
    if (i >= json.size() || json[i] != '"') {
      return false;
    }
    ++i;
    out.clear();
    while (i < json.size() && json[i] != '"') {
      if (json[i] == '\\' && i + 1 < json.size()) {
        ++i;
        out += json[i];
      } else {
        out += json[i];
      }
      ++i;
    }
    if (i >= json.size()) {
      return false;
    }
    ++i;
    return true;
  };
  while (i < json.size()) {
    while (i < json.size() && (json[i] == ' ' || json[i] == '\t' || json[i] == '\n' || json[i] == '\r' || json[i] == ',')) {
      ++i;
    }
    if (i >= json.size() || json[i] == '}') {
      break;
    }
    std::string k;
    std::string v;
    if (!readQuoted(k)) {
      break;
    }
    while (i < json.size() && (json[i] == ' ' || json[i] == '\t' || json[i] == '\n' || json[i] == '\r')) {
      ++i;
    }
    if (i >= json.size() || json[i] != ':') {
      break;
    }
    ++i;
    if (!readQuoted(v)) {
      break;
    }
    headers.emplace_back(std::move(k), std::move(v));
  }
  return headers;
}

} // namespace

void setPlatformDownloader(PlatformDownloaderFn downloader) {
  std::lock_guard<std::mutex> lock(downloaderMutex());
  downloaderStorage() = std::move(downloader);
}

bool hasPlatformDownloader() {
  std::lock_guard<std::mutex> lock(downloaderMutex());
  return static_cast<bool>(downloaderStorage());
}

std::string formatDownloadErrorJson(
    const std::string& code,
    const std::string& message,
    bool retryable) {
  return std::string("{\"code\":\"") + jsonEscape(code) +
      "\",\"message\":\"" + jsonEscape(message) +
      "\",\"stage\":\"repository-fetch\",\"retryable\":" +
      (retryable ? "true" : "false") + "}";
}

DownloadResult runPlatformDownload(
    const DownloadRequest& request,
    const DownloadProgressCallback& onProgress) {
  PlatformDownloaderFn fn;
  {
    std::lock_guard<std::mutex> lock(downloaderMutex());
    fn = downloaderStorage();
  }
  if (!fn) {
    DownloadResult res;
    res.ok = false;
    res.errorJson = formatDownloadErrorJson(
        "RNX_E_UNAVAILABLE",
        "No platform-native streaming downloader is registered");
    return res;
  }
  return fn(request, onProgress);
}

bool removeTempFileAtPath(const std::string& path) {
  if (path.empty()) {
    return true;
  }
  std::string normalized = path;
  if (normalized.rfind("file://", 0) == 0) {
    normalized = normalized.substr(7);
  }
  std::error_code ec;
  const bool removed = std::filesystem::remove(normalized, ec);
  return !ec || removed;
}

struct RnxExtendedBridge::State {
  RnxRuntimeHandle* runtime = nullptr;
  std::mutex abortsMutex;
  std::unordered_map<std::string, RnxAbortHandle*> activeAborts;
  std::unordered_map<std::string, std::shared_ptr<std::atomic<bool>>> activeDownloadAborts;

  State() : runtime(rnx_runtime_new()) {}

  ~State() {
    {
      std::lock_guard<std::mutex> lock(abortsMutex);
      for (auto& kv : activeAborts) {
        rnx_abort_trigger(kv.second);
        rnx_abort_free(kv.second);
      }
      activeAborts.clear();
      for (auto& kv : activeDownloadAborts) {
        kv.second->store(true, std::memory_order_release);
      }
      activeDownloadAborts.clear();
    }
    if (runtime != nullptr) {
      rnx_runtime_free(runtime);
      runtime = nullptr;
    }
  }

  RnxAbortHandle* registerAbort(const std::string& operationId) {
    if (operationId.empty()) {
      return nullptr;
    }
    RnxAbortHandle* handle = rnx_abort_new();
    RnxAbortHandle* previous = nullptr;
    {
      std::lock_guard<std::mutex> lock(abortsMutex);
      auto it = activeAborts.find(operationId);
      if (it != activeAborts.end()) {
        previous = it->second;
        it->second = handle;
      } else {
        activeAborts.emplace(operationId, handle);
      }
    }
    if (previous != nullptr) {
      rnx_abort_trigger(previous);
      rnx_abort_free(previous);
    }
    return handle;
  }

  bool triggerAbort(const std::string& operationId) {
    std::lock_guard<std::mutex> lock(abortsMutex);
    bool found = false;
    auto it = activeAborts.find(operationId);
    if (it != activeAborts.end()) {
      rnx_abort_trigger(it->second);
      found = true;
    }
    auto dit = activeDownloadAborts.find(operationId);
    if (dit != activeDownloadAborts.end()) {
      dit->second->store(true, std::memory_order_release);
      found = true;
    }
    return found;
  }

  std::shared_ptr<std::atomic<bool>> registerDownloadAbort(const std::string& operationId) {
    auto flag = std::make_shared<std::atomic<bool>>(false);
    if (operationId.empty()) {
      return flag;
    }
    std::lock_guard<std::mutex> lock(abortsMutex);
    auto it = activeDownloadAborts.find(operationId);
    if (it != activeDownloadAborts.end()) {
      it->second->store(true, std::memory_order_release);
      it->second = flag;
    } else {
      activeDownloadAborts.emplace(operationId, flag);
    }
    return flag;
  }

  void unregisterDownloadAbort(
      const std::string& operationId,
      const std::shared_ptr<std::atomic<bool>>& expected) {
    if (operationId.empty() || !expected) {
      return;
    }
    std::lock_guard<std::mutex> lock(abortsMutex);
    auto it = activeDownloadAborts.find(operationId);
    if (it != activeDownloadAborts.end() && it->second == expected) {
      activeDownloadAborts.erase(it);
    }
  }

  void unregisterAbort(const std::string& operationId, RnxAbortHandle* expected) {
    if (operationId.empty() || expected == nullptr) {
      return;
    }
    RnxAbortHandle* toFree = nullptr;
    {
      std::lock_guard<std::mutex> lock(abortsMutex);
      auto it = activeAborts.find(operationId);
      if (it != activeAborts.end() && it->second == expected) {
        toFree = it->second;
        activeAborts.erase(it);
      }
    }
    if (toFree != nullptr) {
      rnx_abort_free(toFree);
    }
  }
};

namespace {

struct ValidateAsyncContext {
  std::shared_ptr<RnxExtendedBridge::State> state;
  std::string operationId;
  RnxAbortHandle* abortHandle = nullptr;
  ValidationEventHandler onEvent;
  JsonCompletionHandler onComplete;

  static bool eventTrampoline(const char* eventJson, void* userData) {
    auto* ctx = static_cast<ValidateAsyncContext*>(userData);
    if (!ctx->onEvent || eventJson == nullptr) {
      return true;
    }
    return ctx->onEvent(std::string(eventJson));
  }

  static void completeTrampoline(void* userData, bool ok, const char* json) {
    std::unique_ptr<ValidateAsyncContext> ctx(static_cast<ValidateAsyncContext*>(userData));
    ctx->state->unregisterAbort(ctx->operationId, ctx->abortHandle);
    if (ctx->onComplete) {
      JsonOutcome out;
      out.ok = ok;
      if (json != nullptr) {
        out.json.assign(json);
      }
      ctx->onComplete(std::move(out));
    }
  }
};

struct InvokeAsyncContext {
  std::shared_ptr<RnxExtendedBridge::State> state;
  std::string operationId;
  RnxAbortHandle* abortHandle = nullptr;
  HostCallHandler onHostCall;
  InvokeCompletionHandler onComplete;

  static void hostCallTrampoline(
      void* userData,
      uint64_t callId,
      const char* metaJson,
      const uint8_t* payloadPtr,
      size_t payloadLen) {
    auto* ctx = static_cast<InvokeAsyncContext*>(userData);
    if (!ctx->onHostCall) {
      return;
    }
    std::string meta = (metaJson != nullptr) ? std::string(metaJson) : "{}";
    std::vector<uint8_t> bytes;
    if (payloadPtr != nullptr && payloadLen > 0) {
      bytes.assign(payloadPtr, payloadPtr + payloadLen);
    }
    ctx->onHostCall(callId, meta, std::move(bytes));
  }

  static void completeTrampoline(
      void* userData,
      bool ok,
      uint8_t codec,
      const uint8_t* payloadPtr,
      size_t payloadLen,
      const char* metaJson,
      const char* errorJson) {
    std::unique_ptr<InvokeAsyncContext> ctx(static_cast<InvokeAsyncContext*>(userData));
    ctx->state->unregisterAbort(ctx->operationId, ctx->abortHandle);
    if (ctx->onComplete) {
      InvokeOutcome out;
      out.ok = ok;
      out.codec = codecFromByte(codec);
      if (payloadPtr != nullptr && payloadLen > 0) {
        out.payload.assign(payloadPtr, payloadPtr + payloadLen);
      }
      if (metaJson != nullptr) {
        out.metaJson.assign(metaJson);
      }
      if (errorJson != nullptr) {
        out.errorJson.assign(errorJson);
      }
      ctx->onComplete(std::move(out));
    }
  }
};

} // namespace

RnxExtendedBridge::RnxExtendedBridge() : state_(std::make_shared<State>()) {}

RnxExtendedBridge::~RnxExtendedBridge() = default;

std::string RnxExtendedBridge::coreVersion() const {
  return takeOwnedString(rnx_core_version());
}

JsonOutcome RnxExtendedBridge::registerHostFunction(const std::string& specJson) {
  return consumeJsonResult(
      rnx_runtime_register_host_function(state_->runtime, specJson.c_str()));
}

JsonOutcome RnxExtendedBridge::compileModule(
    const std::string& keyJson,
    const std::vector<uint8_t>& wasmBytes) {
  return consumeJsonResult(rnx_runtime_compile_module(
      state_->runtime,
      keyJson.c_str(),
      wasmBytes.empty() ? nullptr : wasmBytes.data(),
      wasmBytes.size()));
}

void RnxExtendedBridge::invalidateExtension(const std::string& extensionId) {
  rnx_runtime_invalidate_extension(state_->runtime, extensionId.c_str());
}

bool RnxExtendedBridge::abortOperation(const std::string& operationId) {
  return state_->triggerAbort(operationId);
}

void RnxExtendedBridge::validateAndExtractFileAsync(
    const std::string& operationId,
    const std::string& zipPath,
    const std::string& stagingRoot,
    const std::string& destDir,
    const std::string& optionsJson,
    ValidationEventHandler onEvent,
    JsonCompletionHandler onComplete) {
  RnxAbortHandle* abortHandle = state_->registerAbort(operationId);
  auto ctx = std::make_unique<ValidateAsyncContext>();
  ctx->state = state_;
  ctx->operationId = operationId;
  ctx->abortHandle = abortHandle;
  ctx->onEvent = std::move(onEvent);
  ctx->onComplete = std::move(onComplete);

  ValidateAsyncContext* raw = ctx.release();
  rnx_validate_and_extract_file_async(
      zipPath.c_str(),
      stagingRoot.c_str(),
      destDir.c_str(),
      optionsJson.c_str(),
      abortHandle,
      &ValidateAsyncContext::eventTrampoline,
      &ValidateAsyncContext::completeTrampoline,
      raw);
}

void RnxExtendedBridge::validateAndExtractBytesAsync(
    const std::string& operationId,
    const std::vector<uint8_t>& zipBytes,
    const std::string& stagingRoot,
    const std::string& destDir,
    const std::string& optionsJson,
    ValidationEventHandler onEvent,
    JsonCompletionHandler onComplete) {
  RnxAbortHandle* abortHandle = state_->registerAbort(operationId);
  auto ctx = std::make_unique<ValidateAsyncContext>();
  ctx->state = state_;
  ctx->operationId = operationId;
  ctx->abortHandle = abortHandle;
  ctx->onEvent = std::move(onEvent);
  ctx->onComplete = std::move(onComplete);

  ValidateAsyncContext* raw = ctx.release();
  rnx_validate_and_extract_bytes_async(
      zipBytes.empty() ? nullptr : zipBytes.data(),
      zipBytes.size(),
      stagingRoot.c_str(),
      destDir.c_str(),
      optionsJson.c_str(),
      abortHandle,
      &ValidateAsyncContext::eventTrampoline,
      &ValidateAsyncContext::completeTrampoline,
      raw);
}

JsonOutcome RnxExtendedBridge::storageCommitStaged(
    const std::string& sandboxRoot,
    const std::string& stagedDir,
    const std::string& summaryJson,
    const std::string& source) {
  return consumeJsonResult(rnx_storage_commit_staged(
      sandboxRoot.c_str(),
      state_->runtime,
      stagedDir.c_str(),
      summaryJson.c_str(),
      source.empty() ? nullptr : source.c_str()));
}

JsonOutcome RnxExtendedBridge::storageCleanupStaged(
    const std::string& sandboxRoot,
    const std::string& stagedDir) {
  return consumeJsonResult(rnx_storage_cleanup_staged(
      sandboxRoot.c_str(),
      stagedDir.c_str()));
}

void RnxExtendedBridge::invokeBytesAsync(
    const std::string& operationId,
    const std::string& keyJson,
    const std::vector<uint8_t>& wasmBytes,
    const std::string& requestJson,
    const std::vector<uint8_t>& payload,
    HostCallHandler onHostCall,
    InvokeCompletionHandler onComplete) {
  RnxAbortHandle* abortHandle = state_->registerAbort(operationId);
  auto ctx = std::make_unique<InvokeAsyncContext>();
  ctx->state = state_;
  ctx->operationId = operationId;
  ctx->abortHandle = abortHandle;
  ctx->onHostCall = std::move(onHostCall);
  ctx->onComplete = std::move(onComplete);

  InvokeAsyncContext* raw = ctx.release();
  rnx_runtime_invoke_bytes_async(
      state_->runtime,
      keyJson.c_str(),
      wasmBytes.empty() ? nullptr : wasmBytes.data(),
      wasmBytes.size(),
      requestJson.c_str(),
      payload.empty() ? nullptr : payload.data(),
      payload.size(),
      abortHandle,
      &InvokeAsyncContext::hostCallTrampoline,
      &InvokeAsyncContext::completeTrampoline,
      raw);
}

bool RnxExtendedBridge::resolveHostCall(
    uint64_t callId,
    Codec codec,
    const std::vector<uint8_t>& payload) {
  return rnx_runtime_resolve_host_call(
      state_->runtime,
      callId,
      static_cast<uint8_t>(codec),
      payload.empty() ? nullptr : payload.data(),
      payload.size());
}

bool RnxExtendedBridge::rejectHostCall(uint64_t callId, const std::string& errorJson) {
  return rnx_runtime_reject_host_call(state_->runtime, callId, errorJson.c_str());
}

void RnxExtendedBridge::storageInstallFromFileAsync(
    const std::string& operationId,
    const std::string& sandboxRoot,
    const std::string& zipPath,
    const std::string& optionsJson,
    const std::string& source,
    ValidationEventHandler onEvent,
    JsonCompletionHandler onComplete) {
  RnxAbortHandle* abortHandle = state_->registerAbort(operationId);
  auto ctx = std::make_unique<ValidateAsyncContext>();
  ctx->state = state_;
  ctx->operationId = operationId;
  ctx->abortHandle = abortHandle;
  ctx->onEvent = std::move(onEvent);
  ctx->onComplete = std::move(onComplete);

  ValidateAsyncContext* raw = ctx.release();
  rnx_storage_install_from_file_async(
      sandboxRoot.c_str(),
      zipPath.c_str(),
      optionsJson.c_str(),
      source.empty() ? nullptr : source.c_str(),
      abortHandle,
      &ValidateAsyncContext::eventTrampoline,
      &ValidateAsyncContext::completeTrampoline,
      raw);
}

JsonOutcome RnxExtendedBridge::storageList(const std::string& sandboxRoot) {
  return consumeJsonResult(rnx_storage_list(sandboxRoot.c_str()));
}

JsonOutcome RnxExtendedBridge::storageGet(
    const std::string& sandboxRoot,
    const std::string& extensionId) {
  return consumeJsonResult(rnx_storage_get(sandboxRoot.c_str(), extensionId.c_str()));
}

JsonOutcome RnxExtendedBridge::storageSetEnabled(
    const std::string& sandboxRoot,
    const std::string& extensionId,
    bool enabled) {
  return consumeJsonResult(
      rnx_storage_set_enabled(sandboxRoot.c_str(), extensionId.c_str(), enabled));
}

JsonOutcome RnxExtendedBridge::storageVerifyExtension(
    const std::string& sandboxRoot,
    const std::string& extensionId,
    const std::string& verifyOnLoad) {
  return consumeJsonResult(
      rnx_storage_verify_extension(sandboxRoot.c_str(), extensionId.c_str(), verifyOnLoad.c_str()));
}

JsonOutcome RnxExtendedBridge::storageGetAssetUri(
    const std::string& sandboxRoot,
    const std::string& extensionId,
    const std::string& relPath,
    const std::string& verifyOnLoad) {
  return consumeJsonResult(rnx_storage_get_asset_uri(
      sandboxRoot.c_str(),
      extensionId.c_str(),
      relPath.c_str(),
      verifyOnLoad.c_str()));
}

BytesOutcome RnxExtendedBridge::storageReadFile(
    const std::string& sandboxRoot,
    const std::string& extensionId,
    const std::string& relPath,
    const std::string& kind,
    const std::string& verifyOnLoad) {
  return consumeBytesResult(rnx_storage_read_file(
      sandboxRoot.c_str(),
      extensionId.c_str(),
      relPath.c_str(),
      kind.c_str(),
      verifyOnLoad.c_str()));
}

JsonOutcome RnxExtendedBridge::storageUninstall(
    const std::string& sandboxRoot,
    const std::string& extensionId) {
  return consumeJsonResult(
      rnx_storage_uninstall(sandboxRoot.c_str(), state_->runtime, extensionId.c_str()));
}

bool RnxExtendedBridge::hasNativeDownloader() const {
  return hasPlatformDownloader();
}

void RnxExtendedBridge::downloadToFileAsync(
    const std::string& operationId,
    const std::string& url,
    const std::string& destPath,
    const std::string& optionsJson,
    ValidationEventHandler onEvent,
    JsonCompletionHandler onComplete) {
  auto abortFlag = state_->registerDownloadAbort(operationId);
  DownloadRequest req;
  req.operationId = operationId;
  req.url = url;
  req.destPath = destPath;
  req.maxBytes = extractJsonUInt64(optionsJson, "maxBytes", 0);
  req.timeoutMs = extractJsonUInt64(optionsJson, "timeoutMs", 30000);
  req.headers = extractJsonHeaders(optionsJson);

  auto state = state_;
  std::thread([state,
               req = std::move(req),
               abortFlag = std::move(abortFlag),
               onEvent = std::move(onEvent),
               onComplete = std::move(onComplete)]() mutable {
    const auto progressCb = [&](uint64_t receivedBytes, int64_t totalBytes) -> bool {
      if (abortFlag->load(std::memory_order_acquire)) {
        return false;
      }
      if (req.maxBytes > 0 && receivedBytes > req.maxBytes) {
        return false;
      }
      if (onEvent) {
        std::ostringstream oss;
        oss << "{\"type\":\"downloadProgress\",\"progress\":{\"receivedBytes\":"
            << receivedBytes << ",\"totalBytes\":"
            << (totalBytes >= 0 ? std::to_string(totalBytes) : "null") << "}}";
        if (!onEvent(oss.str())) {
          abortFlag->store(true, std::memory_order_release);
          return false;
        }
      }
      return true;
    };

    DownloadResult res = runPlatformDownload(req, progressCb);
    state->unregisterDownloadAbort(req.operationId, abortFlag);

    if (onComplete) {
      JsonOutcome out;
      if (abortFlag->load(std::memory_order_acquire)) {
        removeTempFileAtPath(req.destPath);
        out.ok = false;
        out.json = formatDownloadErrorJson("RNX_E_ABORTED", "Download aborted by caller");
      } else if (res.ok) {
        out.ok = true;
        std::ostringstream oss;
        oss << "{\"path\":\"" << jsonEscape(req.destPath)
            << "\",\"bytesWritten\":" << res.bytesWritten
            << ",\"statusCode\":" << res.statusCode << "}";
        out.json = oss.str();
      } else {
        removeTempFileAtPath(req.destPath);
        out.ok = false;
        out.json = res.errorJson.empty()
            ? formatDownloadErrorJson("RNX_E_NETWORK", "Native download failed", true)
            : res.errorJson;
      }
      onComplete(std::move(out));
    }
  }).detach();
}

bool RnxExtendedBridge::removeTempFile(const std::string& path) {
  return removeTempFileAtPath(path);
}

void RnxExtendedBridge::invokeInstalledAsync(
    const std::string& operationId,
    const std::string& sandboxRoot,
    const std::string& extensionId,
    const std::string& functionName,
    const std::string& requestJson,
    const std::vector<uint8_t>& payload,
    HostCallHandler onHostCall,
    InvokeCompletionHandler onComplete) {
  RnxAbortHandle* abortHandle = state_->registerAbort(operationId);
  auto ctx = std::make_unique<InvokeAsyncContext>();
  ctx->state = state_;
  ctx->operationId = operationId;
  ctx->abortHandle = abortHandle;
  ctx->onHostCall = std::move(onHostCall);
  ctx->onComplete = std::move(onComplete);

  InvokeAsyncContext* raw = ctx.release();
  rnx_runtime_invoke_installed_async(
      state_->runtime,
      sandboxRoot.c_str(),
      extensionId.c_str(),
      functionName.c_str(),
      requestJson.c_str(),
      payload.empty() ? nullptr : payload.data(),
      payload.size(),
      abortHandle,
      &InvokeAsyncContext::hostCallTrampoline,
      &InvokeAsyncContext::completeTrampoline,
      raw);
}

} // namespace rnx
