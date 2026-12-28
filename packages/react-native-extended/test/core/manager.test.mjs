import assert from "node:assert/strict";
import test from "node:test";

import { ExtensionManager } from "../../dist/esm/manager.js";
import { resolveTofuPolicy } from "../../dist/esm/registry.js";
import { compareSemver, parseSemver, satisfiesSemverRange } from "../../dist/esm/semver.js";
import { RnxError } from "../../dist/esm/types.js";

function makeManifest(id, version, permissions = [], functions = []) {
  return {
    manifestVersion: 1,
    id,
    name: `Ext ${id}`,
    version,
    author: "Tester",
    requiredLibraryVersion: ">=0.1.0",
    requiredAppVersion: ">=1.0.0",
    permissions,
    assets: [],
    functions,
  };
}

function createMemoryAdapter(options = {}) {
  const records = new Map();
  let rollbackCount = 0;
  let failCommit = false;
  let nextStage = null;

  return {
    get rollbackCount() {
      return rollbackCount;
    },
    setNextStage(pkg) {
      nextStage = pkg;
    },
    setFailCommit(value) {
      failCommit = value;
    },
    adapter: {
      platform: "web",
      storage: {
        get: async (id) => records.get(id) ?? null,
        list: async () => Array.from(records.values()),
        setEnabled: async (id, enabled) => {
          const existing = records.get(id);
          if (!existing) {
            throw RnxError.create("EXTENSION_NOT_FOUND", 1403, "lifecycle", `Missing ${id}`, {
              extensionId: id,
            });
          }
          const updated = { ...existing, enabled };
          records.set(id, updated);
          return updated;
        },
        uninstall: async (id) => {
          if (!records.delete(id)) {
            throw RnxError.create("EXTENSION_NOT_FOUND", 1403, "lifecycle", `Missing ${id}`, {
              extensionId: id,
            });
          }
        },
        getAssetUri: async (id, path) => `blob://mock/${id}/${path}`,
        readAssetBytes: async () => new Uint8Array([1, 2, 3]),
        revokeAssetUri: () => {},
        revokeExtensionAssetUris: () => {},
      },
      registerHostFunction: () => {},
      setPermissionChecker: () => {},
      async stageFromBytes(_bytes, stageOpts) {
        if (!nextStage) {
          throw new Error("No staged package configured");
        }
        const pkg = nextStage;
        nextStage = null;
        stageOpts.callbacks?.onManifest?.(pkg.manifest, pkg.signature, () => {});
        return {
          manifest: pkg.manifest,
          signature: pkg.signature,
          async commit() {
            if (failCommit) {
              throw RnxError.create("STORAGE_IO_ERROR", 1409, "lifecycle", "disk full");
            }
            const existing = records.get(pkg.manifest.id);
            const now = new Date().toISOString();
            const record = {
              id: pkg.manifest.id,
              name: pkg.manifest.name,
              version: pkg.manifest.version,
              activeSlot: `slot-${pkg.manifest.version}`,
              enabled: existing?.enabled ?? true,
              manifest: pkg.manifest,
              signature: pkg.signature,
              tofuFingerprint:
                pkg.signature.status === "verified"
                  ? pkg.signature.fingerprint
                  : (existing?.tofuFingerprint ?? null),
              installedAt: existing?.installedAt ?? now,
              updatedAt: now,
              source: stageOpts.source,
            };
            records.set(record.id, record);
            return record;
          },
          async rollback() {
            rollbackCount += 1;
          },
        };
      },
      async call(extensionId, functionName, input) {
        const rec = records.get(extensionId);
        return {
          data: { version: rec.version, fn: functionName, input },
          codec: "json",
          hostCalls: 0,
          ...options.callExtra,
        };
      },
      dispose: () => {},
    },
  };
}

