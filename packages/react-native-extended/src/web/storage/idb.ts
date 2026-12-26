import { type InstalledExtensionRecord, RnxError } from "../../types.ts";

const DEFAULT_DB_NAME = "rnx_extended_registry";
const STORE_NAME = "extensions";
const DB_VERSION = 1;

function wrapIdbError(context: string, err: unknown): RnxError {
  const reason = err instanceof Error ? err.message : String(err);
  return RnxError.create("STORAGE_IO_ERROR", 1409, "lifecycle", `${context}: ${reason}`, {
    reason,
  });
}

function awaitRequest<T>(request: IDBRequest<T>, context: string): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    request.addEventListener("success", () => resolve(request.result), { once: true });
    request.addEventListener("error", () => reject(wrapIdbError(context, request.error)), {
      once: true,
    });
  });
}

function awaitTransaction(tx: IDBTransaction, context: string): Promise<void> {
  return new Promise<void>((resolve, reject) => {
    tx.addEventListener("complete", () => resolve(), { once: true });
    tx.addEventListener("error", () => reject(wrapIdbError(context, tx.error)), { once: true });
    tx.addEventListener(
      "abort",
      () => reject(wrapIdbError(context, tx.error ?? "transaction aborted")),
      { once: true },
    );
  });
}

/**
 * ACID IndexedDB registry storing installed extension metadata, active OPFS slot pointers,
 * enabled state, permissions, and pinned TOFU key fingerprints.
 */
export class RnxIndexedDbRegistry {
  readonly dbName: string;
  private db: IDBDatabase | null = null;
  private openPromise: Promise<IDBDatabase> | null = null;

  constructor(dbName: string = DEFAULT_DB_NAME) {
    this.dbName = dbName;
  }

  private async open(): Promise<IDBDatabase> {
    if (this.db) {
      return this.db;
    }
    if (this.openPromise) {
      return this.openPromise;
    }
    this.openPromise = new Promise<IDBDatabase>((resolve, reject) => {
      if (typeof indexedDB === "undefined") {
        reject(
          RnxError.create("STORAGE_IO_ERROR", 1409, "lifecycle", "IndexedDB is unavailable", {
            reason: "indexedDB global undefined",
          }),
        );
        return;
      }
      const req = indexedDB.open(this.dbName, DB_VERSION);
      req.addEventListener(
        "upgradeneeded",
        () => {
          const db = req.result;
          if (!db.objectStoreNames.contains(STORE_NAME)) {
            db.createObjectStore(STORE_NAME, { keyPath: "id" });
          }
        },
        { once: true },
      );
      req.addEventListener(
        "success",
        () => {
          this.db = req.result;
          resolve(req.result);
        },
        { once: true },
      );
      req.addEventListener(
        "error",
        () => {
          this.openPromise = null;
          reject(wrapIdbError("Failed to open IndexedDB registry", req.error));
        },
        { once: true },
      );
    });
    return this.openPromise;
  }

  async get(id: string): Promise<InstalledExtensionRecord | null> {
    const db = await this.open();
    const tx = db.transaction(STORE_NAME, "readonly");
    const store = tx.objectStore(STORE_NAME);
    const result = await awaitRequest(
      store.get(id) as IDBRequest<InstalledExtensionRecord | undefined>,
      `Failed reading extension '${id}'`,
    );
    await awaitTransaction(tx, "Registry read transaction failed");
    return result ?? null;
  }

  async list(): Promise<InstalledExtensionRecord[]> {
    const db = await this.open();
    const tx = db.transaction(STORE_NAME, "readonly");
    const store = tx.objectStore(STORE_NAME);
    const result = await awaitRequest(
      store.getAll() as IDBRequest<InstalledExtensionRecord[]>,
      "Failed listing installed extensions",
    );
    await awaitTransaction(tx, "Registry list transaction failed");
    return result;
  }

  async put(record: InstalledExtensionRecord): Promise<void> {
    const db = await this.open();
    const tx = db.transaction(STORE_NAME, "readwrite");
    const store = tx.objectStore(STORE_NAME);
    await awaitRequest(store.put(record), `Failed committing extension '${record.id}'`);
    await awaitTransaction(tx, `Registry write transaction failed for '${record.id}'`);
  }

  async update(
    id: string,
    mutator: (current: InstalledExtensionRecord) => InstalledExtensionRecord,
  ): Promise<InstalledExtensionRecord> {
    const db = await this.open();
    const tx = db.transaction(STORE_NAME, "readwrite");
    const store = tx.objectStore(STORE_NAME);
    const current = await awaitRequest(
      store.get(id) as IDBRequest<InstalledExtensionRecord | undefined>,
      `Failed reading extension '${id}' for update`,
    );
    if (!current) {
      tx.abort();
      throw RnxError.create(
        "EXTENSION_NOT_FOUND",
        1403,
        "lifecycle",
        `Extension '${id}' is not installed`,
        { extensionId: id },
      );
    }
    const next = mutator(current);
    await awaitRequest(store.put(next), `Failed updating extension '${id}'`);
    await awaitTransaction(tx, `Registry update transaction failed for '${id}'`);
    return next;
  }

  async delete(id: string): Promise<void> {
    const db = await this.open();
    const tx = db.transaction(STORE_NAME, "readwrite");
    const store = tx.objectStore(STORE_NAME);
    await awaitRequest(store.delete(id), `Failed deleting extension '${id}'`);
    await awaitTransaction(tx, `Registry delete transaction failed for '${id}'`);
  }

  close(): void {
    if (this.db) {
      this.db.close();
      this.db = null;
      this.openPromise = null;
    }
  }

  static deleteDatabase(dbName: string = DEFAULT_DB_NAME): Promise<void> {
    return new Promise<void>((resolve, reject) => {
      const req = indexedDB.deleteDatabase(dbName);
      req.addEventListener("success", () => resolve(), { once: true });
      req.addEventListener(
        "error",
        () => reject(wrapIdbError("Failed deleting IndexedDB registry", req.error)),
        { once: true },
      );
      req.addEventListener("blocked", () => resolve(), { once: true });
    });
  }
}
