import {
  type Codec,
  type HostCallContext,
  type HostFunctionSpec,
  type PermissionCheckFn,
  RnxError,
  type RuntimeLimits,
} from "../../types.js";
import { encodePayload, decodePayload } from "../abi.js";
import {
  type ExecutionEngineMode,
  type MainToWorkerInvoke,
  type MainToWorkerMessage,
  type WorkerToMainHostCall,
  type WorkerToMainMessage,
  toTransferableBuffer,
} from "./protocol.js";

export interface WebHostFunctionHandler {
  spec: HostFunctionSpec;
  handler: (
    payload: unknown,
    codec: Codec,
    context: HostCallContext,
  ) => unknown | Promise<unknown>;
}

export interface WorkerInvokeInput {
  extensionId: string;
  functionName: string;
  sha256: string;
  wasmBytes?: Uint8Array;
  codec: Codec;
  payload: Uint8Array;
  /** Optional standalone buffer transferred zero-copy instead of `payload`. */
  transferPayloadBuffer?: ArrayBuffer;
  effectivePermissions: string[];
  limits: RuntimeLimits;
  maxHostCalls?: number;
  forceFallback?: boolean;
}

export interface WorkerInvokeResult {
  codec: Codec;
  payload: Uint8Array;
  engineUsed: ExecutionEngineMode;
  hostCalls: number;
}

export interface WebWorkerPoolOptions {
  workerFactory: () => Worker;
  maxWorkers?: number;
  rnxWasmJsUrl?: string;
  rnxWasmBinaryUrl?: string;
}

interface WorkerSlot {
  worker: Worker;
  busy: boolean;
}

interface ActiveTask {
  slot: WorkerSlot;
  callId: string;
  input: WorkerInvokeInput;
  hostCalls: number;
  timer: ReturnType<typeof setTimeout>;
  resolve: (value: WorkerInvokeResult) => void;
  reject: (err: RnxError) => void;
}

interface QueuedTask {
  input: WorkerInvokeInput;
  resolve: (value: WorkerInvokeResult) => void;
  reject: (err: RnxError) => void;
}

/**
 * Isolated Web Worker pool communicating exclusively via `postMessage(callId)` RPC with
 * `Transferable` `ArrayBuffer` payloads (no `SharedArrayBuffer` required, `ADR-003`).
 *
 * Each active invocation owns its Worker exclusively so `worker.terminate()` timeouts cleanly
 * abort runaway code without affecting concurrent calls.
 */
export class WebWorkerPool {
  private readonly workerFactory: () => Worker;
  private readonly maxWorkers: number;
  private readonly rnxWasmJsUrl?: string;
  private readonly rnxWasmBinaryUrl?: string;
  private readonly slots: WorkerSlot[] = [];
  private readonly activeByCallId = new Map<string, ActiveTask>();
  private readonly queue: QueuedTask[] = [];
  private readonly hostFunctions = new Map<string, WebHostFunctionHandler>();
  private permissionChecker?: PermissionCheckFn;
  private callSeq = 0;
  private disposed = false;

  constructor(options: WebWorkerPoolOptions) {
    this.workerFactory = options.workerFactory;
    this.maxWorkers = Math.max(1, options.maxWorkers ?? 4);
    this.rnxWasmJsUrl = options.rnxWasmJsUrl;
    this.rnxWasmBinaryUrl = options.rnxWasmBinaryUrl;
  }

  registerHostFunction(entry: WebHostFunctionHandler): void {
    this.hostFunctions.set(entry.spec.name, entry);
  }

  setPermissionChecker(checker?: PermissionCheckFn): void {
    this.permissionChecker = checker;
  }

  invoke(input: WorkerInvokeInput): Promise<WorkerInvokeResult> {
    if (this.disposed) {
      return Promise.reject(
        RnxError.create("OPERATION_ABORTED", 1401, "lifecycle", "WebWorkerPool has been disposed", {
          stage: "worker-pool",
        }),
      );
    }
    return new Promise<WorkerInvokeResult>((resolve, reject) => {
      const task: QueuedTask = { input, resolve, reject };
      this.queue.push(task);
      this.drainQueue();
    });
  }

  invalidateExtension(extensionId: string): void {
    const msg: MainToWorkerMessage = { type: "invalidate", extensionId };
    for (const slot of this.slots) {
      slot.worker.postMessage(msg, []);
    }
  }

