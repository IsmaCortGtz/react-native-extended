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
  type StagedFile,
  type ValidatedPackage,
  type ValidationCallbacks,
  type ValidationLimits,
  effectiveFunctionPermissions,
  effectiveInputCodec,
} from "../types.js";
import { decodePayload, encodePayload } from "./abi.js";
import { WebStorageBackend, type WebStorageBackendOptions } from "./storage/webStorage.js";
import { type ExecutionEngineMode } from "./worker/protocol.js";
import { WebWorkerPool, type WebWorkerPoolOptions } from "./worker/pool.js";

interface RnxWasmValidatorModule {
  default(opts?: { module_or_path?: string | ArrayBuffer | Uint8Array }): Promise<unknown>;
  coreVersion(): string;
  validateExtensionZip(
    zipBytes: Uint8Array,
    optionsJson: string,
    onEvent?: (eventJson: string) => boolean,
  ): {
    summaryJson: string;
    files: Array<{ path: string; bytes: Uint8Array }>;
  };
}

export interface WebExtensionRuntimeOptions extends WebStorageBackendOptions, WebWorkerPoolOptions {
  appVersion: string;
  libraryVersion?: string;
}

export interface WebInstallOptions {
  preset?: PresetName;
  limits?: ValidationLimits;
  signaturePolicy?: SignaturePolicy;
  source?: string;
  callbacks?: ValidationCallbacks;
}

export interface WebCallOptions {
  codec?: Codec;
  limits?: Partial<RuntimeLimits>;
  maxHostCalls?: number;
  forceFallback?: boolean;
  /** Optional standalone buffer transferred zero-copy into the Worker. */
  transferPayloadBuffer?: ArrayBuffer;
}

export interface WebCallResult<T> {
  data: T;
  codec: Codec;
  engineUsed: ExecutionEngineMode;
  hostCalls: number;
}

const DEFAULT_RUNTIME_LIMITS: RuntimeLimits = {
  maxMemoryPages: 256,
  maxTableElements: 1024,
  fuelLimit: 10_000_000,
  timeoutMs: 5_000,
  maxPayloadBytes: 16 * 1024 * 1024,
  verifyOnLoad: "wasm-only",
};

/**
 * End-to-end Web runtime combining `rnx-wasm` ZIP validation parity, OPFS + ACID IndexedDB
 * storage, managed Blob URLs, and the isolated Web Worker pool (native WASM + JSPI with
 * automatic resumable `wasmi` fallback).
 */
export class WebExtensionRuntime {
  readonly storage: WebStorageBackend;
  readonly workerPool: WebWorkerPool;
  private readonly appVersion: string;
  private readonly libraryVersion?: string;
  private readonly rnxWasmJsUrl?: string;
  private readonly rnxWasmBinaryUrl?: string;
  private validatorMod: RnxWasmValidatorModule | null = null;
  private validatorPromise: Promise<RnxWasmValidatorModule> | null = null;

  constructor(options: WebExtensionRuntimeOptions) {
    this.appVersion = options.appVersion;
    this.libraryVersion = options.libraryVersion;
    this.rnxWasmJsUrl = options.rnxWasmJsUrl;
    this.rnxWasmBinaryUrl = options.rnxWasmBinaryUrl;
    this.storage = new WebStorageBackend({
      dbName: options.dbName,
      opfsRoot: options.opfsRoot,
    });
    this.workerPool = new WebWorkerPool({
      workerFactory: options.workerFactory,
      maxWorkers: options.maxWorkers,
      rnxWasmJsUrl: options.rnxWasmJsUrl,
      rnxWasmBinaryUrl: options.rnxWasmBinaryUrl,
    });
  }

  async init(): Promise<void> {
    await this.ensureValidator();
  }

  /**
   * Validates a `.zip` package using `rnx-wasm` without committing to OPFS or IndexedDB.
   * Enables two-phase stage -> policy check -> commit/rollback inside `ExtensionManager`.
   */
  async validateBytes(
    zipBytes: Uint8Array,
    options: WebInstallOptions = {},
  ): Promise<{ validated: ValidatedPackage; files: StagedFile[] }> {
    const validator = await this.ensureValidator();
    let aborted = false;
    const abort = () => {
      aborted = true;
    };

    const optsJson = JSON.stringify({
      appVersion: this.appVersion,
      libraryVersion: this.libraryVersion,
      preset: options.preset,
      limits: options.limits,
      signaturePolicy: options.signaturePolicy,
    });

    const onEvent = options.callbacks
      ? (eventJson: string): boolean => {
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
            options.callbacks?.onManifest?.(event.manifest, event.signature, abort);
          } else if (event.type === "entry") {
            options.callbacks?.onEntry?.(event.entry, abort);
          } else if (event.type === "progress") {
            options.callbacks?.onProgress?.(event.progress, abort);
          } else if (event.type === "suspicious") {
            options.callbacks?.onSuspicious?.(event.warning, abort);
          }
          return !aborted;
        }
      : undefined;

