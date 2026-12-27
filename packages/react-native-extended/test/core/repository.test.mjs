import assert from "node:assert/strict";
import http from "node:http";
import test from "node:test";

import { ExtensionManager } from "../../dist/esm/manager.js";
import {
  RepositoryClient,
  downloadReleaseArchive,
  expandUrlTemplate,
  validateRepositoryIndex,
} from "../../dist/esm/repository.js";
import { sha256HexSync } from "../../dist/esm/sha256.js";
import { RnxError } from "../../dist/esm/types.js";

function makeManifest(id, version, permissions = []) {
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
    functions: [],
  };
}

function createStubAdapter(packageByBytes) {
  const records = new Map();
  return {
    platform: "web",
    storage: {
      get: async (id) => records.get(id) ?? null,
      list: async () => Array.from(records.values()),
      setEnabled: async (id, enabled) => {
        const rec = { ...records.get(id), enabled };
        records.set(id, rec);
        return rec;
      },
      uninstall: async (id) => {
        records.delete(id);
      },
      getAssetUri: async (id, p) => `blob://stub/${id}/${p}`,
      readAssetBytes: async () => new Uint8Array(),
      revokeAssetUri: () => {},
      revokeExtensionAssetUris: () => {},
    },
    registerHostFunction: () => {},
    setPermissionChecker: () => {},
    async stageFromBytes(bytes, stageOpts) {
      const key = new TextDecoder().decode(bytes);
      const manifest = packageByBytes.get(key);
      assert.ok(manifest, `missing manifest fixture for ${key}`);
      return {
        manifest,
        signature: { status: "skipped" },
        async commit() {
          const existing = records.get(manifest.id);
          const now = new Date().toISOString();
          const rec = {
            id: manifest.id,
            name: manifest.name,
            version: manifest.version,
            activeSlot: `slot-${manifest.version}`,
            enabled: true,
            manifest,
            signature: { status: "skipped" },
            tofuFingerprint: null,
            installedAt: existing?.installedAt ?? now,
            updatedAt: now,
            source: stageOpts.source,
          };
          records.set(rec.id, rec);
          return rec;
        },
        async rollback() {},
      };
    },
    call: async () => ({ data: null, codec: "json", hostCalls: 0 }),
    dispose: () => {},
  };
}

test("expandUrlTemplate encodes variables and rejects missing/malformed placeholders", () => {
  const url = expandUrlTemplate(
    "https://example.com/ext?a={{app}}&l={{library}}&p={{platform}}&id={{appId}}&c={{channel}}",
    { app: "1.4.0", library: "0.1.0", platform: "web", appId: "com.example/app", channel: "beta" },
  );
  assert.equal(url, "https://example.com/ext?a=1.4.0&l=0.1.0&p=web&id=com.example%2Fapp&c=beta");

  assert.throws(
    () => expandUrlTemplate("https://example.com/?a={{missing}}", {}),
    (err) => err instanceof RnxError && err.code === "REPO_TEMPLATE_ERROR",
  );
  assert.throws(
    () => expandUrlTemplate("https://example.com/?a={{}}", {}),
    (err) => err instanceof RnxError && err.code === "REPO_TEMPLATE_ERROR",
  );
  assert.throws(
    () => expandUrlTemplate("ftp://example.com/?a={{x}}", { x: "1" }),
    (err) => err instanceof RnxError && err.code === "REPO_TEMPLATE_ERROR",
  );
});

