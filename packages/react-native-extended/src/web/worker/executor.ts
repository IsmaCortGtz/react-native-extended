import { type Codec, type HostFunctionSpec, RnxError, type RuntimeLimits } from "../../types.js";
import {
  EnvelopeKind,
  checkPayloadLimit,
  decodeGuestError,
  encodeEnvelope,
  encodeErrorPayload,
  packPtrLen,
  parseEnvelopeHeader,
  unpackPtrLen,
} from "../abi.js";
import { type WasmModuleInfo, assertWebMemoryLimits, inspectWasmBinary } from "../wasmInspect.js";
import { getJspiApi, hasJspiSupport, selectExecutionEngine } from "./jspi.js";
import { streamDownloadToOpfs } from "./opfsDownload.js";
import {
  type ExecutionEngineMode,
  type MainToWorkerDownloadOpfs,
  type MainToWorkerInvoke,
  type MainToWorkerMessage,
  type WorkerToMainMessage,
  toTransferableBuffer,
} from "./protocol.js";

interface CachedNativeModule {
  module: WebAssembly.Module;
  info: WasmModuleInfo;
}

interface WasmGuestExports {
  memory: WebAssembly.Memory;
  rnx_alloc: (size: number) => number;
  rnx_dealloc: (ptr: number, size: number) => void;
  rnx_invoke: (reqPtr: number, reqLen: number) => bigint;
  rnx_abi_version?: () => number;
}

interface FallbackStepLike {
  isFinished(): boolean;
  outputMetaJson(): string;
  takeOutputPayload(): Uint8Array;
  hostCallMetaJson(): string;
  takeHostCallPayload(): Uint8Array;
  resumeOk(codec: string, payload: Uint8Array): void;
  resumeError(errorJson: string): void;
}

interface FallbackRuntimeLike {
  registerHostFunction(specJson: string): void;
  compileModule(keyJson: string, wasmBytes: Uint8Array): void;
  invalidateExtension(extensionId: string): void;
  startInvocation(keyJson: string, requestJson: string, payload: Uint8Array): FallbackStepLike;
}

interface RnxWasmFallbackModule {
  default(opts?: { module_or_path?: string | ArrayBuffer | Uint8Array }): Promise<unknown>;
  ResumableWasmRuntime: new () => FallbackRuntimeLike;
}

function cacheKey(extensionId: string, functionName: string, sha256: string): string {
  return `${extensionId}\0${functionName}\0${sha256}`;
}

function checkStaticPermissions(
  info: WasmModuleInfo,
  extensionId: string,
  functionName: string,
  effectivePermissions: string[],
  registryMap: Map<string, HostFunctionSpec>,
): void {
  for (const importName of info.importedHostFunctions) {
    const spec = registryMap.get(importName);
    if (!spec) {
      throw RnxError.create(
        "WASM_INSTANTIATION_FAILED",
        1304,
        "wasm",
        `Function '${functionName}' imports unknown host function '${importName}'`,
        { function: functionName, reason: `unknown host import '${importName}'` },
      );
    }
    if (spec.requiredPermission && !effectivePermissions.includes(spec.requiredPermission)) {
      throw RnxError.create(
        "PERMISSION_DENIED",
        1312,
        "wasm",
        `Extension '${extensionId}' function '${functionName}' lacks permission '${spec.requiredPermission}' for '${importName}'`,
        { extensionId, function: functionName, permission: spec.requiredPermission },
      );
    }
  }
}

function writeEnvelopeToMemory(
  exports: WasmGuestExports,
  envelope: Uint8Array,
  functionName: string,
): [number, number] {
  const ptr = exports.rnx_alloc(envelope.byteLength) >>> 0;
  if (ptr === 0) {
    throw RnxError.create(
      "ABI_ALLOC_FAILED",
      1307,
      "wasm",
      `Guest rnx_alloc returned null for ${envelope.byteLength} bytes in '${functionName}'`,
      { function: functionName, requestedBytes: envelope.byteLength },
    );
  }
  // Always re-acquire the view after rnx_alloc in case memory.grow detached the previous buffer.
  const view = new Uint8Array(exports.memory.buffer);
  if (ptr + envelope.byteLength > view.byteLength) {
    throw RnxError.create(
      "ABI_ALLOC_FAILED",
      1307,
      "wasm",
      `Guest rnx_alloc returned out-of-bounds range in '${functionName}'`,
      { function: functionName, requestedBytes: envelope.byteLength },
    );
  }
  view.set(envelope, ptr);
  return [ptr, envelope.byteLength];
}

