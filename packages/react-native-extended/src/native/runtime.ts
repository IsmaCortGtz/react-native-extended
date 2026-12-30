import { codecFromNumber, codecToNumber, decodePayload, encodePayload } from "../codec.js";
import {
  type Codec,
  type HostCallContext,
  type InstalledExtensionRecord,
  type Manifest,
  type PermissionCheckFn,
  type PresetName,
  RnxError,
  type RuntimeLimits,
  type SignaturePolicy,
  type SignatureVerification,
  type ValidatedPackage,
  type ValidationCallbacks,
  type ValidationLimits,
  type VerifyOnLoad,
} from "../types.js";
import type { DownloadProgress } from "../repository.js";
import { getNativeRnxModule, type RnxNativeModuleSpec } from "./NativeRnxExtended.js";
import { NativeStorageBackend } from "./storage.js";

export interface NativeExtensionRuntimeOptions {
  appVersion: string;
  libraryVersion?: string;
  sandboxRoot?: string;
  nativeModule?: RnxNativeModuleSpec;
  defaultLimits?: Partial<RuntimeLimits>;
}

export interface NativeInstallOptions {
  preset?: PresetName;
  limits?: ValidationLimits;
  signaturePolicy?: SignaturePolicy;
  source?: string;
  callbacks?: ValidationCallbacks;
}

export interface NativeCallOptions {
  codec?: Codec;
  limits?: Partial<RuntimeLimits>;
  maxHostCalls?: number;
}

export interface NativeCallResult<T> {
  data: T;
  codec: Codec;
  fuelConsumed: number;
  hostCalls: number;
}

interface RegisteredHostEntry {
  requiredPermission?: string;
  defaultCodec: Codec;
  isAsync: boolean;
  handler: (payload: unknown, codec: Codec, context: HostCallContext) => unknown | Promise<unknown>;
}

interface HostCallMetaWire {
  extensionId: string;
  functionName: string;
  hostFunction: string;
  codec: Codec;
  requiredPermission?: string;
}

const DEFAULT_RUNTIME_LIMITS: RuntimeLimits = {
  maxMemoryPages: 256,
  maxTableElements: 1024,
  fuelLimit: 10_000_000,
  timeoutMs: 5_000,
  maxPayloadBytes: 16 * 1024 * 1024,
  verifyOnLoad: "wasm-only",
};

function toExactArrayBuffer(bytes: Uint8Array): ArrayBuffer {
  if (bytes.byteOffset === 0 && bytes.byteLength === bytes.buffer.byteLength) {
    return bytes.buffer as ArrayBuffer;
  }
  const copy = new Uint8Array(bytes.byteLength);
  copy.set(bytes);
  return copy.buffer;
}

/**
 * React Native New Architecture runtime coordinating `NativeStorageBackend`, non-blocking
 * Rust worker execution through `RnxExtended` CxxTurboModule, dynamic `onPermissionCheck`,
 * and streaming `file://` installation with cooperative abort.
 */
export class NativeExtensionRuntime {
  readonly storage: NativeStorageBackend;
  readonly nativeModule: RnxNativeModuleSpec;
  readonly appVersion: string;
  readonly libraryVersion?: string;
  private readonly defaultLimits: RuntimeLimits;
  private readonly hostFunctions = new Map<string, RegisteredHostEntry>();
  private readonly activeCallbacks = new Map<string, ValidationCallbacks>();
  private readonly activeDownloadCallbacks = new Map<
    string,
    (progress: DownloadProgress, abort: () => void) => void
  >();
  private permissionChecker?: PermissionCheckFn;
  private opSeq = 0;

  constructor(options: NativeExtensionRuntimeOptions) {
    this.nativeModule = options.nativeModule ?? getNativeRnxModule();
    this.appVersion = options.appVersion;
    this.libraryVersion = options.libraryVersion;
    this.defaultLimits = { ...DEFAULT_RUNTIME_LIMITS, ...options.defaultLimits };
    this.storage = new NativeStorageBackend({
      sandboxRoot: options.sandboxRoot,
      nativeModule: this.nativeModule,
      defaultVerifyOnLoad: this.defaultLimits.verifyOnLoad,
    });

    this.nativeModule.setHostCallDispatcher((callId, metaJson, payload) => {
      void this.handleHostCall(callId, metaJson, payload);
    });
    this.nativeModule.setValidationEventDispatcher((operationId, eventJson) => {
      this.handleValidationEvent(operationId, eventJson);
    });
  }

  get coreVersion(): string {
    return this.nativeModule.getCoreVersion();
  }

