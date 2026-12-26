import { RnxError, type StagedFile } from "../../types.ts";

const ROOT_DIR_NAME = "rnx-extensions";

function isNotFoundError(err: unknown): boolean {
  return err instanceof DOMException && err.name === "NotFoundError";
}

function wrapOpfsError(context: string, err: unknown): RnxError {
  if (err instanceof RnxError) {
    return err;
  }
  const reason = err instanceof Error ? err.message : String(err);
  return RnxError.create("STORAGE_IO_ERROR", 1409, "lifecycle", `${context}: ${reason}`, {
    reason,
  });
}

function assertSafeSegments(path: string): string[] {
  if (path.length === 0 || path.startsWith("/") || path.endsWith("/") || path.includes("\\")) {
    throw RnxError.create(
      "ZIP_SLIP_PATH_REJECTED",
      1004,
      "zip",
      `Rejected unsafe storage path '${path}'`,
      { path },
    );
  }
  const segments = path.split("/");
  for (const segment of segments) {
    if (segment.length === 0 || segment === "." || segment === ".." || segment.includes("\0")) {
      throw RnxError.create(
        "ZIP_SLIP_PATH_REJECTED",
        1004,
        "zip",
        `Rejected unsafe storage path '${path}'`,
        { path },
      );
    }
  }
  return segments;
}

/**
 * Tracks active `URL.createObjectURL` handles per extension so upgrades and uninstalls never leak
 * browser blob memory (`ADR-007`).
 */
export class BlobUrlRegistry {
  private readonly byExtension = new Map<string, Set<string>>();
  private readonly urlOwner = new Map<string, string>();

  create(extensionId: string, blob: Blob): string {
    const uri = URL.createObjectURL(blob);
    let set = this.byExtension.get(extensionId);
    if (!set) {
      set = new Set<string>();
      this.byExtension.set(extensionId, set);
    }
    set.add(uri);
    this.urlOwner.set(uri, extensionId);
    return uri;
  }

  revoke(uri: string): void {
    const owner = this.urlOwner.get(uri);
    if (!owner) {
      return;
    }
    this.urlOwner.delete(uri);
    const set = this.byExtension.get(owner);
    if (set) {
      set.delete(uri);
      if (set.size === 0) {
        this.byExtension.delete(owner);
      }
    }
    URL.revokeObjectURL(uri);
  }

  revokeExtension(extensionId: string): void {
    const set = this.byExtension.get(extensionId);
    if (!set) {
      return;
    }
    for (const uri of set) {
      this.urlOwner.delete(uri);
      URL.revokeObjectURL(uri);
    }
    this.byExtension.delete(extensionId);
  }

  revokeAll(): void {
    for (const uri of this.urlOwner.keys()) {
      URL.revokeObjectURL(uri);
    }
    this.urlOwner.clear();
    this.byExtension.clear();
  }

  activeCount(extensionId?: string): number {
    if (extensionId !== undefined) {
      return this.byExtension.get(extensionId)?.size ?? 0;
    }
    return this.urlOwner.size;
  }
}

/**
 * Origin Private File System (OPFS) file store organized by immutable extension slots:
 * `rnx-extensions/<extensionId>/<slot>/<relative/posix/path>`.
 */
export class OpfsFileStore {
  private rootHandlePromise: Promise<FileSystemDirectoryHandle> | null = null;
  private readonly customRoot?: FileSystemDirectoryHandle;

  constructor(rootHandle?: FileSystemDirectoryHandle) {
    this.customRoot = rootHandle;
  }

  private async getRoot(): Promise<FileSystemDirectoryHandle> {
    if (this.customRoot) {
      return this.customRoot;
    }
    if (!this.rootHandlePromise) {
      if (
        typeof navigator === "undefined" ||
        typeof navigator.storage?.getDirectory !== "function"
      ) {
        throw RnxError.create("STORAGE_IO_ERROR", 1409, "lifecycle", "OPFS is unavailable", {
          reason: "navigator.storage.getDirectory unavailable",
        });
      }
      this.rootHandlePromise = navigator.storage.getDirectory();
    }
    return this.rootHandlePromise;
  }

  private async getExtensionsRoot(create: boolean): Promise<FileSystemDirectoryHandle | null> {
    const root = await this.getRoot();
    try {
      return await root.getDirectoryHandle(ROOT_DIR_NAME, { create });
    } catch (err) {
      if (!create && isNotFoundError(err)) {
        return null;
      }
      throw wrapOpfsError("Failed accessing OPFS root directory", err);
    }
  }