function readEnvelopeFromMemory(
  memory: WebAssembly.Memory,
  ptr: number,
  len: number,
  maxPayloadBytes: number,
): { kind: EnvelopeKind; codec: Codec; payload: Uint8Array } {
  const view = new Uint8Array(memory.buffer);
  if (ptr + len > view.byteLength) {
    throw RnxError.create(
      "ABI_MALFORMED_ENVELOPE",
      1306,
      "wasm",
      `Guest envelope range [${ptr}..${ptr + len}] exceeds linear memory (${view.byteLength})`,
      { reason: "out of bounds" },
    );
  }
  const slice = view.subarray(ptr, ptr + len);
  const { kind, codec, payloadLen } = parseEnvelopeHeader(slice, slice.byteLength, maxPayloadBytes);
  const payload = slice.slice(8, 8 + payloadLen);
  return { kind, codec, payload };
}

type PostMessageFn = (message: WorkerToMainMessage, transfer?: Transferable[]) => void;

/**
 * Executes extension WASM functions inside a dedicated Web Worker using:
 * 1. Native `WebAssembly` for pure functions.
 * 2. Native `WebAssembly` + JSPI (`WebAssembly.Suspending`) for async host calls when available.
 * 3. Lazily loaded resumable `wasmi` (`rnx-wasm`) fallback when JSPI is unavailable.
 */
export class WorkerRuntimeExecutor {
  private readonly post: PostMessageFn;
  private readonly nativeCache = new Map<string, CachedNativeModule>();
  private readonly rawBytesCache = new Map<string, Uint8Array>();
  private readonly pendingHostCalls = new Map<
    string,
    {
      resolve: (
        res: { ok: true; codec: Codec; payload: Uint8Array } | { ok: false; error: RnxError },
      ) => void;
    }
  >();
  private readonly activeDownloads = new Map<string, AbortController>();
  private fallbackPromise: Promise<FallbackRuntimeLike> | null = null;
  private fallbackRuntime: FallbackRuntimeLike | null = null;
  private rpcSeq = 0;

  constructor(post: PostMessageFn) {
    this.post = post;
  }

  async handleMessage(msg: MainToWorkerMessage): Promise<void> {
    if (msg.type === "invalidate") {
      const prefix = `${msg.extensionId}\0`;
      for (const key of this.nativeCache.keys()) {
        if (key.startsWith(prefix)) {
          this.nativeCache.delete(key);
        }
      }
      for (const key of this.rawBytesCache.keys()) {
        if (key.startsWith(prefix)) {
          this.rawBytesCache.delete(key);
        }
      }
      this.fallbackRuntime?.invalidateExtension(msg.extensionId);
      return;
    }

    if (msg.type === "host-result") {
      const pending = this.pendingHostCalls.get(msg.callId);
      if (!pending) {
        return;
      }
      this.pendingHostCalls.delete(msg.callId);
      if (msg.ok) {
        pending.resolve({
          ok: true,
          codec: msg.codec,
          payload: new Uint8Array(msg.payload),
        });
      } else {
        pending.resolve({
          ok: false,
          error: RnxError.fromWire(msg.error),
        });
      }
      return;
    }

    if (msg.type === "abort-download") {
      const controller = this.activeDownloads.get(msg.callId);
      if (controller) {
        controller.abort();
      }
      return;
    }

    if (msg.type === "download-opfs") {
      await this.handleDownloadOpfs(msg);
      return;
    }

    if (msg.type === "invoke") {
      await this.handleInvoke(msg);
    }
  }

  private async handleDownloadOpfs(msg: MainToWorkerDownloadOpfs): Promise<void> {
    const controller = new AbortController();
    this.activeDownloads.set(msg.callId, controller);
    try {
      const res = await streamDownloadToOpfs({
        url: msg.url,
        tempFileName: msg.tempFileName,
        maxBytes: msg.maxBytes,
        timeoutMs: msg.timeoutMs,
        headers: msg.headers,
        signal: controller.signal,
        onProgress: (receivedBytes, totalBytes) => {
          this.post({
            type: "download-progress",
            callId: msg.callId,
            receivedBytes,
            totalBytes,
          });
        },
      });
      this.post({
        type: "download-result",
        callId: msg.callId,
        ok: true,
        tempFileName: res.tempFileName,
        bytesWritten: res.bytesWritten,
        totalBytes: res.totalBytes,
        statusCode: res.statusCode,
      });
    } catch (err) {
      const rnxErr = RnxError.fromUnknown(err, `Failed streaming download '${msg.url}'`);
      this.post({
        type: "download-result",
        callId: msg.callId,
        ok: false,
        error: rnxErr.toWire(),
      });
    } finally {
      this.activeDownloads.delete(msg.callId);
    }
  }

