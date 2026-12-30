import {
  type CallOverrides,
  type ExtensionConfigOverride,
  type GlobalConfigInput,
  type SignaturePolicyInput,
  normalizeSignaturePolicy,
  resolveRuntimeConfig,
  resolveValidationConfig,
  validateRuntimeLimits,
  validateSignaturePolicy,
  validateValidationLimits,
} from "./presets.js";
import {
  type AvailableUpdate,
  type CatalogExtensionItem,
  type DownloadProgress,
  RepositoryClient,
  type RepositoryConfig,
} from "./repository.js";
import {
  ExtensionRegistry,
  type InstallPolicyOptions,
  type PermissionChangeHandler,
  type RegistryStorage,
  resolveTofuPolicy,
} from "./registry.js";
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
  type ValidationCallbacks,
  type ValidationLimits,
  type VerifyOnLoad,
} from "./types.js";

export interface StageOptions {
  preset?: PresetName;
  limits?: ValidationLimits;
  signaturePolicy?: SignaturePolicy;
  source?: string;
  callbacks?: ValidationCallbacks;
}

export interface StagedInstallation {
  manifest: Manifest;
  signature: SignatureVerification;
  commit(): Promise<InstalledExtensionRecord>;
  rollback(): Promise<void>;
}

export interface ManagerCallRuntimeOptions {
  codec?: Codec;
  limits?: Partial<RuntimeLimits>;
  maxHostCalls?: number;
  forceFallback?: boolean;
  transferPayloadBuffer?: ArrayBuffer;
}

export interface ManagerCallResult<T> {
  data: T;
  codec: Codec;
  hostCalls: number;
  engineUsed?: string;
  fuelConsumed?: number;
}

export interface HostFunctionRegistration {
  permission?: string;
  codec?: Codec;
  isAsync?: boolean;
  handler: (payload: unknown, codec: Codec, context: HostCallContext) => unknown | Promise<unknown>;
}

export interface ManagerStorage extends RegistryStorage {
  getAssetUri(id: string, path: string, verifyOnLoad?: VerifyOnLoad): Promise<string>;
  readAssetBytes(id: string, path: string, verifyOnLoad?: VerifyOnLoad): Promise<Uint8Array>;
  revokeAssetUri(uri: string): void;
  revokeExtensionAssetUris(id: string): void;
}

export interface StreamingDownloadResult {
  path: string;
  bytesWritten: number;
  statusCode: number;
}

export interface StreamingDownloadOptions {
  maxBytes?: number;
  timeoutMs?: number;
  headers?: Record<string, string>;
  signal?: AbortSignal;
  onDownloadProgress?: (progress: DownloadProgress, abort: () => void) => void;
}

/** Platform runtime adapter implemented for Web and React Native New Architecture. */
export interface RuntimeAdapter {
  platform: "ios" | "android" | "web";
  storage: ManagerStorage;
  registerHostFunction(name: string, options: HostFunctionRegistration): void;
  setPermissionChecker(checker?: PermissionCheckFn): void;
  stageFromBytes?(zipBytes: Uint8Array, options: StageOptions): Promise<StagedInstallation>;
  stageFromFile?(zipPath: string, options: StageOptions): Promise<StagedInstallation>;
  downloadToTempFile?(
    url: string,
    options?: StreamingDownloadOptions,
  ): Promise<StreamingDownloadResult>;
  removeTempFile?(path: string): void | Promise<void>;
  call<TInput, TOutput>(
    extensionId: string,
    functionName: string,
    input: TInput,
    options?: ManagerCallRuntimeOptions,
  ): Promise<ManagerCallResult<TOutput>>;
  dispose(): void;
}

export interface ExtensionManagerOptions {
  appVersion: string;
  libraryVersion?: string;
  appId?: string;
  adapter: RuntimeAdapter;
  preset?: PresetName;
  limits?: Partial<ValidationLimits>;
  runtimeLimits?: Partial<RuntimeLimits>;
  signaturePolicy?: SignaturePolicyInput;
  trustedPublicKeys?: string[];
  extensionOverrides?: Record<string, ExtensionConfigOverride>;
  onPermissionCheck?: PermissionCheckFn;
  onPermissionChange?: PermissionChangeHandler;
  allowDowngrade?: boolean;
  allowPermissionEscalation?: boolean;
  fetchImpl?: typeof fetch;
}

export interface ManagerCallOptions extends ManagerCallRuntimeOptions, CallOverrides {}