test("semver parsing, precedence, and range matching", () => {
  assert.ok(parseSemver("1.2.3-alpha.1+build.9"));
  assert.equal(parseSemver("01.2.3"), null);
  assert.equal(compareSemver("1.0.0-alpha.1", "1.0.0-alpha.2"), -1);
  assert.equal(compareSemver("1.0.0-alpha.1", "1.0.0"), -1);
  assert.equal(compareSemver("1.2.0", "1.1.9"), 1);
  assert.equal(compareSemver("2.0.0+abc", "2.0.0+xyz"), 0);

  assert.equal(satisfiesSemverRange("1.4.2", "^1.2.0"), true);
  assert.equal(satisfiesSemverRange("2.0.0", "^1.2.0"), false);
  assert.equal(satisfiesSemverRange("0.2.5", "^0.2.3"), true);
  assert.equal(satisfiesSemverRange("0.3.0", "^0.2.3"), false);
  assert.equal(satisfiesSemverRange("1.2.9", "~1.2.3"), true);
  assert.equal(satisfiesSemverRange("1.3.0", "~1.2.3"), false);
  assert.equal(satisfiesSemverRange("2.1.0", ">=1.0.0 <2.0.0 || >=2.1.0"), true);
  assert.equal(satisfiesSemverRange("2.0.5", ">=1.0.0 <2.0.0 || >=2.1.0"), false);
  assert.equal(satisfiesSemverRange("3.0.0", "*"), true);
});

test("ExtensionManager enforces duplicate rejection, atomic upgrades, rollback, anti-downgrade, permission diffs, TOFU, and enable/disable/uninstall", async () => {
  const mock = createMemoryAdapter();
  const manager = new ExtensionManager({
    appVersion: "1.0.0",
    adapter: mock.adapter,
    signaturePolicy: { policy: "tofu" },
  });

  const fpA = "a".repeat(64);
  const fpB = "b".repeat(64);

  // Initial install v1.0.0 with TOFU key A.
  mock.setNextStage({
    manifest: makeManifest("com.example.demo", "1.0.0", ["storage.read"]),
    signature: { status: "verified", publicKey: "A".repeat(43) + "=", fingerprint: fpA },
  });
  const v1 = await manager.installFromBytes(new Uint8Array([1]));
  assert.equal(v1.version, "1.0.0");
  assert.equal(v1.tofuFingerprint, fpA);

  // Duplicate install without upgrade flag fails with EXTENSION_ALREADY_INSTALLED (1402).
  mock.setNextStage({
    manifest: makeManifest("com.example.demo", "1.0.0", ["storage.read"]),
    signature: { status: "verified", publicKey: "A".repeat(43) + "=", fingerprint: fpA },
  });
  await assert.rejects(
    () => manager.installFromBytes(new Uint8Array([1])),
    (err) => err instanceof RnxError && err.code === "EXTENSION_ALREADY_INSTALLED",
  );
  assert.equal(mock.rollbackCount, 1);

  // Upgrade with new permissions denied by default when onPermissionChange rejects.
  let seenAdded = [];
  mock.setNextStage({
    manifest: makeManifest("com.example.demo", "1.1.0", ["storage.read", "network.fetch"]),
    signature: { status: "verified", publicKey: "A".repeat(43) + "=", fingerprint: fpA },
  });
  await assert.rejects(
    () =>
      manager.upgradeFromBytes(new Uint8Array([2]), {
        onPermissionChange: async (added) => {
          seenAdded = added;
          return false;
        },
      }),
    (err) => err instanceof RnxError && err.code === "EXTENSION_PERMISSION_UPGRADE_REJECTED",
  );
  assert.deepEqual(seenAdded, ["network.fetch"]);
  assert.equal((await manager.getExtension("com.example.demo")).version, "1.0.0");
  assert.equal(mock.rollbackCount, 2);

  // Upgrade with changed TOFU key rejected with SIGNATURE_KEY_MISMATCH (1205).
  mock.setNextStage({
    manifest: makeManifest("com.example.demo", "1.2.0", ["storage.read"]),
    signature: { status: "verified", publicKey: "B".repeat(43) + "=", fingerprint: fpB },
  });
  await assert.rejects(
    () => manager.upgradeFromBytes(new Uint8Array([3])),
    (err) => err instanceof RnxError && err.code === "SIGNATURE_KEY_MISMATCH",
  );
  assert.equal(mock.rollbackCount, 3);

  // Simulated commit failure rolls back and preserves v1.0.0.
  mock.setFailCommit(true);
  mock.setNextStage({
    manifest: makeManifest("com.example.demo", "2.0.0", ["storage.read"]),
    signature: { status: "verified", publicKey: "A".repeat(43) + "=", fingerprint: fpA },
  });
  await assert.rejects(
    () => manager.upgradeFromBytes(new Uint8Array([4])),
    (err) => err instanceof RnxError && err.code === "STORAGE_IO_ERROR",
  );
  assert.equal((await manager.getExtension("com.example.demo")).version, "1.0.0");
  assert.equal(mock.rollbackCount, 4);
  mock.setFailCommit(false);

  // Approved upgrade to v2.0.0 preserves installedAt and updates version.
  mock.setNextStage({
    manifest: makeManifest("com.example.demo", "2.0.0", ["storage.read", "network.fetch"]),
    signature: { status: "verified", publicKey: "A".repeat(43) + "=", fingerprint: fpA },
  });
  const v2 = await manager.upgradeFromBytes(new Uint8Array([4]), {
    onPermissionChange: async (added) => added.includes("network.fetch"),
  });
  assert.equal(v2.version, "2.0.0");
  assert.equal(v2.installedAt, v1.installedAt);

  // Downgrade rejected by default, allowed with allowDowngrade: true.
  mock.setNextStage({
    manifest: makeManifest("com.example.demo", "1.5.0", ["storage.read"]),
    signature: { status: "verified", publicKey: "A".repeat(43) + "=", fingerprint: fpA },
  });
  await assert.rejects(
    () => manager.upgradeFromBytes(new Uint8Array([5])),
    (err) => err instanceof RnxError && err.code === "EXTENSION_DOWNGRADE_REJECTED",
  );
  mock.setNextStage({
    manifest: makeManifest("com.example.demo", "1.5.0", ["storage.read"]),
    signature: { status: "verified", publicKey: "A".repeat(43) + "=", fingerprint: fpA },
  });
  const downgraded = await manager.upgradeFromBytes(new Uint8Array([5]), { allowDowngrade: true });
  assert.equal(downgraded.version, "1.5.0");

  // Disable blocks call with EXTENSION_DISABLED; enable restores call.
  await manager.disable("com.example.demo");
  await assert.rejects(
    () => manager.call("com.example.demo", "echo", { ok: true }),
    (err) => err instanceof RnxError && err.code === "EXTENSION_DISABLED",
  );
  await manager.enable("com.example.demo");
  const callRes = await manager.call("com.example.demo", "echo", { ok: true });
  assert.equal(callRes.data.version, "1.5.0");

  // Uninstall removes record and subsequent call returns EXTENSION_NOT_FOUND.
  await manager.uninstall("com.example.demo");
  await assert.rejects(
    () => manager.call("com.example.demo", "echo", {}),
    (err) => err instanceof RnxError && err.code === "EXTENSION_NOT_FOUND",
  );
  manager.dispose();
});