  private rpcHostCall(
    invocationId: string,
    hostFunction: string,
    codec: Codec,
    payload: Uint8Array,
  ): Promise<{ ok: true; codec: Codec; payload: Uint8Array } | { ok: false; error: RnxError }> {
    this.rpcSeq += 1;
    const callId = `rpc-${this.rpcSeq}`;
    const payloadBuffer = toTransferableBuffer(payload);
    return new Promise((resolve) => {
      this.pendingHostCalls.set(callId, { resolve });
      this.post(
        {
          type: "host-call",
          callId,
          invocationId,
          hostFunction,
          codec,
          payload: payloadBuffer,
        },
        [payloadBuffer],
      );
    });
  }

  private async ensureFallbackRuntime(
    jsUrl: string | undefined,
    binaryUrl: string | undefined,
  ): Promise<FallbackRuntimeLike> {
    if (this.fallbackRuntime) {
      return this.fallbackRuntime;
    }
    if (!jsUrl) {
      throw RnxError.create(
        "WASM_INSTANTIATION_FAILED",
        1304,
        "wasm",
        "Resumable wasmi fallback requested but rnxWasmJsUrl was not configured",
        { reason: "missing rnxWasmJsUrl" },
      );
    }
    if (!this.fallbackPromise) {
      this.fallbackPromise = (async () => {
        const mod = (await import(/* @vite-ignore */ jsUrl)) as RnxWasmFallbackModule;
        await mod.default(binaryUrl ? { module_or_path: binaryUrl } : undefined);
        const rt = new mod.ResumableWasmRuntime();
        this.fallbackRuntime = rt;
        return rt;
      })();
    }
    return this.fallbackPromise;
  }

  private async handleInvoke(msg: MainToWorkerInvoke): Promise<void> {
    try {
      const result = await this.executeInvoke(msg);
      const outBuffer = toTransferableBuffer(result.payload);
      this.post(
        {
          type: "invoke-result",
          callId: msg.callId,
          ok: true,
          codec: result.codec,
          payload: outBuffer,
          engineUsed: result.engineUsed,
          hostCalls: result.hostCalls,
        },
        [outBuffer],
      );
    } catch (err) {
      const rnxErr = RnxError.fromUnknown(err, `Failed invoking '${msg.functionName}'`);
      this.post({
        type: "invoke-result",
        callId: msg.callId,
        ok: false,
        error: rnxErr.toWire(),
      });
    }
  }

  private async executeInvoke(msg: MainToWorkerInvoke): Promise<{
    codec: Codec;
    payload: Uint8Array;
    engineUsed: ExecutionEngineMode;
    hostCalls: number;
  }> {
    const key = cacheKey(msg.extensionId, msg.functionName, msg.sha256);
    if (msg.wasmBytes) {
      this.rawBytesCache.set(key, new Uint8Array(msg.wasmBytes));
    }

    let cached = this.nativeCache.get(key);
    if (!cached) {
      const bytes = this.rawBytesCache.get(key);
      if (!bytes) {
        throw RnxError.create(
          "FUNCTION_NOT_FOUND",
          1407,
          "lifecycle",
          `WASM bytes not available for '${msg.extensionId}::${msg.functionName}'`,
          { extensionId: msg.extensionId, function: msg.functionName },
        );
      }
      const info = inspectWasmBinary(bytes, msg.functionName);
      assertWebMemoryLimits(info, msg.functionName, msg.limits.maxMemoryPages);
      const moduleBytes = new Uint8Array(bytes.byteLength);
      moduleBytes.set(bytes);
      const compiled = await WebAssembly.compile(moduleBytes);
      cached = { module: compiled, info };
      this.nativeCache.set(key, cached);
    } else {
      assertWebMemoryLimits(cached.info, msg.functionName, msg.limits.maxMemoryPages);
    }

    checkPayloadLimit(msg.payload.byteLength, msg.limits.maxPayloadBytes);

    const registryMap = new Map<string, HostFunctionSpec>(
      msg.registeredHostFunctions.map((spec) => [spec.name, spec]),
    );
    checkStaticPermissions(
      cached.info,
      msg.extensionId,
      msg.functionName,
      msg.effectivePermissions,
      registryMap,
    );

    const mode = selectExecutionEngine(
      cached.info.importedHostFunctions,
      registryMap,
      hasJspiSupport(),
      Boolean(msg.forceFallback),
    );

    if (mode === "wasmi-fallback") {
      const wasmBytes = this.rawBytesCache.get(key);
      if (!wasmBytes) {
        throw RnxError.create(
          "FUNCTION_NOT_FOUND",
          1407,
          "lifecycle",
          `Raw WASM bytes missing for fallback execution of '${msg.functionName}'`,
          { extensionId: msg.extensionId, function: msg.functionName },
        );
      }
      return this.runWasmiFallback(msg, wasmBytes);
    }

    return this.runNative(msg, cached, mode);
  }