export interface InstallFromRepositoryOptions extends InstallOptions {
  repositoryId?: string;
  version?: string;
  maxZipSize?: number;
  signal?: AbortSignal;
  onDownloadProgress?: (progress: DownloadProgress) => void;
}

export interface InstallFromUrlOptions extends InstallOptions {
  maxZipSize?: number;
  timeoutMs?: number;
  headers?: Record<string, string>;
  signal?: AbortSignal;
  onDownloadProgress?: (progress: DownloadProgress) => void;
}

export interface InstallOptions extends InstallPolicyOptions, ValidationCallbacks {
  preset?: PresetName;
  limits?: ValidationLimits;
  signaturePolicy?: SignaturePolicy;
  source?: string;
  /**
   * Optional async hook invoked after staging, manifest/policy checks, and TOFU checks,
   * right before committing. Returning `false` or throwing rolls back the staged install
   * and rejects with `OPERATION_ABORTED` (1401).
   */
  onBeforeCommit?: (
    manifest: Manifest,
    signature: SignatureVerification,
  ) => boolean | Promise<boolean>;
}

/**
 * High-level lifecycle manager enforcing duplicate detection, atomic two-phase upgrades with
 * rollback, anti-downgrade, TOFU pinning continuity, and permission escalation approvals.
 */
export class ExtensionManager {
  readonly appVersion: string;
  readonly libraryVersion: string;
  readonly appId: string;
  readonly adapter: RuntimeAdapter;
  readonly registry: ExtensionRegistry;
  readonly repositories: RepositoryClient;
  private readonly globalConfig: GlobalConfigInput;
  private readonly extensionOverrides = new Map<string, ExtensionConfigOverride>();
  private readonly defaultPermissionChange?: PermissionChangeHandler;
  private readonly defaultAllowDowngrade: boolean;
  private readonly defaultAllowPermissionEscalation: boolean;
  private readonly hasCustomFetchImpl: boolean;

  constructor(options: ExtensionManagerOptions) {
    this.appVersion = options.appVersion;
    this.libraryVersion = options.libraryVersion ?? "0.2.3";
    this.appId = options.appId ?? "app";
    this.adapter = options.adapter;
    this.hasCustomFetchImpl = options.fetchImpl !== undefined;
    this.registry = new ExtensionRegistry(options.adapter.storage);
    this.repositories = new RepositoryClient({
      appVersion: this.appVersion,
      libraryVersion: this.libraryVersion,
      platform: this.adapter.platform,
      appId: this.appId,
      fetchImpl: options.fetchImpl,
    });
    this.globalConfig = {
      preset: options.preset,
      limits: options.limits,
      runtimeLimits: options.runtimeLimits,
      signaturePolicy: options.signaturePolicy,
      trustedPublicKeys: options.trustedPublicKeys,
    };
    if (options.extensionOverrides) {
      for (const [extId, override] of Object.entries(options.extensionOverrides)) {
        this.extensionOverrides.set(extId, override);
      }
    }
    // Validate base configuration eagerly on construction.
    resolveValidationConfig(this.globalConfig);
    resolveRuntimeConfig(this.globalConfig);

    this.defaultPermissionChange = options.onPermissionChange;
    this.defaultAllowDowngrade = options.allowDowngrade ?? false;
    this.defaultAllowPermissionEscalation = options.allowPermissionEscalation ?? false;

    if (options.onPermissionCheck) {
      this.adapter.setPermissionChecker(options.onPermissionCheck);
    }
  }

  setExtensionOverride(extensionId: string, override: ExtensionConfigOverride | null): void {
    if (override === null) {
      this.extensionOverrides.delete(extensionId);
      return;
    }
    resolveValidationConfig(this.globalConfig, override);
    resolveRuntimeConfig(this.globalConfig, override);
    this.extensionOverrides.set(extensionId, override);
  }

  getResolvedConfig(extensionId?: string): {
    validationLimits: ValidationLimits;
    runtimeLimits: RuntimeLimits;
    signaturePolicy: SignaturePolicy;
  } {
    const extOverride = extensionId ? this.extensionOverrides.get(extensionId) : undefined;
    const validation = resolveValidationConfig(this.globalConfig, extOverride);
    const runtimeLimits = resolveRuntimeConfig(this.globalConfig, extOverride);
    return {
      validationLimits: validation.limits,
      runtimeLimits,
      signaturePolicy: validation.signaturePolicy,
    };
  }

