#pragma once

#include <cstdint>
#include <functional>
#include <string>
#include <utility>
#include <vector>

namespace rnx {

/** Request parameters passed to the platform native streaming downloader. */
struct DownloadRequest {
  std::string operationId;
  std::string url;
  std::string destPath;
  uint64_t maxBytes = 0;
  uint64_t timeoutMs = 30000;
  std::vector<std::pair<std::string, std::string>> headers;
};

/** Result returned by a platform native streaming downloader invocation. */
struct DownloadResult {
  bool ok = false;
  int statusCode = 0;
  uint64_t bytesWritten = 0;
  int64_t totalBytes = -1;
  std::string errorJson;
};

/**
 * Progress callback invoked by the platform downloader as chunks are streamed to disk.
 * Returns `false` when the caller requested cancellation (abort).
 */
using DownloadProgressCallback =
    std::function<bool(uint64_t receivedBytes, int64_t totalBytes)>;

/** Function signature implemented by iOS (`NSURLSession`) and Android (`HttpURLConnection`). */
using PlatformDownloaderFn = std::function<DownloadResult(
    const DownloadRequest& request,
    const DownloadProgressCallback& onProgress)>;

/** Registers the platform-native streaming HTTP downloader (thread-safe). */
void setPlatformDownloader(PlatformDownloaderFn downloader);

/** Returns `true` when a platform-native streaming downloader is registered. */
bool hasPlatformDownloader();

/** Executes the registered platform downloader or returns an error outcome if unavailable. */
DownloadResult runPlatformDownload(
    const DownloadRequest& request,
    const DownloadProgressCallback& onProgress);

/** Formats a wire-compatible JSON error string matching `docs/spec/errors.md`. */
std::string formatDownloadErrorJson(
    const std::string& code,
    const std::string& message,
    bool retryable = false);

/** Removes a temporary file if it exists. Returns `true` on success or if already absent. */
bool removeTempFileAtPath(const std::string& path);

} // namespace rnx
