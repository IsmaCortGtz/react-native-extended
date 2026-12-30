import { RnxError } from "../../types.js";

export interface OpfsSyncAccessHandle {
  write(buffer: Uint8Array, options?: { at?: number }): number;
  read(buffer: Uint8Array, options?: { at?: number }): number;
  getSize(): number;
  truncate(newSize: number): void;
  flush(): void;
  close(): void;
}

interface OpfsFileHandleWithSync {
  createSyncAccessHandle?: () => Promise<OpfsSyncAccessHandle>;
}

interface OpfsDirHandle {
  getDirectoryHandle(name: string, options?: { create?: boolean }): Promise<OpfsDirHandle>;
  getFileHandle(name: string, options?: { create?: boolean }): Promise<OpfsFileHandleWithSync>;
  removeEntry(name: string, options?: { recursive?: boolean }): Promise<void>;
}

interface NavigatorWithOpfs {
  storage?: {
    getDirectory?: () => Promise<OpfsDirHandle>;
  };
}

export interface StreamDownloadToOpfsOptions {
  url: string;
  tempFileName: string;
  maxBytes?: number;
  timeoutMs?: number;
  headers?: Record<string, string>;
  signal?: AbortSignal;
  fetchImpl?: typeof fetch;
  onProgress?: (receivedBytes: number, totalBytes: number | undefined) => void;
}

export interface StreamDownloadToOpfsResult {
  tempFileName: string;
  bytesWritten: number;
  totalBytes: number | undefined;
  statusCode: number;
}

/**
 * Returns `true` when the current worker context supports synchronous OPFS file handles
 * (`FileSystemSyncAccessHandle`), required for constant-RAM streaming downloads and random-access
 * ZIP validation via `rnx-wasm`'s `validateExtensionZipFromReader`.
 */
export function hasOpfsSyncSupport(): boolean {
  const nav = (globalThis as unknown as { navigator?: NavigatorWithOpfs }).navigator;
  return typeof nav?.storage?.getDirectory === "function";
}

async function getDownloadsDir(): Promise<OpfsDirHandle> {
  const nav = (globalThis as unknown as { navigator?: NavigatorWithOpfs }).navigator;
  if (!nav?.storage?.getDirectory) {
    throw RnxError.create(
      "STORAGE_IO_ERROR",
      1410,
      "repository",
      "OPFS storage.getDirectory() is unavailable in this worker",
    );
  }
  const root = await nav.storage.getDirectory();
  return root.getDirectoryHandle("rnx-downloads", { create: true });
}

/**
 * Removes a temporary archive file from OPFS (`rnx-downloads/<tempFileName>`). Idempotent.
 */
export async function removeOpfsTempFile(tempFileName: string): Promise<void> {
  try {
    const dir = await getDownloadsDir();
    await dir.removeEntry(tempFileName);
  } catch {
    // Best-effort cleanup; ignore missing entries.
  }
}

/**
 * Opens an existing OPFS temp file for random-access reading (`FileSystemSyncAccessHandle`).
 */
export async function openOpfsTempFileSync(tempFileName: string): Promise<OpfsSyncAccessHandle> {
  const dir = await getDownloadsDir();
  const fileHandle = await dir.getFileHandle(tempFileName, { create: false });
  if (typeof fileHandle.createSyncAccessHandle !== "function") {
    throw RnxError.create(
      "STORAGE_IO_ERROR",
      1410,
      "repository",
      "OPFS createSyncAccessHandle() is unavailable in this browser",
    );
  }
  return fileHandle.createSyncAccessHandle();
}

/**
 * Streams an HTTP response directly into an OPFS temporary file inside a Web Worker using
 * `fetch()` + `ReadableStream` + `FileSystemSyncAccessHandle`. Memory usage stays constant
 * regardless of archive size while emitting real byte-level download progress.
 */