  registerHostFunction(name: string, options: HostFunctionRegistration): void {
    this.adapter.registerHostFunction(name, options);
  }

  setPermissionChecker(checker?: PermissionCheckFn): void {
    this.adapter.setPermissionChecker(checker);
  }

  getExtension(id: string): Promise<InstalledExtensionRecord | null> {
    return this.registry.get(id);
  }

  listExtensions(): Promise<InstalledExtensionRecord[]> {
    return this.registry.list();
  }

  enable(id: string): Promise<InstalledExtensionRecord> {
    return this.registry.enable(id);
  }

  disable(id: string): Promise<InstalledExtensionRecord> {
    return this.registry.disable(id);
  }

  async uninstall(id: string): Promise<void> {
    this.adapter.storage.revokeExtensionAssetUris(id);
    await this.registry.uninstall(id);
  }

  getAssetUri(id: string, path: string, verifyOnLoad?: VerifyOnLoad): Promise<string> {
    return this.adapter.storage.getAssetUri(id, path, verifyOnLoad);
  }

  readAssetBytes(id: string, path: string, verifyOnLoad?: VerifyOnLoad): Promise<Uint8Array> {
    return this.adapter.storage.readAssetBytes(id, path, verifyOnLoad);
  }

  revokeAssetUri(uri: string): void {
    this.adapter.storage.revokeAssetUri(uri);
  }

  async installFromBytes(
    zipBytes: Uint8Array,
    options: InstallOptions = {},
  ): Promise<InstalledExtensionRecord> {
    if (!this.adapter.stageFromBytes) {
      throw RnxError.create(
        "CONFIG_INVALID",
        1601,
        "config",
        `Adapter '${this.adapter.platform}' does not support installFromBytes`,
        { field: "adapter.stageFromBytes", reason: "unsupported on this adapter" },
      );
    }
    const stage = this.adapter.stageFromBytes.bind(this.adapter);
    return this.runStagedInstall((stageOpts) => stage(zipBytes, stageOpts), options);
  }

  async upgradeFromBytes(
    zipBytes: Uint8Array,
    options: InstallOptions = {},
  ): Promise<InstalledExtensionRecord> {
    return this.installFromBytes(zipBytes, { ...options, allowUpgrade: true });
  }

  async installFromFile(
    zipPath: string,
    options: InstallOptions = {},
  ): Promise<InstalledExtensionRecord> {
    if (!this.adapter.stageFromFile) {
      throw RnxError.create(
        "CONFIG_INVALID",
        1601,
        "config",
        `Adapter '${this.adapter.platform}' does not support installFromFile`,
        { field: "adapter.stageFromFile", reason: "unsupported on this adapter" },
      );
    }
    const stage = this.adapter.stageFromFile.bind(this.adapter);
    return this.runStagedInstall((stageOpts) => stage(zipPath, stageOpts), options);
  }

  async upgradeFromFile(
    zipPath: string,
    options: InstallOptions = {},
  ): Promise<InstalledExtensionRecord> {
    return this.installFromFile(zipPath, { ...options, allowUpgrade: true });
  }

  async call<TInput = unknown, TOutput = unknown>(
    extensionId: string,
    functionName: string,
    input: TInput,
    options: ManagerCallOptions = {},
  ): Promise<ManagerCallResult<TOutput>> {
    const record = await this.registry.get(extensionId);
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
    const baseLimits = resolveRuntimeConfig(
      this.globalConfig,
      this.extensionOverrides.get(extensionId),
      {
        maxPayloadBytes: options.maxPayloadBytes,
        fuelLimit: options.fuelLimit,
        timeoutMs: options.timeoutMs,
        verifyOnLoad: options.verifyOnLoad,
      },
    );
    const mergedLimits: RuntimeLimits = {
      ...baseLimits,
      ...options.limits,
    };
    validateRuntimeLimits(mergedLimits);
    return this.adapter.call<TInput, TOutput>(extensionId, functionName, input, {
      ...options,
      limits: mergedLimits,
    });
  }

  dispose(): void {
    this.adapter.dispose();
  }

  addRepository(config: RepositoryConfig): void {
    this.repositories.addRepository(config);
  }

  removeRepository(id: string): boolean {
    return this.repositories.removeRepository(id);
  }

  getRepositories(): RepositoryConfig[] {
    return this.repositories.getRepositories();
  }