  private async runNative(
    msg: MainToWorkerInvoke,
    cached: CachedNativeModule,
    mode: "native" | "native-jspi",
  ): Promise<{
    codec: Codec;
    payload: Uint8Array;
    engineUsed: ExecutionEngineMode;
    hostCalls: number;
  }> {
    let hostCalls = 0;
    let exportsRef: WasmGuestExports | null = null;
    const jspiApi = getJspiApi();
    const hostImports: Record<string, object | WebAssembly.ImportValue> = {};

    if (mode === "native-jspi" && jspiApi.Suspending) {
      for (const importName of cached.info.importedHostFunctions) {
        hostImports[importName] = new jspiApi.Suspending(
          async (reqPtrI32: number, reqLenI32: number): Promise<bigint> => {
            if (!exportsRef) {
              throw RnxError.create(
                "WASM_INSTANTIATION_FAILED",
                1304,
                "wasm",
                "Host import called before exports initialization",
              );
            }
            hostCalls += 1;
            const reqPtr = reqPtrI32 >>> 0;
            const reqLen = reqLenI32 >>> 0;
            const reqEnv = readEnvelopeFromMemory(
              exportsRef.memory,
              reqPtr,
              reqLen,
              msg.limits.maxPayloadBytes,
            );
            if (reqEnv.kind !== EnvelopeKind.Request) {
              throw RnxError.create(
                "ABI_MALFORMED_ENVELOPE",
                1306,
                "wasm",
                "Host call envelope must have kind Request (0x00)",
              );
            }
            const rpcRes = await this.rpcHostCall(
              msg.callId,
              importName,
              reqEnv.codec,
              reqEnv.payload,
            );
            const resEnvelope = rpcRes.ok
              ? encodeEnvelope(
                  EnvelopeKind.ResponseOk,
                  rpcRes.codec,
                  rpcRes.payload,
                  msg.limits.maxPayloadBytes,
                )
              : encodeEnvelope(
                  EnvelopeKind.ResponseError,
                  "json",
                  encodeErrorPayload(rpcRes.error),
                  msg.limits.maxPayloadBytes,
                );
            const [resPtr, resLen] = writeEnvelopeToMemory(
              exportsRef,
              resEnvelope,
              msg.functionName,
            );
            return packPtrLen(resPtr, resLen);
          },
        );
      }
    }

    const imports: WebAssembly.Imports =
      Object.keys(hostImports).length > 0
        ? { rnx_host: hostImports as WebAssembly.ModuleImports }
        : {};

    let instance: WebAssembly.Instance;
    try {
      instance = await WebAssembly.instantiate(cached.module, imports);
    } catch (err) {
      const reason = err instanceof Error ? err.message : String(err);
      throw RnxError.create(
        "WASM_INSTANTIATION_FAILED",
        1304,
        "wasm",
        `Failed to instantiate '${msg.functionName}': ${reason}`,
        { function: msg.functionName, reason },
      );
    }

    const exports = instance.exports as unknown as WasmGuestExports;
    exportsRef = exports;

    if (typeof exports.rnx_abi_version === "function") {
      const abiVersion = exports.rnx_abi_version() >>> 0;
      if (abiVersion !== 1) {
        throw RnxError.create(
          "ABI_UNSUPPORTED_VERSION",
          1305,
          "wasm",
          `Function '${msg.functionName}' declares unsupported ABI version ${abiVersion}`,
          { function: msg.functionName, version: abiVersion },
        );
      }
    }

    const reqEnvelope = encodeEnvelope(
      EnvelopeKind.Request,
      msg.codec,
      new Uint8Array(msg.payload),
      msg.limits.maxPayloadBytes,
    );
    const [reqPtr, reqLen] = writeEnvelopeToMemory(exports, reqEnvelope, msg.functionName);

    let packed: bigint;
    try {
      if (mode === "native-jspi" && jspiApi.promising) {
        const promisingInvoke = jspiApi.promising(exports.rnx_invoke);
        packed = BigInt.asUintN(64, await promisingInvoke(reqPtr, reqLen));
      } else {
        packed = BigInt.asUintN(64, exports.rnx_invoke(reqPtr, reqLen));
      }
    } catch (err) {
      if (err instanceof RnxError) {
        throw err;
      }
      const reason = err instanceof Error ? err.message : String(err);
      throw RnxError.create(
        "WASM_TRAP",
        1313,
        "wasm",
        `Function '${msg.functionName}' trapped: ${reason}`,
        { function: msg.functionName, reason },
      );
    }

    if (packed === 0n) {
      throw RnxError.create(
        "ABI_MALFORMED_ENVELOPE",
        1306,
        "wasm",
        `Function '${msg.functionName}' returned null (0, 0) envelope`,
        { reason: "rnx_invoke returned packed 0" },
      );
    }

    const [resPtr, resLen] = unpackPtrLen(packed);
    const resEnv = readEnvelopeFromMemory(
      exports.memory,
      resPtr,
      resLen,
      msg.limits.maxPayloadBytes,
    );

    try {
      exports.rnx_dealloc(reqPtr, reqLen);
      exports.rnx_dealloc(resPtr, resLen);
    } catch {
      // Ephemeral instance teardown follows immediately.
    }

    if (resEnv.kind === EnvelopeKind.ResponseError) {
      throw decodeGuestError(resEnv.codec, resEnv.payload, msg.functionName);
    }
    if (resEnv.kind !== EnvelopeKind.ResponseOk) {
      throw RnxError.create(
        "ABI_MALFORMED_ENVELOPE",
        1306,
        "wasm",
        `Function '${msg.functionName}' returned unexpected Request envelope kind`,
        { reason: "unexpected envelope kind" },
      );
    }

    return {
      codec: resEnv.codec,
      payload: resEnv.payload,
      engineUsed: mode,
      hostCalls,
    };
  }