test("RepositoryClient queries mock HTTP servers, enforces limits, detects tampering, and installs via ExtensionManager", async () => {
  const pkgV1 = new TextEncoder().encode("PK-DEMO-V1");
  const pkgV2 = new TextEncoder().encode("PK-DEMO-V2");
  const shaV1 = sha256HexSync(pkgV1);
  const shaV2 = sha256HexSync(pkgV2);
  const badBytes = new TextEncoder().encode("TAMPERED!!");
  const overflowBytes = new Uint8Array(64).fill(0x58);
  const seenUrls = [];

  const server = http.createServer((req, res) => {
    seenUrls.push(req.url ?? "");
    const base = `http://127.0.0.1:${server.address().port}`;
    if (req.url?.startsWith("/repo-a")) {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(
        JSON.stringify({
          schemaVersion: 1,
          repository: { id: "official", name: "Official Repo" },
          extensions: [
            {
              id: "com.example.demo",
              name: "Demo Pack",
              author: "Core",
              latestVersion: "2.0.0",
              keywords: ["audio", "demo"],
              releases: [
                {
                  version: "1.0.0",
                  downloadUrl: `${base}/dl/v1.zip`,
                  sha256: shaV1,
                  size: pkgV1.byteLength,
                  requiredLibraryVersion: ">=0.1.0",
                  requiredAppVersion: ">=1.0.0",
                  platforms: ["web", "ios"],
                  permissions: ["storage.read"],
                },
                {
                  version: "2.0.0",
                  downloadUrl: `${base}/dl/v2.zip`,
                  sha256: shaV2,
                  size: pkgV2.byteLength,
                  requiredLibraryVersion: ">=0.1.0",
                  requiredAppVersion: ">=1.0.0",
                  platforms: ["web"],
                  permissions: ["storage.read", "network.fetch"],
                },
                {
                  version: "3.0.0",
                  downloadUrl: `${base}/dl/v2.zip`,
                  sha256: shaV2,
                  size: pkgV2.byteLength,
                  requiredLibraryVersion: ">=0.1.0",
                  requiredAppVersion: ">=9.0.0",
                  platforms: ["web"],
                },
              ],
            },
            {
              id: "com.example.ios-only",
              name: "iOS Only",
              author: "Mobile",
              latestVersion: "1.0.0",
              releases: [
                {
                  version: "1.0.0",
                  downloadUrl: `${base}/dl/v1.zip`,
                  sha256: shaV1,
                  size: pkgV1.byteLength,
                  requiredLibraryVersion: ">=0.1.0",
                  requiredAppVersion: ">=1.0.0",
                  platforms: ["ios"],
                },
              ],
            },
          ],
        }),
      );
      return;
    }
    if (req.url?.startsWith("/repo-b")) {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(
        JSON.stringify({
          schemaVersion: 1,
          repository: { id: "community", name: "Community Repo" },
          extensions: [
            {
              id: "com.example.extra",
              name: "Extra Filter",
              author: "Community",
              latestVersion: "1.0.0",
              keywords: ["filter"],
              releases: [
                {
                  version: "1.0.0",
                  downloadUrl: `${base}/dl/v1.zip`,
                  sha256: shaV1,
                  size: pkgV1.byteLength,
                  requiredLibraryVersion: ">=0.1.0",
                  requiredAppVersion: ">=1.0.0",
                  deprecated: true,
                },
              ],
            },
          ],
        }),
      );
      return;
    }
    if (req.url === "/bad-index") {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify({ schemaVersion: 2 }));
      return;
    }
    if (req.url === "/error-500") {
      res.writeHead(500);
      res.end("boom");
      return;
    }
    if (req.url === "/dl/v1.zip") {
      res.writeHead(200, { "content-length": String(pkgV1.byteLength) });
      res.end(pkgV1);
      return;
    }
    if (req.url === "/dl/v2.zip") {
      res.writeHead(200, { "content-length": String(pkgV2.byteLength) });
      res.end(pkgV2);
      return;
    }
    if (req.url === "/dl/tampered.zip") {
      res.writeHead(200, { "content-length": String(badBytes.byteLength) });
      res.end(badBytes);
      return;
    }
    if (req.url === "/dl/lying-len.zip") {
      res.writeHead(200, { "content-length": "9999" });
      res.end(overflowBytes);
      return;
    }
    if (req.url === "/dl/chunk-overflow.zip") {
      res.writeHead(200);
      res.write(overflowBytes.subarray(0, 32));
      res.end(overflowBytes.subarray(32));
      return;
    }
    res.writeHead(404);
    res.end();
  });

  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const base = `http://127.0.0.1:${server.address().port}`;

  try {
    const client = new RepositoryClient({
      appVersion: "1.4.0",
      libraryVersion: "0.1.0",
      platform: "web",
      appId: "com.example.app",
    });
    client.addRepository({
      id: "official",
      urlTemplate: `${base}/repo-a?a={{app}}&l={{library}}&p={{platform}}&id={{appId}}&ch={{channel}}`,
      variables: { channel: "stable" },
    });
    client.addRepository({
      id: "community",
      urlTemplate: `${base}/repo-b`,
    });
    client.addRepository({ id: "bad", urlTemplate: `${base}/bad-index` });
    client.addRepository({ id: "down", urlTemplate: `${base}/error-500` });

    const list = await client.list({ repositoryId: "official" });
    assert.equal(list.length, 1);
    assert.equal(list[0].compatibleRelease.version, "2.0.0");
    assert.ok(
      seenUrls.some((u) => u.includes("a=1.4.0&l=0.1.0&p=web&id=com.example.app&ch=stable")),
    );

    const search = await client.search("filter", {
      repositoryId: "community",
      compatibleOnly: false,
    });
    assert.equal(search.length, 1);
    assert.equal(search[0].compatibleRelease, null);

    await assert.rejects(
      () => client.fetchIndex("missing"),
      (err) => err instanceof RnxError && err.code === "REPO_NOT_FOUND",
    );
    await assert.rejects(
      () => client.fetchIndex("bad"),
      (err) => err instanceof RnxError && err.code === "REPO_INVALID_INDEX",
    );
    await assert.rejects(
      () => client.fetchIndex("down"),
      (err) => err instanceof RnxError && err.code === "REPO_NETWORK_ERROR",
    );

    // Pre-flight size limit, lying Content-Length, chunk overflow, and SHA-256 mismatch.
    await assert.rejects(
      () =>
        downloadReleaseArchive(
          {
            version: "1.0.0",
            downloadUrl: `${base}/dl/v1.zip`,
            sha256: shaV1,
            size: 100,
            requiredLibraryVersion: ">=0.1.0",
            requiredAppVersion: ">=1.0.0",
          },
          { extensionId: "com.example.demo", maxZipSize: 50 },
        ),
      (err) => err instanceof RnxError && err.code === "REPO_DOWNLOAD_LIMIT_EXCEEDED",
    );
    await assert.rejects(
      () =>
        downloadReleaseArchive(
          {
            version: "1.0.0",
            downloadUrl: `${base}/dl/lying-len.zip`,
            sha256: shaV1,
            size: 20,
            requiredLibraryVersion: ">=0.1.0",
            requiredAppVersion: ">=1.0.0",
          },
          { extensionId: "com.example.demo", maxZipSize: 100 },
        ),
      (err) => err instanceof RnxError && err.code === "REPO_DOWNLOAD_LIMIT_EXCEEDED",
    );
    await assert.rejects(
      () =>
        downloadReleaseArchive(
          {
            version: "1.0.0",
            downloadUrl: `${base}/dl/chunk-overflow.zip`,
            sha256: shaV1,
            size: 40,
            requiredLibraryVersion: ">=0.1.0",
            requiredAppVersion: ">=1.0.0",
          },
          { extensionId: "com.example.demo", maxZipSize: 100 },
        ),
      (err) => err instanceof RnxError && err.code === "REPO_DOWNLOAD_LIMIT_EXCEEDED",
    );
    await assert.rejects(
      () =>
        downloadReleaseArchive(
          {
            version: "1.0.0",
            downloadUrl: `${base}/dl/tampered.zip`,
            sha256: shaV1,
            size: badBytes.byteLength,
            requiredLibraryVersion: ">=0.1.0",
            requiredAppVersion: ">=1.0.0",
          },
          { extensionId: "com.example.demo", maxZipSize: 100 },
        ),
      (err) => err instanceof RnxError && err.code === "REPO_PACKAGE_HASH_MISMATCH",
    );

    // End-to-end ExtensionManager installFromRepository + checkUpdates + permission-approved upgrade.
    const manifests = new Map([
      ["PK-DEMO-V1", makeManifest("com.example.demo", "1.0.0", ["storage.read"])],
      ["PK-DEMO-V2", makeManifest("com.example.demo", "2.0.0", ["storage.read", "network.fetch"])],
    ]);
    const manager = new ExtensionManager({
      appVersion: "1.4.0",
      appId: "com.example.app",
      adapter: createStubAdapter(manifests),
    });
    manager.addRepository({ id: "official", urlTemplate: `${base}/repo-a` });

    const installed = await manager.installFromRepository("com.example.demo", {
      repositoryId: "official",
      version: "1.0.0",
    });
    assert.equal(installed.version, "1.0.0");
    assert.equal(installed.source, "repo:official");

    const updates = await manager.checkUpdates({ repositoryId: "official" });
    assert.equal(updates.length, 1);
    assert.equal(updates[0].availableVersion, "2.0.0");
    assert.deepEqual(updates[0].addedPermissions, ["network.fetch"]);

    await assert.rejects(
      () =>
        manager.installFromRepository("com.example.demo", {
          repositoryId: "official",
          onPermissionChange: async () => false,
        }),
      (err) => err instanceof RnxError && err.code === "EXTENSION_PERMISSION_UPGRADE_REJECTED",
    );

    const upgraded = await manager.installFromRepository("com.example.demo", {
      repositoryId: "official",
      onPermissionChange: async (added) => added.includes("network.fetch"),
    });
    assert.equal(upgraded.version, "2.0.0");

    assert.throws(
      () =>
        validateRepositoryIndex("bad", { schemaVersion: 1, repository: { id: "x", name: "X" } }),
      (err) => err instanceof RnxError && err.code === "REPO_INVALID_INDEX",
    );
  } finally {
    await new Promise((resolve) => server.close(resolve));
  }
});