test("ExtensionManager supports async onBeforeCommit hook with rollback on cancel or throw", async () => {
  const mock = createMemoryAdapter();
  const manager = new ExtensionManager({
    appVersion: "1.0.0",
    adapter: mock.adapter,
    signaturePolicy: { policy: "optional" },
  });

  const manifest = makeManifest("com.example.review", "1.0.0", []);
  const sig = { status: "unverified" };

  // Returning false rolls back and rejects with OPERATION_ABORTED (1401).
  mock.setNextStage({ manifest, signature: sig });
  await assert.rejects(
    () =>
      manager.installFromBytes(new Uint8Array([1]), {
        onBeforeCommit: async (m, s) => {
          assert.equal(m.id, "com.example.review");
          assert.equal(s.status, "unverified");
          return false;
        },
      }),
    (err) =>
      err instanceof RnxError && err.code === "OPERATION_ABORTED" && err.numericCode === 1401,
  );
  assert.equal(await manager.getExtension("com.example.review"), null);
  assert.equal(mock.rollbackCount, 1);

  // Throwing inside onBeforeCommit rolls back and rejects with OPERATION_ABORTED (1401).
  mock.setNextStage({ manifest, signature: sig });
  await assert.rejects(
    () =>
      manager.installFromBytes(new Uint8Array([1]), {
        onBeforeCommit: async () => {
          throw new Error("user dismissed sheet");
        },
      }),
    (err) =>
      err instanceof RnxError &&
      err.code === "OPERATION_ABORTED" &&
      err.numericCode === 1401 &&
      err.message.includes("user dismissed sheet"),
  );
  assert.equal(await manager.getExtension("com.example.review"), null);
  assert.equal(mock.rollbackCount, 2);

  // Returning Promise<true> commits normally.
  mock.setNextStage({ manifest, signature: sig });
  const installed = await manager.installFromBytes(new Uint8Array([1]), {
    onBeforeCommit: async () => true,
  });
  assert.equal(installed.id, "com.example.review");
  assert.equal(mock.rollbackCount, 2);
  manager.dispose();
});