  private async runWasmiFallback(
    msg: MainToWorkerInvoke,
    wasmBytes: Uint8Array,
  ): Promise<{
    codec: Codec;
    payload: Uint8Array;
    engineUsed: ExecutionEngineMode;
    hostCalls: number;
  }> {
    const rt = await this.ensureFallbackRuntime(msg.rnxWasmJsUrl, msg.rnxWasmBinaryUrl);
    for (const spec of msg.registeredHostFunctions) {
      rt.registerHostFunction(
        JSON.stringify({
          name: spec.name,
          requiredPermission: spec.requiredPermission ?? null,
          defaultCodec: spec.defaultCodec,
          isAsync: spec.isAsync,
        }),
      );
    }
    const keyJson = JSON.stringify({
      extensionId: msg.extensionId,
      functionName: msg.functionName,
      sha256: msg.sha256,
    });
    rt.compileModule(keyJson, wasmBytes);

    const requestJson = JSON.stringify({
      extensionId: msg.extensionId,
      effectivePermissions: msg.effectivePermissions,
      codec: msg.codec,
      limits: msg.limits,
      requireDeclaredMemoryMax: true,
      maxHostCalls: msg.maxHostCalls ?? 64,
    });
    const step = rt.startInvocation(keyJson, requestJson, new Uint8Array(msg.payload));

    while (!step.isFinished()) {
      const meta = JSON.parse(step.hostCallMetaJson()) as {
        hostFunction: string;
        codec: Codec;
      };
      const reqPayload = step.takeHostCallPayload();
      const rpcRes = await this.rpcHostCall(msg.callId, meta.hostFunction, meta.codec, reqPayload);
      if (rpcRes.ok) {
        step.resumeOk(rpcRes.codec, rpcRes.payload);
      } else {
        step.resumeError(
          JSON.stringify({ code: rpcRes.error.code, message: rpcRes.error.message }),
        );
      }
    }

    const outMeta = JSON.parse(step.outputMetaJson()) as {
      codec: Codec;
      hostCalls: number;
    };
    const outPayload = step.takeOutputPayload();
    return {
      codec: outMeta.codec,
      payload: outPayload,
      engineUsed: "wasmi-fallback",
      hostCalls: outMeta.hostCalls,
    };
  }
}

export type { RuntimeLimits };