export async function streamDownloadToOpfs(
  options: StreamDownloadToOpfsOptions,
): Promise<StreamDownloadToOpfsResult> {
  const dir = await getDownloadsDir();
  const fileHandle = await dir.getFileHandle(options.tempFileName, { create: true });
  if (typeof fileHandle.createSyncAccessHandle !== "function") {
    await removeOpfsTempFile(options.tempFileName);
    throw RnxError.create(
      "STORAGE_IO_ERROR",
      1410,
      "repository",
      "OPFS createSyncAccessHandle() is unavailable in this browser",
    );
  }

  const fetchImpl = options.fetchImpl ?? globalThis.fetch;
  const controller = new AbortController();
  const onExternalAbort = () => controller.abort();
  if (options.signal) {
    if (options.signal.aborted) {
      await removeOpfsTempFile(options.tempFileName);
      throw RnxError.create(
        "OPERATION_ABORTED",
        1401,
        "repository",
        "Download aborted before starting",
      );
    }
    options.signal.addEventListener("abort", onExternalAbort, { once: true });
  }

  let timeoutId: ReturnType<typeof setTimeout> | undefined;
  if (options.timeoutMs && options.timeoutMs > 0) {
    timeoutId = setTimeout(() => controller.abort(), options.timeoutMs);
  }

  const handle = await fileHandle.createSyncAccessHandle();
  let failed = false;

  try {
    handle.truncate(0);

    const response = await fetchImpl(options.url, {
      method: "GET",
      headers: options.headers,
      signal: controller.signal,
    });

    if (!response.ok) {
      throw RnxError.create(
        "REPO_NETWORK_ERROR",
        1503,
        "repository",
        `HTTP ${response.status} fetching '${options.url}'`,
        { url: options.url, status: response.status },
      );
    }

    const contentLengthHeader = response.headers.get("content-length");
    const declaredTotal =
      contentLengthHeader !== null && /^\d+$/.test(contentLengthHeader.trim())
        ? Number.parseInt(contentLengthHeader.trim(), 10)
        : undefined;

    const maxBytes = options.maxBytes && options.maxBytes > 0 ? options.maxBytes : 0;
    if (maxBytes > 0 && declaredTotal !== undefined && declaredTotal > maxBytes) {
      throw RnxError.create(
        "REPO_DOWNLOAD_LIMIT_EXCEEDED",
        1505,
        "repository",
        `Declared Content-Length (${declaredTotal}) exceeds limit (${maxBytes} bytes)`,
        { url: options.url, limit: maxBytes, actual: declaredTotal },
      );
    }

    if (!response.body) {
      throw RnxError.create(
        "REPO_NETWORK_ERROR",
        1503,
        "repository",
        "Streaming response body is unavailable",
        { url: options.url },
      );
    }

    const reader = response.body.getReader();
    let bytesWritten = 0;

    try {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) {
          break;
        }
        if (!value || value.byteLength === 0) {
          continue;
        }
        if (maxBytes > 0 && bytesWritten + value.byteLength > maxBytes) {
          await reader.cancel().catch(() => undefined);
          throw RnxError.create(
            "REPO_DOWNLOAD_LIMIT_EXCEEDED",
            1505,
            "repository",
            `Streamed download exceeded limit (${maxBytes} bytes)`,
            { url: options.url, limit: maxBytes, actual: bytesWritten + value.byteLength },
          );
        }
        handle.write(value, { at: bytesWritten });
        bytesWritten += value.byteLength;
        options.onProgress?.(bytesWritten, declaredTotal);
      }
    } finally {
      reader.releaseLock();
    }

    handle.flush();
    return {
      tempFileName: options.tempFileName,
      bytesWritten,
      totalBytes: declaredTotal,
      statusCode: response.status,
    };
  } catch (err) {
    failed = true;
    if (err instanceof RnxError) {
      throw err;
    }
    if (options.signal?.aborted) {
      throw RnxError.create("OPERATION_ABORTED", 1401, "repository", "Download aborted by caller", {
        url: options.url,
      });
    }
    throw RnxError.fromUnknown(err, `Failed streaming download '${options.url}'`);
  } finally {
    if (timeoutId !== undefined) {
      clearTimeout(timeoutId);
    }
    if (options.signal) {
      options.signal.removeEventListener("abort", onExternalAbort);
    }
    try {
      handle.close();
    } catch {
      // Ignore close errors during cleanup.
    }
    if (failed) {
      await removeOpfsTempFile(options.tempFileName);
    }
  }
}