  registerHostFunction(
    name: string,
    options: {
      permission?: string;
      codec?: Codec;
      isAsync?: boolean;
      handler: (
        payload: unknown,
        codec: Codec,
        context: HostCallContext,
      ) => unknown | Promise<unknown>;
    },
  ): void {
    const defaultCodec = options.codec ?? "json";
    const isAsync = options.isAsync ?? true;
    this.hostFunctions.set(name, {
      requiredPermission: options.permission,
      defaultCodec,
      isAsync,
      handler: options.handler,
    });
    this.nativeModule.registerHostFunction(
      JSON.stringify({
        name,
        requiredPermission: options.permission,
        defaultCodec,
        isAsync,
      }),
    );
  }

  setPermissionChecker(checker?: PermissionCheckFn): void {
    this.permissionChecker = checker;
  }

  async validateAndExtractFile(
    zipPath: string,
    destDir: string,
    options: NativeInstallOptions = {},
  ): Promise<ValidatedPackage> {
    this.opSeq += 1;
    const operationId = `stage-${this.opSeq}`;
    if (options.callbacks) {
      this.activeCallbacks.set(operationId, options.callbacks);
    }

    const stagingRoot = `${this.storage.sandboxRoot}/staging`;
    const optsJson = JSON.stringify({
      appVersion: this.appVersion,
      libraryVersion: this.libraryVersion,
      preset: options.preset,
      limits: options.limits,
      signaturePolicy: options.signaturePolicy,
    });

    try {
      const summaryJson = await this.nativeModule.validateAndExtractFile(
        operationId,
        zipPath,
        stagingRoot,
        destDir,
        optsJson,
      );
      return JSON.parse(summaryJson) as ValidatedPackage;
    } catch (err) {
      throw RnxError.fromUnknown(err, "Failed to validate extension from file");
    } finally {
      this.activeCallbacks.delete(operationId);
    }
  }

  async validateAndExtractBytes(
    zipBytes: Uint8Array,
    destDir: string,
    options: NativeInstallOptions = {},
  ): Promise<ValidatedPackage> {
    this.opSeq += 1;
    const operationId = `stage-${this.opSeq}`;
    if (options.callbacks) {
      this.activeCallbacks.set(operationId, options.callbacks);
    }

    const stagingRoot = `${this.storage.sandboxRoot}/staging`;
    const optsJson = JSON.stringify({
      appVersion: this.appVersion,
      libraryVersion: this.libraryVersion,
      preset: options.preset,
      limits: options.limits,
      signaturePolicy: options.signaturePolicy,
    });

    try {
      const summaryJson = await this.nativeModule.validateAndExtractBytes(
        operationId,
        toExactArrayBuffer(zipBytes),
        stagingRoot,
        destDir,
        optsJson,
      );
      return JSON.parse(summaryJson) as ValidatedPackage;
    } catch (err) {
      throw RnxError.fromUnknown(err, "Failed to validate extension from bytes");
    } finally {
      this.activeCallbacks.delete(operationId);
    }
  }

  async commitStaged(
    stagedDir: string,
    summary: ValidatedPackage,
    source?: string,
  ): Promise<InstalledExtensionRecord> {
    try {
      const json = this.nativeModule.storageCommitStaged(
        this.storage.sandboxRoot,
        stagedDir,
        JSON.stringify(summary),
        source ?? "",
      );
      return JSON.parse(json) as InstalledExtensionRecord;
    } catch (err) {
      throw RnxError.fromUnknown(err, "Failed to commit staged extension");
    }
  }

  cleanupStaged(stagedDir: string): void {
    try {
      this.nativeModule.storageCleanupStaged(this.storage.sandboxRoot, stagedDir);
    } catch {
      // Best-effort cleanup during rollback.
    }
  }

  async installFromFile(
    zipPath: string,
    options: NativeInstallOptions = {},
  ): Promise<InstalledExtensionRecord> {
    this.opSeq += 1;
    const operationId = `install-${this.opSeq}`;
    if (options.callbacks) {
      this.activeCallbacks.set(operationId, options.callbacks);
    }

    const optsJson = JSON.stringify({
      appVersion: this.appVersion,
      libraryVersion: this.libraryVersion,
      preset: options.preset,
      limits: options.limits,
      signaturePolicy: options.signaturePolicy,
    });

    try {
      return await this.storage.installFromFile(
        operationId,
        zipPath,
        optsJson,
        options.source ?? "",
      );
    } finally {
      this.activeCallbacks.delete(operationId);
    }
  }