  dispose(): void {
    this.disposed = true;
    for (const task of this.activeByCallId.values()) {
      clearTimeout(task.timer);
      task.reject(
        RnxError.create("OPERATION_ABORTED", 1401, "lifecycle", "WebWorkerPool disposed", {
          stage: "worker-pool",
        }),
      );
    }
    this.activeByCallId.clear();
    while (this.queue.length > 0) {
      const queued = this.queue.shift()!;
      queued.reject(
        RnxError.create("OPERATION_ABORTED", 1401, "lifecycle", "WebWorkerPool disposed", {
          stage: "worker-pool",
        }),
      );
    }
    for (const slot of this.slots) {
      slot.worker.terminate();
    }
    this.slots.length = 0;
  }

  private acquireSlot(): WorkerSlot | null {
    const idle = this.slots.find((slot) => !slot.busy);
    if (idle) {
      idle.busy = true;
      return idle;
    }
    if (this.slots.length < this.maxWorkers) {
      const worker = this.workerFactory();
      const slot: WorkerSlot = { worker, busy: true };
      worker.addEventListener("message", (event: MessageEvent<WorkerToMainMessage>) => {
        void this.handleWorkerMessage(slot, event.data);
      });
      worker.addEventListener("error", (event: ErrorEvent) => {
        this.handleWorkerCrash(
          slot,
          RnxError.create(
            "WASM_TRAP",
            1313,
            "wasm",
            `Web Worker crashed: ${event.message || "unknown worker error"}`,
            { reason: event.message || "worker error" },
          ),
        );
      });
      this.slots.push(slot);
      return slot;
    }
    return null;
  }

  private drainQueue(): void {
    while (this.queue.length > 0) {
      const slot = this.acquireSlot();
      if (!slot) {
        return;
      }
      const next = this.queue.shift()!;
      this.dispatch(slot, next);
    }
  }

  private dispatch(slot: WorkerSlot, queued: QueuedTask): void {
    this.callSeq += 1;
    const callId = `inv-${this.callSeq}`;
    const { input } = queued;

    const payloadBuffer = input.transferPayloadBuffer ?? toTransferableBuffer(input.payload);
    const transfer: Transferable[] = [payloadBuffer];

    let wasmBuffer: ArrayBuffer | undefined;
    if (input.wasmBytes) {
      // Copy module bytes so caller-held buffers stay usable across retries or worker restarts.
      const wasmCopy = new Uint8Array(input.wasmBytes.byteLength);
      wasmCopy.set(input.wasmBytes);
      wasmBuffer = wasmCopy.buffer;
      transfer.push(wasmBuffer);
    }

    const msg: MainToWorkerInvoke = {
      type: "invoke",
      callId,
      extensionId: input.extensionId,
      functionName: input.functionName,
      sha256: input.sha256,
      wasmBytes: wasmBuffer,
      codec: input.codec,
      payload: payloadBuffer,
      effectivePermissions: input.effectivePermissions,
      registeredHostFunctions: Array.from(this.hostFunctions.values(), (entry) => entry.spec),
      limits: input.limits,
      maxHostCalls: input.maxHostCalls ?? 64,
      forceFallback: input.forceFallback,
      rnxWasmJsUrl: this.rnxWasmJsUrl,
      rnxWasmBinaryUrl: this.rnxWasmBinaryUrl,
    };

    const timer = setTimeout(() => {
      const active = this.activeByCallId.get(callId);
      if (!active) {
        return;
      }
      this.activeByCallId.delete(callId);
      this.removeSlot(slot);
      slot.worker.terminate();
      active.reject(
        RnxError.create(
          "WASM_TIMEOUT",
          1311,
          "wasm",
          `Function '${input.functionName}' exceeded timeout of ${input.limits.timeoutMs} ms`,
          { function: input.functionName, timeoutMs: input.limits.timeoutMs },
        ),
      );
      this.drainQueue();
    }, input.limits.timeoutMs);

    this.activeByCallId.set(callId, {
      slot,
      callId,
      input,
      hostCalls: 0,
      timer,
      resolve: queued.resolve,
      reject: queued.reject,
    });

    slot.worker.postMessage(msg, transfer);
  }

