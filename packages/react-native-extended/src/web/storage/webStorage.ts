import {
  type InstalledExtensionRecord,
  RnxError,
  type StagedFile,
  type StorageBackend,
} from "../../types.js";
import { RnxIndexedDbRegistry } from "./idb.js";
import { BlobUrlRegistry, OpfsFileStore } from "./opfs.js";

let slotSeq = 0;

function nextSlotId(): string {
  slotSeq += 1;
  return `slot-${Date.now()}-${slotSeq}`;
}

export interface WebStorageBackendOptions {
  dbName?: string;
  opfsRoot?: FileSystemDirectoryHandle;
}

/**
 * Web `StorageBackend` combining OPFS (immutable slot-based file storage) with ACID IndexedDB
 * (atomic active-slot commit, permissions, and TOFU keys) and managed Blob URL cleanup (`ADR-007`).
 */
export class WebStorageBackend implements StorageBackend {
  readonly registry: RnxIndexedDbRegistry;
  readonly files: OpfsFileStore;
  readonly blobUrls: BlobUrlRegistry;

  constructor(options: WebStorageBackendOptions = {}) {
    this.registry = new RnxIndexedDbRegistry(options.dbName);
    this.files = new OpfsFileStore(options.opfsRoot);
    this.blobUrls = new BlobUrlRegistry();
  }

  async installOrUpgrade(
    record: Omit<InstalledExtensionRecord, "activeSlot">,
    files: StagedFile[],
  ): Promise<InstalledExtensionRecord> {
    const previous = await this.registry.get(record.id);
    const newSlot = nextSlotId();

    await this.files.writeSlotFiles(record.id, newSlot, files);

    const committed: InstalledExtensionRecord = {
      ...record,
      activeSlot: newSlot,
    };

    try {
      await this.registry.put(committed);
    } catch (err) {
      await this.files.deleteSlot(record.id, newSlot);
      throw err;
    }

    if (previous && previous.activeSlot !== newSlot) {
      this.blobUrls.revokeExtension(record.id);
      try {
        await this.files.deleteSlot(record.id, previous.activeSlot);
      } catch {
        // Best-effort cleanup of superseded slot after ACID commit.
      }
    }

    return committed;
  }

  async get(id: string): Promise<InstalledExtensionRecord | null> {
    return this.registry.get(id);
  }

  async list(): Promise<InstalledExtensionRecord[]> {
    return this.registry.list();
  }

  async setEnabled(id: string, enabled: boolean): Promise<InstalledExtensionRecord> {
    return this.registry.update(id, (current) => ({
      ...current,
      enabled,
      updatedAt: new Date().toISOString(),
    }));
  }

  private async requireRecord(id: string): Promise<InstalledExtensionRecord> {
    const record = await this.registry.get(id);
    if (!record) {
      throw RnxError.create(
        "EXTENSION_NOT_FOUND",
        1403,
        "lifecycle",
        `Extension '${id}' is not installed`,
        { extensionId: id },
      );
    }
    return record;
  }

  async readAssetBytes(id: string, path: string): Promise<Uint8Array> {
    const record = await this.requireRecord(id);
    const asset = record.manifest.assets.find((entry) => entry.path === path);
    if (!asset) {
      throw RnxError.create(
        "ASSET_NOT_FOUND",
        1408,
        "lifecycle",
        `Asset '${path}' is not declared in extension '${id}'`,
        { extensionId: id, path },
      );
    }
    return this.files.readFileBytes(id, record.activeSlot, path);
  }

  async readWasmBytes(id: string, path: string): Promise<Uint8Array> {
    const record = await this.requireRecord(id);
    const fn = record.manifest.functions.find((entry) => entry.path === path);
    if (!fn) {
      throw RnxError.create(
        "FUNCTION_NOT_FOUND",
        1407,
        "lifecycle",
        `WASM module '${path}' is not declared in extension '${id}'`,
        { extensionId: id, path },
      );
    }
    return this.files.readFileBytes(id, record.activeSlot, path);
  }

  async getAssetUri(id: string, path: string): Promise<string> {
    const record = await this.requireRecord(id);
    const asset = record.manifest.assets.find((entry) => entry.path === path);
    if (!asset) {
      throw RnxError.create(
        "ASSET_NOT_FOUND",
        1408,
        "lifecycle",
        `Asset '${path}' is not declared in extension '${id}'`,
        { extensionId: id, path },
      );
    }
    const blob = await this.files.readFileBlob(id, record.activeSlot, path, asset.mimeType);
    return this.blobUrls.create(id, blob);
  }

  revokeAssetUri(uri: string): void {
    this.blobUrls.revoke(uri);
  }

  revokeExtensionAssetUris(id: string): void {
    this.blobUrls.revokeExtension(id);
  }

  async uninstall(id: string): Promise<void> {
    this.blobUrls.revokeExtension(id);
    await this.registry.delete(id);
    await this.files.deleteExtension(id);
  }

  dispose(): void {
    this.blobUrls.revokeAll();
    this.registry.close();
  }
}