  async call<T = unknown>(
    extensionId: string,
    functionName: string,
    input: unknown,
    options: NativeCallOptions = {},
  ): Promise<NativeCallResult<T>> {
    this.opSeq += 1;
    const operationId = `call-${this.opSeq}`;
    const record = await this.storage.get(extensionId);
    if (!record) {
      throw RnxError.create(
        "EXTENSION_NOT_FOUND",
        1403,
        "lifecycle",
        `Extension '${extensionId}' is not installed`,
        { extensionId },
      );
    }
    const fnEntry = record.manifest.functions.find((fn) => fn.name === functionName);
    if (!fnEntry) {
      throw RnxError.create(
        "FUNCTION_NOT_FOUND",
        1407,
        "lifecycle",
        `Function '${functionName}' not found in extension '${extensionId}'`,
        { extensionId, function: functionName },
      );
    }

    const codec = options.codec ?? fnEntry.inputCodec ?? fnEntry.codec ?? "json";
    const payloadBytes = encodePayload(codec, input);
    const limits: RuntimeLimits = {
      ...this.defaultLimits,
      ...options.limits,
    };
    const requestJson = JSON.stringify({
      codec,
      limits,
      maxHostCalls: options.maxHostCalls,
    });

    try {
      const result = await this.nativeModule.invokeInstalled(
        operationId,
        this.storage.sandboxRoot,
        extensionId,
        functionName,
        requestJson,
        toExactArrayBuffer(payloadBytes),
      );
      const outCodec = codecFromNumber(result.codec);
      const data = decodePayload<T>(outCodec, new Uint8Array(result.payload));
      const meta = JSON.parse(result.metaJson) as {
        fuelConsumed: number;
        hostCalls: number;
      };
      return {
        data,
        codec: outCodec,
        fuelConsumed: meta.fuelConsumed,
        hostCalls: meta.hostCalls,
      };
    } catch (err) {
      throw RnxError.fromUnknown(err, `Failed invoking '${extensionId}::${functionName}'`);
    }
  }

  async getAssetUri(
    extensionId: string,
    path: string,
    verifyOnLoad?: VerifyOnLoad,
  ): Promise<string> {
    return this.storage.getAssetUri(extensionId, path, verifyOnLoad);
  }

  async readAssetBytes(
    extensionId: string,
    path: string,
    verifyOnLoad?: VerifyOnLoad,
  ): Promise<Uint8Array> {
    return this.storage.readAssetBytes(extensionId, path, verifyOnLoad);
  }

  async verifyExtension(extensionId: string, verifyOnLoad?: VerifyOnLoad): Promise<void> {
    return this.storage.verifyExtension(extensionId, verifyOnLoad);
  }

  async uninstall(extensionId: string): Promise<void> {
    return this.storage.uninstall(extensionId);
  }

  hasNativeDownloader(): boolean {
    return (
      typeof this.nativeModule.downloadToFile === "function" &&
      (this.nativeModule.hasNativeDownloader?.() ?? false)
    );
  }

  async downloadToTempFile(
    url: string,
    options: {
      maxBytes?: number;
      timeoutMs?: number;
      headers?: Record<string, string>;
      signal?: AbortSignal;
      onDownloadProgress?: (progress: DownloadProgress, abort: () => void) => void;
    } = {},
  ): Promise<{ path: string; bytesWritten: number; statusCode: number }> {
    const downloadToFile = this.nativeModule.downloadToFile;
    if (typeof downloadToFile !== "function" || !this.hasNativeDownloader()) {
      throw RnxError.create(
        "INTERNAL_ERROR",
        1999,
        "repository",
        "Platform-native streaming downloader is unavailable",
      );
    }
    this.opSeq += 1;
    const opId = `dl-${this.opSeq}`;
    const sandbox = this.nativeModule.getDefaultSandboxRoot();
    const destPath = `${sandbox.replace(/\/+$/, "")}/downloads/${opId}.zip`;
    if (options.onDownloadProgress) {
      this.activeDownloadCallbacks.set(opId, options.onDownloadProgress);
    }
    const onAbort = () => {
      this.nativeModule.abortOperation(opId);
    };
    if (options.signal) {
      if (options.signal.aborted) {
        this.activeDownloadCallbacks.delete(opId);
        throw RnxError.create(
          "OPERATION_ABORTED",
          1401,
          "repository",
          "Download aborted before starting",
        );
      }
      options.signal.addEventListener("abort", onAbort, { once: true });
    }
    try {
      const json = await downloadToFile(
        opId,
        url,
        destPath,
        JSON.stringify({
          maxBytes: options.maxBytes ?? 0,
          timeoutMs: options.timeoutMs ?? 30_000,
          headers: options.headers ?? {},
        }),
      );
      return JSON.parse(json) as { path: string; bytesWritten: number; statusCode: number };
    } catch (err) {
      this.removeTempFile(destPath);
      throw RnxError.fromUnknown(err, `Failed downloading '${url}'`);
    } finally {
      this.activeDownloadCallbacks.delete(opId);
      if (options.signal) {
        options.signal.removeEventListener("abort", onAbort);
      }
    }
  }