    try {
      const raw = validator.validateExtensionZip(zipBytes, optsJson, onEvent);
      const validated = JSON.parse(raw.summaryJson) as ValidatedPackage;
      const files = raw.files.map((entry) => ({
        path: entry.path,
        bytes: entry.bytes,
      }));
      return { validated, files };
    } catch (err) {
      throw RnxError.fromUnknown(err, "Extension validation failed");
    }
  }

  private async ensureValidator(): Promise<RnxWasmValidatorModule> {
    if (this.validatorMod) {
      return this.validatorMod;
    }
    if (!this.rnxWasmJsUrl) {
      throw RnxError.create(
        "CONFIG_INVALID",
        1601,
        "config",
        "rnxWasmJsUrl is required to load rnx-wasm validator",
        { field: "rnxWasmJsUrl", reason: "missing URL" },
      );
    }
    if (!this.validatorPromise) {
      const jsUrl = this.rnxWasmJsUrl;
      const binUrl = this.rnxWasmBinaryUrl;
      this.validatorPromise = (async () => {
        const mod = (await import(/* @vite-ignore */ jsUrl)) as RnxWasmValidatorModule;
        await mod.default(binUrl ? { module_or_path: binUrl } : undefined);
        this.validatorMod = mod;
        return mod;
      })();
    }
    return this.validatorPromise;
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
    this.workerPool.registerHostFunction({
      spec: {
        name,
        requiredPermission: options.permission,
        defaultCodec: options.codec ?? "json",
        isAsync: options.isAsync ?? true,
      },
      handler: options.handler,
    });
  }

  setPermissionChecker(checker?: PermissionCheckFn): void {
    this.workerPool.setPermissionChecker(checker);
  }

  async installFromBytes(
    zipBytes: Uint8Array,
    options: WebInstallOptions = {},
  ): Promise<InstalledExtensionRecord> {
    const validator = await this.ensureValidator();
    let aborted = false;
    const abort = () => {
      aborted = true;
    };

    const optsJson = JSON.stringify({
      appVersion: this.appVersion,
      libraryVersion: this.libraryVersion,
      preset: options.preset,
      limits: options.limits,
      signaturePolicy: options.signaturePolicy,
    });

    const onEvent = options.callbacks
      ? (eventJson: string): boolean => {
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
            options.callbacks?.onManifest?.(event.manifest, event.signature, abort);
          } else if (event.type === "entry") {
            options.callbacks?.onEntry?.(event.entry, abort);
          } else if (event.type === "progress") {
            options.callbacks?.onProgress?.(event.progress, abort);
          } else if (event.type === "suspicious") {
            options.callbacks?.onSuspicious?.(event.warning, abort);
          }
          return !aborted;
        }
      : undefined;

    let validated: ValidatedPackage;
    let files: StagedFile[];
    try {
      const raw = validator.validateExtensionZip(zipBytes, optsJson, onEvent);
      validated = JSON.parse(raw.summaryJson) as ValidatedPackage;
      files = raw.files.map((entry) => ({
        path: entry.path,
        bytes: entry.bytes,
      }));
    } catch (err) {
      throw RnxError.fromUnknown(err, "Extension validation failed");
    }

    const existing = await this.storage.get(validated.manifest.id);
    const tofuFingerprint =
      validated.signature.status === "verified"
        ? validated.signature.fingerprint
        : (existing?.tofuFingerprint ?? null);
    const now = new Date().toISOString();

    const committed = await this.storage.installOrUpgrade(
      {
        id: validated.manifest.id,
        name: validated.manifest.name,
        version: validated.manifest.version,
        enabled: existing?.enabled ?? true,
        manifest: validated.manifest,
        signature: validated.signature,
        tofuFingerprint,
        installedAt: existing?.installedAt ?? now,
        updatedAt: now,
        source: options.source,
      },
      files,
    );

    if (existing) {
      this.workerPool.invalidateExtension(committed.id);
    }
    return committed;
  }

  getExtension(id: string): Promise<InstalledExtensionRecord | null> {
    return this.storage.get(id);
  }

  listExtensions(): Promise<InstalledExtensionRecord[]> {
    return this.storage.list();
  }

  getAssetUri(id: string, path: string): Promise<string> {
    return this.storage.getAssetUri(id, path);
  }

  readAssetBytes(id: string, path: string): Promise<Uint8Array> {
    return this.storage.readAssetBytes(id, path);
  }

  revokeAssetUri(uri: string): void {
    this.storage.revokeAssetUri(uri);
  }

  async uninstall(id: string): Promise<void> {
    this.workerPool.invalidateExtension(id);
    await this.storage.uninstall(id);
  }

  async call<TInput, TOutput>(
    extensionId: string,
    functionName: string,
    input: TInput,
    options: WebCallOptions = {},
  ): Promise<WebCallResult<TOutput>> {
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
    if (!record.enabled) {
      throw RnxError.create(
        "EXTENSION_DISABLED",
        1404,
        "lifecycle",
        `Extension '${extensionId}' is disabled`,
        { extensionId },
      );
    }
    const fn = record.manifest.functions.find((entry) => entry.name === functionName);
    if (!fn) {
      throw RnxError.create(
        "FUNCTION_NOT_FOUND",
        1407,
        "lifecycle",
        `Function '${functionName}' not found in extension '${extensionId}'`,
        { extensionId, function: functionName },
      );
    }

    const wasmBytes = await this.storage.readWasmBytes(extensionId, fn.path);
    const codec = options.codec ?? effectiveInputCodec(fn);
    const payload = options.transferPayloadBuffer ? new Uint8Array(0) : encodePayload(codec, input);
    const limits: RuntimeLimits = {
      ...DEFAULT_RUNTIME_LIMITS,
      ...options.limits,
    };

    const result = await this.workerPool.invoke({
      extensionId,
      functionName: fn.name,
      sha256: fn.sha256,
      wasmBytes,
      codec,
      payload,
      transferPayloadBuffer: options.transferPayloadBuffer,
      effectivePermissions: effectiveFunctionPermissions(record.manifest, fn),
      limits,
      maxHostCalls: options.maxHostCalls,
      forceFallback: options.forceFallback,
    });

    return {
      data: decodePayload<TOutput>(result.codec, result.payload),
      codec: result.codec,
      engineUsed: result.engineUsed,
      hostCalls: result.hostCalls,
    };
  }

  dispose(): void {
    this.workerPool.dispose();
    this.storage.dispose();
  }
}
