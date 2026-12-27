import { type InstalledExtensionRecord, RnxError, type VerifyOnLoad } from "../types.js";
import { getNativeRnxModule, type RnxNativeModuleSpec } from "./NativeRnxExtended.js";

export interface NativeStorageBackendOptions {
  sandboxRoot?: string;
  nativeModule?: RnxNativeModuleSpec;
  defaultVerifyOnLoad?: VerifyOnLoad;
}

/**
 * Native OS private sandbox storage backend backed by `rnx-ffi` (`<sandboxRoot>/extensions`,
 * `<sandboxRoot>/staging`, and atomic `<sandboxRoot>/registry.json`).
 */
export class NativeStorageBackend {
  readonly sandboxRoot: string;
  readonly nativeModule: RnxNativeModuleSpec;
  private readonly defaultVerifyOnLoad: VerifyOnLoad;

  constructor(options: NativeStorageBackendOptions = {}) {
    this.nativeModule = options.nativeModule ?? getNativeRnxModule();
    this.sandboxRoot = options.sandboxRoot ?? this.nativeModule.getDefaultSandboxRoot();
    this.defaultVerifyOnLoad = options.defaultVerifyOnLoad ?? "wasm-only";
    if (!this.sandboxRoot) {
      throw RnxError.create(
        "CONFIG_INVALID",
        1601,
        "config",
        "Native sandbox root is empty; provide sandboxRoot or initialize the native platform module.",
        { field: "sandboxRoot", reason: "empty sandbox path" },
      );
    }
  }

  async installFromFile(
    operationId: string,
    zipPath: string,
    optionsJson: string,
    source = "",
  ): Promise<InstalledExtensionRecord> {
    try {
      const json = await this.nativeModule.storageInstallFromFile(
        operationId,
        this.sandboxRoot,
        zipPath,
        optionsJson,
        source,
      );
      return JSON.parse(json) as InstalledExtensionRecord;
    } catch (err) {
      throw RnxError.fromUnknown(err, "Failed to install extension from file");
    }
  }

  async get(id: string): Promise<InstalledExtensionRecord | null> {
    try {
      const json = this.nativeModule.storageGet(this.sandboxRoot, id);
      return JSON.parse(json) as InstalledExtensionRecord | null;
    } catch (err) {
      throw RnxError.fromUnknown(err, `Failed to read extension record '${id}'`);
    }
  }

  async list(): Promise<InstalledExtensionRecord[]> {
    try {
      const json = this.nativeModule.storageList(this.sandboxRoot);
      return JSON.parse(json) as InstalledExtensionRecord[];
    } catch (err) {
      throw RnxError.fromUnknown(err, "Failed to list installed extensions");
    }
  }

  async setEnabled(id: string, enabled: boolean): Promise<InstalledExtensionRecord> {
    try {
      const json = this.nativeModule.storageSetEnabled(this.sandboxRoot, id, enabled);
      return JSON.parse(json) as InstalledExtensionRecord;
    } catch (err) {
      throw RnxError.fromUnknown(err, `Failed to update enabled state for '${id}'`);
    }
  }

  async verifyExtension(id: string, verifyOnLoad?: VerifyOnLoad): Promise<void> {
    try {
      this.nativeModule.storageVerifyExtension(
        this.sandboxRoot,
        id,
        verifyOnLoad ?? this.defaultVerifyOnLoad,
      );
    } catch (err) {
      throw RnxError.fromUnknown(err, `Integrity verification failed for '${id}'`);
    }
  }

  async getAssetUri(id: string, path: string, verifyOnLoad?: VerifyOnLoad): Promise<string> {
    try {
      const json = this.nativeModule.storageGetAssetUri(
        this.sandboxRoot,
        id,
        path,
        verifyOnLoad ?? this.defaultVerifyOnLoad,
      );
      const parsed = JSON.parse(json) as { uri: string };
      return parsed.uri;
    } catch (err) {
      throw RnxError.fromUnknown(err, `Failed to resolve asset URI '${path}' for '${id}'`);
    }
  }

  async readAssetBytes(id: string, path: string, verifyOnLoad?: VerifyOnLoad): Promise<Uint8Array> {
    try {
      const buffer = this.nativeModule.storageReadFile(
        this.sandboxRoot,
        id,
        path,
        "asset",
        verifyOnLoad ?? this.defaultVerifyOnLoad,
      );
      return new Uint8Array(buffer);
    } catch (err) {
      throw RnxError.fromUnknown(err, `Failed to read asset '${path}' for '${id}'`);
    }
  }

  async readWasmBytes(id: string, path: string, verifyOnLoad?: VerifyOnLoad): Promise<Uint8Array> {
    try {
      const buffer = this.nativeModule.storageReadFile(
        this.sandboxRoot,
        id,
        path,
        "wasm",
        verifyOnLoad ?? this.defaultVerifyOnLoad,
      );
      return new Uint8Array(buffer);
    } catch (err) {
      throw RnxError.fromUnknown(err, `Failed to read WASM module '${path}' for '${id}'`);
    }
  }

  revokeAssetUri(_uri: string): void {
    // Native file:// URIs do not allocate browser Blob URLs.
  }

  revokeExtensionAssetUris(_id: string): void {
    // Native file:// URIs do not allocate browser Blob URLs.
  }

  async uninstall(id: string): Promise<void> {
    try {
      this.nativeModule.storageUninstall(this.sandboxRoot, id);
    } catch (err) {
      throw RnxError.fromUnknown(err, `Failed to uninstall extension '${id}'`);
    }
  }

  dispose(): void {
    // No persistent browser handles to release.
  }
}