  private async handleWorkerMessage(slot: WorkerSlot, msg: WorkerToMainMessage): Promise<void> {
    if (msg.type === "invoke-result") {
      const active = this.activeByCallId.get(msg.callId);
      if (!active) {
        return;
      }
      clearTimeout(active.timer);
      this.activeByCallId.delete(msg.callId);
      slot.busy = false;
      if (msg.ok) {
        active.resolve({
          codec: msg.codec,
          payload: new Uint8Array(msg.payload),
          engineUsed: msg.engineUsed,
          hostCalls: msg.hostCalls,
        });
      } else {
        active.reject(RnxError.fromWire(msg.error));
      }
      this.drainQueue();
      return;
    }

    if (msg.type === "host-call") {
      await this.handleHostCall(slot, msg);
    }
  }

  private async handleHostCall(slot: WorkerSlot, msg: WorkerToMainHostCall): Promise<void> {
    const active = this.activeByCallId.get(msg.invocationId);
    if (!active) {
      return;
    }

    const sendError = (err: RnxError) => {
      if (!this.activeByCallId.has(msg.invocationId)) {
        return;
      }
      const reply: MainToWorkerMessage = {
        type: "host-result",
        callId: msg.callId,
        ok: false,
        error: err.toWire(),
      };
      slot.worker.postMessage(reply, []);
    };

    active.hostCalls += 1;
    const cap = active.input.maxHostCalls ?? 64;
    if (active.hostCalls > cap) {
      sendError(
        RnxError.create(
          "WASM_TRAP",
          1313,
          "wasm",
          `Function '${active.input.functionName}' exceeded maxHostCalls (${cap})`,
          { function: active.input.functionName, reason: `exceeded maxHostCalls (${cap})` },
        ),
      );
      return;
    }

    const registered = this.hostFunctions.get(msg.hostFunction);
    if (!registered) {
      sendError(
        RnxError.create(
          "HOST_FUNCTION_ERROR",
          1315,
          "wasm",
          `Host function '${msg.hostFunction}' is not registered`,
          { hostFunction: msg.hostFunction, reason: "not registered" },
        ),
      );
      return;
    }

    const requiredPerm = registered.spec.requiredPermission;
    if (requiredPerm && !active.input.effectivePermissions.includes(requiredPerm)) {
      sendError(
        RnxError.create(
          "PERMISSION_DENIED",
          1312,
          "wasm",
          `Permission '${requiredPerm}' denied for '${msg.hostFunction}'`,
          {
            extensionId: active.input.extensionId,
            function: active.input.functionName,
            permission: requiredPerm,
          },
        ),
      );
      return;
    }

    if (this.permissionChecker) {
      const allowed = await this.permissionChecker({
        extensionId: active.input.extensionId,
        functionName: active.input.functionName,
        hostFunction: msg.hostFunction,
        permission: requiredPerm,
      });
      if (!allowed) {
        sendError(
          RnxError.create(
            "PERMISSION_DENIED",
            1312,
            "wasm",
            `Dynamic permission check denied '${msg.hostFunction}'`,
            {
              extensionId: active.input.extensionId,
              function: active.input.functionName,
              permission: requiredPerm ?? msg.hostFunction,
            },
          ),
        );
        return;
      }
    }

    try {
      const decodedInput = decodePayload(msg.codec, new Uint8Array(msg.payload));
      const context: HostCallContext = {
        extensionId: active.input.extensionId,
        functionName: active.input.functionName,
        hostFunction: msg.hostFunction,
        permission: requiredPerm,
      };
      const result = await registered.handler(decodedInput, msg.codec, context);
      const responseBytes = encodePayload(msg.codec, result);
      if (!this.activeByCallId.has(msg.invocationId)) {
        return;
      }
      const responseBuffer = toTransferableBuffer(responseBytes);
      const reply: MainToWorkerMessage = {
        type: "host-result",
        callId: msg.callId,
        ok: true,
        codec: msg.codec,
        payload: responseBuffer,
      };
      slot.worker.postMessage(reply, [responseBuffer]);
    } catch (err) {
      sendError(RnxError.fromUnknown(err, `Host function '${msg.hostFunction}' failed`));
    }
  }

  private handleWorkerCrash(slot: WorkerSlot, err: RnxError): void {
    for (const [callId, active] of this.activeByCallId.entries()) {
      if (active.slot === slot) {
        clearTimeout(active.timer);
        this.activeByCallId.delete(callId);
        active.reject(err);
      }
    }
    this.removeSlot(slot);
    slot.worker.terminate();
    this.drainQueue();
  }

  private removeSlot(target: WorkerSlot): void {
    const idx = this.slots.indexOf(target);
    if (idx !== -1) {
      this.slots.splice(idx, 1);
    }
  }
}