  private async getSlotDir(
    extensionId: string,
    slot: string,
    create: boolean,
  ): Promise<FileSystemDirectoryHandle | null> {
    assertSafeSegments(extensionId);
    assertSafeSegments(slot);
    const extRoot = await this.getExtensionsRoot(create);
    if (!extRoot) {
      return null;
    }
    try {
      const extDir = await extRoot.getDirectoryHandle(extensionId, { create });
      return await extDir.getDirectoryHandle(slot, { create });
    } catch (err) {
      if (!create && isNotFoundError(err)) {
        return null;
      }
      throw wrapOpfsError(`Failed accessing OPFS slot '${extensionId}/${slot}'`, err);
    }
  }

  private async getFileHandle(
    slotDir: FileSystemDirectoryHandle,
    relativePath: string,
    create: boolean,
  ): Promise<FileSystemFileHandle> {
    const segments = assertSafeSegments(relativePath);
    let dir = slotDir;
    for (let i = 0; i < segments.length - 1; i += 1) {
      const segment = segments[i]!;
      dir = await dir.getDirectoryHandle(segment, { create });
    }
    const fileName = segments[segments.length - 1]!;
    return dir.getFileHandle(fileName, { create });
  }

  async writeSlotFiles(extensionId: string, slot: string, files: StagedFile[]): Promise<void> {
    const slotDir = await this.getSlotDir(extensionId, slot, true);
    if (!slotDir) {
      throw RnxError.create("STORAGE_IO_ERROR", 1409, "lifecycle", "Failed to create OPFS slot");
    }
    try {
      for (const file of files) {
        const handle = await this.getFileHandle(slotDir, file.path, true);
        const writable = await handle.createWritable();
        try {
          const copy = new Uint8Array(file.bytes.byteLength);
          copy.set(file.bytes);
          await writable.write(copy);
        } finally {
          await writable.close();
        }
      }
    } catch (err) {
      await this.deleteSlot(extensionId, slot);
      throw wrapOpfsError(`Failed writing files to OPFS slot '${extensionId}/${slot}'`, err);
    }
  }

  async readFileBlob(
    extensionId: string,
    slot: string,
    relativePath: string,
    mimeType?: string,
  ): Promise<Blob> {
    const slotDir = await this.getSlotDir(extensionId, slot, false);
    if (!slotDir) {
      throw RnxError.create(
        "ASSET_NOT_FOUND",
        1408,
        "lifecycle",
        `Slot '${slot}' missing for extension '${extensionId}'`,
        { extensionId, path: relativePath },
      );
    }
    try {
      const handle = await this.getFileHandle(slotDir, relativePath, false);
      const file = await handle.getFile();
      if (mimeType && file.type !== mimeType) {
        return new Blob([file], { type: mimeType });
      }
      return file;
    } catch (err) {
      if (isNotFoundError(err)) {
        throw RnxError.create(
          "ASSET_NOT_FOUND",
          1408,
          "lifecycle",
          `File '${relativePath}' not found in extension '${extensionId}'`,
          { extensionId, path: relativePath },
        );
      }
      throw wrapOpfsError(`Failed reading '${relativePath}' from OPFS`, err);
    }
  }

  async readFileBytes(
    extensionId: string,
    slot: string,
    relativePath: string,
  ): Promise<Uint8Array> {
    const blob = await this.readFileBlob(extensionId, slot, relativePath);
    return new Uint8Array(await blob.arrayBuffer());
  }

  async deleteSlot(extensionId: string, slot: string): Promise<void> {
    try {
      const extRoot = await this.getExtensionsRoot(false);
      if (!extRoot) {
        return;
      }
      const extDir = await extRoot.getDirectoryHandle(extensionId, { create: false });
      await extDir.removeEntry(slot, { recursive: true });
    } catch (err) {
      if (!isNotFoundError(err)) {
        throw wrapOpfsError(`Failed deleting OPFS slot '${extensionId}/${slot}'`, err);
      }
    }
  }

  async deleteExtension(extensionId: string): Promise<void> {
    assertSafeSegments(extensionId);
    try {
      const extRoot = await this.getExtensionsRoot(false);
      if (!extRoot) {
        return;
      }
      await extRoot.removeEntry(extensionId, { recursive: true });
    } catch (err) {
      if (!isNotFoundError(err)) {
        throw wrapOpfsError(`Failed deleting OPFS extension '${extensionId}'`, err);
      }
    }
  }
}