  list(options?: {
    repositoryId?: string;
    compatibleOnly?: boolean;
    signal?: AbortSignal;
  }): Promise<CatalogExtensionItem[]> {
    return this.repositories.list(options);
  }

  search(
    query: string,
    options?: {
      repositoryId?: string;
      compatibleOnly?: boolean;
      limit?: number;
      signal?: AbortSignal;
    },
  ): Promise<CatalogExtensionItem[]> {
    return this.repositories.search(query, options);
  }

  async checkUpdates(options?: {
    repositoryId?: string;
    signal?: AbortSignal;
  }): Promise<AvailableUpdate[]> {
    const installed = await this.listExtensions();
    return this.repositories.checkUpdates(installed, options);
  }

  async installFromUrl(
    url: string,
    options: InstallFromUrlOptions = {},
  ): Promise<InstalledExtensionRecord> {
    if (this.adapter.downloadToTempFile && this.adapter.stageFromFile && !this.hasCustomFetchImpl) {
      const downloaded = await this.adapter.downloadToTempFile(url, {
        maxBytes: options.maxZipSize ?? options.limits?.maxZipSize,
        timeoutMs: options.timeoutMs,
        headers: options.headers,
        signal: options.signal,
        onDownloadProgress: options.onDownloadProgress
          ? (progress) => options.onDownloadProgress?.(progress)
          : undefined,
      });
      try {
        return await this.installFromFile(downloaded.path, {
          ...options,
          source: options.source ?? url,
        });
      } finally {
        await this.adapter.removeTempFile?.(downloaded.path);
      }
    }

    const controller = new AbortController();
    const onExternalAbort = () => controller.abort();
    if (options.signal) {
      options.signal.addEventListener("abort", onExternalAbort, { once: true });
    }
    try {
      const res = await globalThis.fetch(url, {
        method: "GET",
        headers: options.headers,
        signal: controller.signal,
      });
      if (!res.ok) {
        throw RnxError.create(
          "REPO_NETWORK_ERROR",
          1503,
          "repository",
          `HTTP ${res.status} fetching '${url}'`,
          { url, status: res.status },
        );
      }
      const bytes = new Uint8Array(await res.arrayBuffer());
      options.onDownloadProgress?.({
        receivedBytes: bytes.byteLength,
        totalBytes: bytes.byteLength,
      });
      return await this.installFromBytes(bytes, {
        ...options,
        source: options.source ?? url,
      });
    } finally {
      if (options.signal) {
        options.signal.removeEventListener("abort", onExternalAbort);
      }
    }
  }

  async installFromRepository(
    extensionId: string,
    options: InstallFromRepositoryOptions = {},
  ): Promise<InstalledExtensionRecord> {
    const resolved = this.getResolvedConfig(extensionId);
    const maxZipSize =
      options.maxZipSize ?? options.limits?.maxZipSize ?? resolved.validationLimits.maxZipSize;
    const existing = await this.registry.get(extensionId);

    // Prefer platform-native streaming download to disk when available (zero HTTP/TLS in Rust,
    // constant RAM usage on mobile).
    if (this.adapter.downloadToTempFile && this.adapter.stageFromFile && !this.hasCustomFetchImpl) {
      const resolvedRelease = await this.repositories.resolveExtensionRelease(extensionId, {
        repositoryId: options.repositoryId,
        version: options.version,
        signal: options.signal,
      });
      if (maxZipSize > 0 && resolvedRelease.release.size > maxZipSize) {
        throw RnxError.create(
          "REPO_DOWNLOAD_LIMIT_EXCEEDED",
          1505,
          "repository",
          `Declared release size (${resolvedRelease.release.size}) exceeds maxZipSize (${maxZipSize})`,
          {
            url: resolvedRelease.release.downloadUrl,
            limit: maxZipSize,
            actual: resolvedRelease.release.size,
          },
        );
      }
      const downloaded = await this.adapter.downloadToTempFile(
        resolvedRelease.release.downloadUrl,
        {
          maxBytes: maxZipSize,
          signal: options.signal,
          onDownloadProgress: options.onDownloadProgress
            ? (progress) => options.onDownloadProgress?.(progress)
            : undefined,
        },
      );
      try {
        return await this.installFromFile(downloaded.path, {
          ...options,
          allowUpgrade: options.allowUpgrade ?? existing !== null,
          source: options.source ?? `repo:${resolvedRelease.repositoryId}`,
        });
      } finally {
        await this.adapter.removeTempFile?.(downloaded.path);
      }
    }

    const downloaded = await this.repositories.downloadExtension(extensionId, {
      repositoryId: options.repositoryId,
      version: options.version,
      maxZipSize,
      signal: options.signal,
      onDownloadProgress: options.onDownloadProgress,
    });
    return this.installFromBytes(downloaded.zipBytes, {
      ...options,
      allowUpgrade: options.allowUpgrade ?? existing !== null,
      source: options.source ?? `repo:${downloaded.repositoryId}`,
    });
  }