test("resolveTofuPolicy inherits stored TOFU fingerprint when pinnedFingerprint is undefined or null", () => {
  const fpA = "a".repeat(64);
  const fpB = "b".repeat(64);
  const existing = { tofuFingerprint: fpA };

  assert.deepEqual(resolveTofuPolicy({ policy: "tofu" }, existing), {
    policy: "tofu",
    pinnedFingerprint: fpA,
  });
  assert.deepEqual(resolveTofuPolicy({ policy: "tofu", pinnedFingerprint: null }, existing), {
    policy: "tofu",
    pinnedFingerprint: fpA,
  });
  assert.deepEqual(resolveTofuPolicy({ policy: "tofu", pinnedFingerprint: fpB }, existing), {
    policy: "tofu",
    pinnedFingerprint: fpB,
  });
  assert.deepEqual(resolveTofuPolicy({ policy: "tofu", pinnedFingerprint: null }, null), {
    policy: "tofu",
    pinnedFingerprint: null,
  });
});

test("ExtensionManager preserves TOFU pinning continuity when pinnedFingerprint is explicitly null", async () => {
  const mock = createMemoryAdapter();
  const manager = new ExtensionManager({
    appVersion: "1.0.0",
    adapter: mock.adapter,
    signaturePolicy: { policy: "tofu", pinnedFingerprint: null },
  });

  const fpA = "a".repeat(64);
  const fpB = "b".repeat(64);

  // Initial install pins key A.
  mock.setNextStage({
    manifest: makeManifest("com.example.tofu", "1.0.0", []),
    signature: { status: "verified", publicKey: "A".repeat(43) + "=", fingerprint: fpA },
  });
  const v1 = await manager.installFromBytes(new Uint8Array([1]));
  assert.equal(v1.tofuFingerprint, fpA);

  // Upgrade with rotated key B fails with SIGNATURE_KEY_MISMATCH (1205) for both global and per-call null pin.
  mock.setNextStage({
    manifest: makeManifest("com.example.tofu", "1.1.0", []),
    signature: { status: "verified", publicKey: "B".repeat(43) + "=", fingerprint: fpB },
  });
  await assert.rejects(
    () => manager.upgradeFromBytes(new Uint8Array([2])),
    (err) =>
      err instanceof RnxError && err.code === "SIGNATURE_KEY_MISMATCH" && err.numericCode === 1205,
  );
  mock.setNextStage({
    manifest: makeManifest("com.example.tofu", "1.1.0", []),
    signature: { status: "verified", publicKey: "B".repeat(43) + "=", fingerprint: fpB },
  });
  await assert.rejects(
    () =>
      manager.upgradeFromBytes(new Uint8Array([2]), {
        signaturePolicy: { policy: "tofu", pinnedFingerprint: null },
      }),
    (err) =>
      err instanceof RnxError && err.code === "SIGNATURE_KEY_MISMATCH" && err.numericCode === 1205,
  );

  // Unsigned upgrade fails with SIGNATURE_MISSING (1201).
  mock.setNextStage({
    manifest: makeManifest("com.example.tofu", "1.1.0", []),
    signature: { status: "unverified" },
  });
  await assert.rejects(
    () =>
      manager.upgradeFromBytes(new Uint8Array([3]), {
        signaturePolicy: { policy: "tofu", pinnedFingerprint: null },
      }),
    (err) =>
      err instanceof RnxError && err.code === "SIGNATURE_MISSING" && err.numericCode === 1201,
  );
  assert.equal(mock.rollbackCount, 3);
  assert.equal((await manager.getExtension("com.example.tofu")).version, "1.0.0");

  // Upgrade signed with pinned key A succeeds.
  mock.setNextStage({
    manifest: makeManifest("com.example.tofu", "1.1.0", []),
    signature: { status: "verified", publicKey: "A".repeat(43) + "=", fingerprint: fpA },
  });
  const v2 = await manager.upgradeFromBytes(new Uint8Array([4]), {
    signaturePolicy: { policy: "tofu", pinnedFingerprint: null },
  });
  assert.equal(v2.version, "1.1.0");
  assert.equal(v2.tofuFingerprint, fpA);
  manager.dispose();
});
