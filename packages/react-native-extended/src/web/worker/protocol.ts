import type { Codec, HostFunctionSpec, RnxErrorWire, RuntimeLimits } from "../../types.js";

export type ExecutionEngineMode = "native" | "native-jspi" | "wasmi-fallback";

export interface MainToWorkerInvoke {
  type: "invoke";
  callId: string;
  extensionId: string;
  functionName: string;
  sha256: string;
  wasmBytes?: ArrayBuffer;
  codec: Codec;
  payload: ArrayBuffer;
  effectivePermissions: string[];
  registeredHostFunctions: HostFunctionSpec[];
  limits: RuntimeLimits;
  maxHostCalls?: number;
  forceFallback?: boolean;
  rnxWasmJsUrl?: string;
  rnxWasmBinaryUrl?: string;
}

export interface MainToWorkerHostResultOk {
  type: "host-result";
  callId: string;
  ok: true;
  codec: Codec;
  payload: ArrayBuffer;
}

export interface MainToWorkerHostResultErr {
  type: "host-result";
  callId: string;
  ok: false;
  error: RnxErrorWire;
}

export interface MainToWorkerInvalidate {
  type: "invalidate";
  extensionId: string;
}

export interface MainToWorkerDownloadOpfs {
  type: "download-opfs";
  callId: string;
  url: string;
  tempFileName: string;
  maxBytes?: number;
  timeoutMs?: number;
  headers?: Record<string, string>;
}

export interface MainToWorkerAbortDownload {
  type: "abort-download";
  callId: string;
}

export type MainToWorkerMessage =
  | MainToWorkerInvoke
  | MainToWorkerHostResultOk
  | MainToWorkerHostResultErr
  | MainToWorkerInvalidate
  | MainToWorkerDownloadOpfs
  | MainToWorkerAbortDownload;

export interface WorkerToMainInvokeOk {
  type: "invoke-result";
  callId: string;
  ok: true;
  codec: Codec;
  payload: ArrayBuffer;
  engineUsed: ExecutionEngineMode;
  hostCalls: number;
}

export interface WorkerToMainInvokeErr {
  type: "invoke-result";
  callId: string;
  ok: false;
  error: RnxErrorWire;
}

export interface WorkerToMainHostCall {
  type: "host-call";
  callId: string;
  invocationId: string;
  hostFunction: string;
  codec: Codec;
  payload: ArrayBuffer;
}

export interface WorkerToMainDownloadProgress {
  type: "download-progress";
  callId: string;
  receivedBytes: number;
  totalBytes?: number;
}

export interface WorkerToMainDownloadOk {
  type: "download-result";
  callId: string;
  ok: true;
  tempFileName: string;
  bytesWritten: number;
  totalBytes?: number;
  statusCode: number;
}

export interface WorkerToMainDownloadErr {
  type: "download-result";
  callId: string;
  ok: false;
  error: RnxErrorWire;
}

export type WorkerToMainMessage =
  | WorkerToMainInvokeOk
  | WorkerToMainInvokeErr
  | WorkerToMainHostCall
  | WorkerToMainDownloadProgress
  | WorkerToMainDownloadOk
  | WorkerToMainDownloadErr;

/**
 * Produces a tightly sliced standalone `ArrayBuffer` safe for zero-copy `postMessage` transfer.
 */
export function toTransferableBuffer(bytes: Uint8Array): ArrayBuffer {
  if (
    bytes.buffer instanceof ArrayBuffer &&
    bytes.byteOffset === 0 &&
    bytes.byteLength === bytes.buffer.byteLength
  ) {
    return bytes.buffer;
  }
  const copy = new Uint8Array(bytes.byteLength);
  copy.set(bytes);
  return copy.buffer;
}