  private async runStagedInstall(
    stageFn: (options: StageOptions) => Promise<StagedInstallation>,
    options: InstallOptions,
  ): Promise<InstalledExtensionRecord> {
    const callbacks: ValidationCallbacks | undefined =
      options.onManifest || options.onEntry || options.onProgress || options.onSuspicious
        ? {
            onManifest: options.onManifest,
            onEntry: options.onEntry,
            onProgress: options.onProgress,
            onSuspicious: options.onSuspicious,
          }
        : undefined;

    const resolvedGlobal = resolveValidationConfig(this.globalConfig);
    const mergedLimits: ValidationLimits = {
      ...resolvedGlobal.limits,
      ...options.limits,
    };
    validateValidationLimits(mergedLimits);
    const requestedPolicy = options.signaturePolicy
      ? normalizeSignaturePolicy(
          options.signaturePolicy,
          options.preset ?? this.globalConfig.preset ?? "balanced",
          this.globalConfig.trustedPublicKeys,
        )
      : resolvedGlobal.signaturePolicy;
    validateSignaturePolicy(requestedPolicy);
    const stageOptions: StageOptions = {
      preset: options.preset ?? this.globalConfig.preset,
      limits: mergedLimits,
      signaturePolicy: requestedPolicy.policy === "tofu" ? { policy: "optional" } : requestedPolicy,
      source: options.source,
      callbacks,
    };

    const staged = await stageFn(stageOptions);
    try {
      const check = await this.registry.assertInstallAllowed(staged.manifest, {
        allowUpgrade: options.allowUpgrade,
        allowDowngrade: options.allowDowngrade ?? this.defaultAllowDowngrade,
        allowPermissionEscalation:
          options.allowPermissionEscalation ?? this.defaultAllowPermissionEscalation,
        onPermissionChange: options.onPermissionChange ?? this.defaultPermissionChange,
      });

      const effectivePolicy = resolveTofuPolicy(requestedPolicy, check.existing);
      if (effectivePolicy.policy === "tofu" && effectivePolicy.pinnedFingerprint) {
        if (staged.signature.status !== "verified") {
          throw RnxError.create(
            "SIGNATURE_MISSING",
            1201,
            "signature",
            `TOFU upgrade for '${staged.manifest.id}' requires a valid signature matching the pinned key`,
            { policy: "tofu", extensionId: staged.manifest.id },
          );
        }
        if (staged.signature.fingerprint !== effectivePolicy.pinnedFingerprint) {
          throw RnxError.create(
            "SIGNATURE_KEY_MISMATCH",
            1205,
            "signature",
            `TOFU key mismatch for '${staged.manifest.id}': expected ${effectivePolicy.pinnedFingerprint}, got ${staged.signature.fingerprint}`,
            {
              extensionId: staged.manifest.id,
              expectedFingerprint: effectivePolicy.pinnedFingerprint,
              actualFingerprint: staged.signature.fingerprint,
            },
          );
        }
      }

      if (options.onBeforeCommit) {
        let proceed = false;
        try {
          proceed = await options.onBeforeCommit(staged.manifest, staged.signature);
        } catch (err) {
          throw RnxError.create(
            "OPERATION_ABORTED",
            1401,
            "lifecycle",
            err instanceof Error && err.message
              ? `Install aborted in onBeforeCommit: ${err.message}`
              : `Install aborted in onBeforeCommit for '${staged.manifest.id}'`,
            { stage: "before-commit", extensionId: staged.manifest.id },
          );
        }
        if (!proceed) {
          throw RnxError.create(
            "OPERATION_ABORTED",
            1401,
            "lifecycle",
            `Install aborted in onBeforeCommit for '${staged.manifest.id}'`,
            { stage: "before-commit", extensionId: staged.manifest.id },
          );
        }
      }

      return await staged.commit();
    } catch (err) {
      await staged.rollback();
      throw err;
    }
  }
}
