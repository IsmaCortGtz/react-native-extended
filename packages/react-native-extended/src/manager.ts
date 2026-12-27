import {
  type AvailableUpdate,
  type CatalogExtensionItem,
  type DownloadProgress,
  RepositoryClient,
  type RepositoryConfig,
} from "./repository.ts";
import {
  ExtensionRegistry,
  type InstallPolicyOptions,
  type PermissionChangeHandler,
  type RegistryStorage,
  resolveTofuPolicy,
} from "./registry.ts";
import {
  type Codec,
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
} from "./types.ts";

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
  handler: (payload: unknown, codec: Codec) => unknown | Promise<unknown>;
}

export interface ManagerStorage extends RegistryStorage {
  getAssetUri(id: string, path: string, verifyOnLoad?: VerifyOnLoad): Promise<string>;
  readAssetBytes(id: string, path: string, verifyOnLoad?: VerifyOnLoad): Promise<Uint8Array>;
  revokeAssetUri(uri: string): void;
  revokeExtensionAssetUris(id: string): void;
}

/** Platform runtime adapter implemented for Web and React Native New Architecture. */
export interface RuntimeAdapter {
  platform: "ios" | "android" | "web";
  storage: ManagerStorage;
  registerHostFunction(name: string, options: HostFunctionRegistration): void;
  setPermissionChecker(checker?: PermissionCheckFn): void;
  stageFromBytes?(zipBytes: Uint8Array, options: StageOptions): Promise<StagedInstallation>;
  stageFromFile?(zipPath: string, options: StageOptions): Promise<StagedInstallation>;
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
  signaturePolicy?: SignaturePolicy;
  onPermissionCheck?: PermissionCheckFn;
  onPermissionChange?: PermissionChangeHandler;
  allowDowngrade?: boolean;
  allowPermissionEscalation?: boolean;
  fetchImpl?: typeof fetch;
}

export interface InstallFromRepositoryOptions extends InstallOptions {
  repositoryId?: string;
  version?: string;
  maxZipSize?: number;
  signal?: AbortSignal;
  onDownloadProgress?: (progress: DownloadProgress) => void;
}

export interface InstallOptions extends InstallPolicyOptions, ValidationCallbacks {
  preset?: PresetName;
  limits?: ValidationLimits;
  signaturePolicy?: SignaturePolicy;
  source?: string;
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
  private readonly defaultSignaturePolicy: SignaturePolicy;
  private readonly defaultPermissionChange?: PermissionChangeHandler;
  private readonly defaultAllowDowngrade: boolean;
  private readonly defaultAllowPermissionEscalation: boolean;

  constructor(options: ExtensionManagerOptions) {
    this.appVersion = options.appVersion;
    this.libraryVersion = options.libraryVersion ?? "0.1.0";
    this.appId = options.appId ?? "app";
    this.adapter = options.adapter;
    this.registry = new ExtensionRegistry(options.adapter.storage);
    this.repositories = new RepositoryClient({
      appVersion: this.appVersion,
      libraryVersion: this.libraryVersion,
      platform: this.adapter.platform,
      appId: this.appId,
      fetchImpl: options.fetchImpl,
    });
    this.defaultSignaturePolicy = options.signaturePolicy ?? { policy: "none" };
    this.defaultPermissionChange = options.onPermissionChange;
    this.defaultAllowDowngrade = options.allowDowngrade ?? false;
    this.defaultAllowPermissionEscalation = options.allowPermissionEscalation ?? false;

    if (options.onPermissionCheck) {
      this.adapter.setPermissionChecker(options.onPermissionCheck);
    }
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
    options: ManagerCallRuntimeOptions = {},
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
    return this.adapter.call<TInput, TOutput>(extensionId, functionName, input, options);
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

  async installFromRepository(
    extensionId: string,
    options: InstallFromRepositoryOptions = {},
  ): Promise<InstalledExtensionRecord> {
    const maxZipSize = options.maxZipSize ?? options.limits?.maxZipSize ?? 50 * 1024 * 1024;
    const downloaded = await this.repositories.downloadExtension(extensionId, {
      repositoryId: options.repositoryId,
      version: options.version,
      maxZipSize,
      signal: options.signal,
      onDownloadProgress: options.onDownloadProgress,
    });
    const existing = await this.registry.get(extensionId);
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

    const requestedPolicy = options.signaturePolicy ?? this.defaultSignaturePolicy;
    const stageOptions: StageOptions = {
      preset: options.preset,
      limits: options.limits,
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

      return await staged.commit();
    } catch (err) {
      await staged.rollback();
      throw err;
    }
  }
}