  removeTempFile(path: string): void {
    this.nativeModule.removeTempFile?.(path);
  }

  dispose(): void {
    this.activeCallbacks.clear();
    this.activeDownloadCallbacks.clear();
    this.nativeModule.setHostCallDispatcher(null);
    this.nativeModule.setValidationEventDispatcher(null);
    this.storage.dispose();
  }

  private handleValidationEvent(operationId: string, eventJson: string): void {
    const abort = () => {
      this.nativeModule.abortOperation(operationId);
    };
    const dlCallback = this.activeDownloadCallbacks.get(operationId);
    if (dlCallback) {
      const parsed = JSON.parse(eventJson) as {
        type: string;
        progress?: { receivedBytes: number; totalBytes: number | null };
      };
      if (parsed.type === "downloadProgress" && parsed.progress) {
        dlCallback(
          {
            receivedBytes: parsed.progress.receivedBytes,
            totalBytes: parsed.progress.totalBytes ?? parsed.progress.receivedBytes,
          },
          abort,
        );
      }
      return;
    }

    const callbacks = this.activeCallbacks.get(operationId);
    if (!callbacks) {
      return;
    }
    const event = JSON.parse(eventJson) as
      | { type: "manifest"; manifest: Manifest; signature: SignatureVerification }
      | { type: "entry"; entry: Parameters<NonNullable<ValidationCallbacks["onEntry"]>>[0] }
      | {
          type: "progress";
          progress: Parameters<NonNullable<ValidationCallbacks["onProgress"]>>[0];
        }
      | {
          type: "suspicious";
          warning: Parameters<NonNullable<ValidationCallbacks["onSuspicious"]>>[0];
        };

    if (event.type === "manifest") {
      callbacks.onManifest?.(event.manifest, event.signature, abort);
    } else if (event.type === "entry") {
      callbacks.onEntry?.(event.entry, abort);
    } else if (event.type === "progress") {
      callbacks.onProgress?.(event.progress, abort);
    } else if (event.type === "suspicious") {
      callbacks.onSuspicious?.(event.warning, abort);
    }
  }

  private async handleHostCall(
    callId: number,
    metaJson: string,
    payload: ArrayBuffer,
  ): Promise<void> {
    const reject = (err: RnxError) => {
      this.nativeModule.rejectHostCall(callId, JSON.stringify(err.toWire()));
    };

    let meta: HostCallMetaWire;
    try {
      meta = JSON.parse(metaJson) as HostCallMetaWire;
    } catch (err) {
      reject(RnxError.fromUnknown(err, "Malformed host call metadata"));
      return;
    }

    const entry = this.hostFunctions.get(meta.hostFunction);
    if (!entry) {
      reject(
        RnxError.create(
          "HOST_FUNCTION_ERROR",
          1315,
          "wasm",
          `Host function '${meta.hostFunction}' is not registered`,
          { hostFunction: meta.hostFunction },
        ),
      );
      return;
    }

    if (this.permissionChecker) {
      try {
        const allowed = await this.permissionChecker({
          extensionId: meta.extensionId,
          functionName: meta.functionName,
          hostFunction: meta.hostFunction,
          permission: entry.requiredPermission,
        });
        if (!allowed) {
          reject(
            RnxError.create(
              "PERMISSION_DENIED",
              1312,
              "wasm",
              `Dynamic permission check denied '${meta.hostFunction}'`,
              {
                extensionId: meta.extensionId,
                function: meta.functionName,
                permission: entry.requiredPermission ?? meta.hostFunction,
              },
            ),
          );
          return;
        }
      } catch (err) {
        reject(RnxError.fromUnknown(err, "Permission checker threw"));
        return;
      }
    }

    try {
      const decoded = decodePayload(meta.codec, new Uint8Array(payload));
      const context: HostCallContext = {
        extensionId: meta.extensionId,
        functionName: meta.functionName,
        hostFunction: meta.hostFunction,
        permission: entry.requiredPermission,
      };
      const result = await entry.handler(decoded, meta.codec, context);
      const responseBytes = encodePayload(meta.codec, result);
      this.nativeModule.resolveHostCall(
        callId,
        codecToNumber(meta.codec),
        toExactArrayBuffer(responseBytes),
      );
    } catch (err) {
      reject(RnxError.fromUnknown(err, `Host function '${meta.hostFunction}' failed`));
    }
  }
}
