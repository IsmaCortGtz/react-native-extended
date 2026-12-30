import assert from "node:assert/strict";
import fs from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import test from "node:test";

import { encode as encodeMsgpack } from "@msgpack/msgpack";

import { createNativeRuntimeAdapter } from "../../dist/esm/adapters.js";
import { ExtensionManager } from "../../dist/esm/manager.js";
import { getNativeRnxModule, setNativeRnxModule } from "../../dist/esm/native/NativeRnxExtended.js";
import { NativeExtensionRuntime } from "../../dist/esm/native/runtime.js";
import { RnxError } from "../../dist/esm/types.js";

function createMockNativeModule() {
  const records = new Map();
  const hostSpecs = new Map();
  const abortedOps = new Set();
  const assetBytes = new Map();
  let hostCallDispatcher = null;
  let validationDispatcher = null;
  let nextCallId = 1;
  const pendingCalls = new Map();
  let tampered = false;
  const stageCalls = [];
  const cleanedDirs = [];
  const committedDirs = [];
  let storageInstallCount = 0;

  const baseRecord = {
    id: "com.example.demo",
    name: "Demo Extension",
    version: "1.0.0",
    activeSlot: "1.0.0-slot1",
    enabled: true,
    manifest: {
      manifestVersion: 1,
      id: "com.example.demo",
      name: "Demo Extension",
      version: "1.0.0",
      author: "Tester",
      requiredLibraryVersion: ">=0.1.0",
      requiredAppVersion: ">=1.0.0",
      permissions: ["kv.read", "kv.write"],
      assets: [
        {
          path: "assets/hello.txt",
          sha256: "0".repeat(64),
          size: 8,
          mimeType: "text/plain",
        },
      ],
      functions: [
        {
          name: "echo",
          path: "wasm/echo.wasm",
          sha256: "1".repeat(64),
          size: 64,
          codec: "json",
        },
        {
          name: "chain",
          path: "wasm/chain.wasm",
          sha256: "2".repeat(64),
          size: 64,
          codec: "raw",
        },
      ],
    },
    signature: { status: "skipped" },
    tofuFingerprint: null,
    installedAt: "2026-12-26T00:00:00Z",
    updatedAt: "2026-12-26T00:00:00Z",
  };

  return {
    abortedOps,
    stageCalls,
    cleanedDirs,
    committedDirs,
    get storageInstallCount() {
      return storageInstallCount;
    },
    setTampered(value) {
      tampered = value;
    },
    mod: {
      getCoreVersion: () => "0.1.0",
      getDefaultSandboxRoot: () => "/data/user/0/app/files/react-native-extended",
      setHostCallDispatcher: (fn) => {
        hostCallDispatcher = fn;
      },
      setValidationEventDispatcher: (fn) => {
        validationDispatcher = fn;
      },
      registerHostFunction: (specJson) => {
        const parsed = JSON.parse(specJson);
        hostSpecs.set(parsed.name, parsed);
      },
      invalidateExtension: () => {},
      abortOperation: (opId) => {
        abortedOps.add(opId);
        return true;
      },
      resolveHostCall: (callId, codec, payload) => {
        const entry = pendingCalls.get(callId);
        if (!entry) {
          return false;
        }
        pendingCalls.delete(callId);
        entry.resolve({ codec, payload: new Uint8Array(payload) });
        return true;
      },
      rejectHostCall: (callId, errorJson) => {
        const entry = pendingCalls.get(callId);
        if (!entry) {
          return false;
        }
        pendingCalls.delete(callId);
        entry.reject(errorJson);
        return true;
      },
      validateAndExtractFile: async (opId, zipPath, stagingRoot, destDir, optionsJson) => {
        stageCalls.push({
          kind: "file",
          opId,
          zipPath,
          stagingRoot,
          destDir,
          options: JSON.parse(optionsJson),
        });
        validationDispatcher?.(
          opId,
          JSON.stringify({
            type: "manifest",
            manifest: baseRecord.manifest,
            signature: baseRecord.signature,
          }),
        );
        validationDispatcher?.(
          opId,
          JSON.stringify({
            type: "entry",
            entry: {
              path: "assets/hello.txt",
              declaredSize: 8,
              compressedSize: 8,
              entryIndex: 0,
              totalEntries: 2,
            },
          }),
        );
        if (abortedOps.has(opId)) {
          throw JSON.stringify({
            code: "OPERATION_ABORTED",
            numericCode: 1401,
            category: "lifecycle",
            message: "Operation aborted by callback",
          });
        }
        return JSON.stringify({
          manifest: baseRecord.manifest,
          signature: baseRecord.signature,
          totalUncompressedBytes: 72,
          processedEntries: 2,
        });
      },
      validateAndExtractBytes: async (opId, zipBytes, stagingRoot, destDir, optionsJson) => {
        stageCalls.push({
          kind: "bytes",
          opId,
          size: zipBytes.byteLength,
          stagingRoot,
          destDir,
          options: JSON.parse(optionsJson),
        });
        validationDispatcher?.(
          opId,
          JSON.stringify({
            type: "manifest",
            manifest: baseRecord.manifest,
            signature: baseRecord.signature,
          }),
        );
        return JSON.stringify({
          manifest: baseRecord.manifest,
          signature: baseRecord.signature,
          totalUncompressedBytes: 72,
          processedEntries: 2,
        });
      },
      storageCommitStaged: (_sandboxRoot, stagedDir, summaryJson, source) => {
        const summary = JSON.parse(summaryJson);
        committedDirs.push({ stagedDir, source });
        const rec = {
          ...baseRecord,
          id: summary.manifest.id,
          name: summary.manifest.name,
          version: summary.manifest.version,
          manifest: summary.manifest,
          signature: summary.signature,
          source: source || undefined,
        };
        records.set(rec.id, rec);
        assetBytes.set(`${rec.id}:assets/hello.txt`, new TextEncoder().encode("hello-v1"));
        return JSON.stringify(rec);
      },
      storageCleanupStaged: (_sandboxRoot, stagedDir) => {
        cleanedDirs.push(stagedDir);
      },
      invokeBytes: async () => ({
        codec: 2,
        payload: new ArrayBuffer(0),
        metaJson: JSON.stringify({ fuelConsumed: 0, hostCalls: 0 }),
      }),
      storageInstallFromFile: async (opId) => {
        storageInstallCount += 1;
        validationDispatcher?.(
          opId,
          JSON.stringify({
            type: "manifest",
            manifest: baseRecord.manifest,
            signature: baseRecord.signature,
          }),
        );
        validationDispatcher?.(
          opId,
          JSON.stringify({
            type: "entry",
            entry: {
              path: "assets/hello.txt",
              declaredSize: 8,
              compressedSize: 8,
              entryIndex: 0,
              totalEntries: 2,
            },
          }),
        );
        if (abortedOps.has(opId)) {
          throw JSON.stringify({
            code: "OPERATION_ABORTED",
            numericCode: 1401,
            category: "lifecycle",
            message: "Operation aborted by callback",
          });
        }
        records.set(baseRecord.id, baseRecord);
        assetBytes.set(`${baseRecord.id}:assets/hello.txt`, new TextEncoder().encode("hello-v1"));
        return JSON.stringify(baseRecord);
      },
      storageList: () => JSON.stringify(Array.from(records.values())),
      storageGet: (_root, id) => JSON.stringify(records.get(id) ?? null),
      storageSetEnabled: (_root, id, enabled) => {
        const rec = records.get(id);
        if (!rec) {
          throw JSON.stringify({
            code: "EXTENSION_NOT_FOUND",
            numericCode: 1403,
            category: "lifecycle",
            message: `Missing ${id}`,
          });
        }
        rec.enabled = enabled;
        return JSON.stringify(rec);
      },
      storageVerifyExtension: (_root, _id, mode) => {
        if (tampered && mode !== "none") {
          throw JSON.stringify({
            code: "STORAGE_CORRUPTED",
            numericCode: 1410,
            category: "lifecycle",
            message: "Tampered file detected",
          });
        }
      },
      storageGetAssetUri: (_root, id, relPath) => {
        if (!records.has(id)) {
          throw JSON.stringify({
            code: "EXTENSION_NOT_FOUND",
            numericCode: 1403,
            category: "lifecycle",
            message: "Not found",
          });
        }
        return JSON.stringify({
          uri: `file:///data/user/0/app/files/react-native-extended/extensions/${id}/${relPath}`,
        });
      },
      storageReadFile: (_root, id, relPath) => {
        const data = assetBytes.get(`${id}:${relPath}`);
        assert.ok(data);
        return data.slice().buffer;
      },
      storageUninstall: (_root, id) => {
        records.delete(id);
      },
      invokeInstalled: async (_opId, _root, extId, fnName, reqJson, payload) => {
        if (tampered) {
          throw JSON.stringify({
            code: "STORAGE_CORRUPTED",
            numericCode: 1410,
            category: "lifecycle",
            message: "WASM hash mismatch on load",
          });
        }
        const req = JSON.parse(reqJson);
        if (fnName === "echo") {
          const codecNum = req.codec === "raw" ? 0 : req.codec === "msgpack" ? 1 : 2;
          return {
            codec: codecNum,
            payload,
            metaJson: JSON.stringify({ fuelConsumed: 42, hostCalls: 0 }),
          };
        }
        if (fnName === "chain") {
          const dispatch = async (hostFn, data) => {
            const callId = nextCallId++;
            const p = new Promise((resolve, reject) => {
              pendingCalls.set(callId, { resolve, reject });
            });
            hostCallDispatcher?.(
              callId,
              JSON.stringify({
                extensionId: extId,
                functionName: fnName,
                hostFunction: hostFn,
                codec: "raw",
                requiredPermission: hostSpecs.get(hostFn)?.requiredPermission,
              }),
              data.slice().buffer,
            );
            return p;
          };
          const step1 = await dispatch("kv.get", new Uint8Array(payload));
          const step2 = await dispatch("kv.transform", step1.payload);
          return {
            codec: 0,
            payload: step2.payload.slice().buffer,
            metaJson: JSON.stringify({ fuelConsumed: 120, hostCalls: 2 }),
          };
        }
        throw new Error(`Unexpected function ${fnName}`);
      },
    },
  };
}

test("installs from file://, handles abort, supports codecs, chained async host calls, dynamic perms, verifyOnLoad, and uninstall", async () => {
  const mock = createMockNativeModule();
  const runtime = new NativeExtensionRuntime({
    appVersion: "1.0.0",
    nativeModule: mock.mod,
  });

  // Abort during install callback triggers abortOperation and surfaces OPERATION_ABORTED.
  await assert.rejects(
    () =>
      runtime.installFromFile("file:///tmp/demo.zip", {
        callbacks: {
          onEntry: (_entry, abort) => abort(),
        },
      }),
    (err) => err instanceof RnxError && err.code === "OPERATION_ABORTED",
  );

  // Clean install succeeds and forwards manifest/entry events.
  const events = [];
  const installed = await runtime.installFromFile("file:///tmp/demo.zip", {
    callbacks: {
      onManifest: (manifest) => events.push(`manifest:${manifest.id}`),
      onEntry: (entry) => events.push(`entry:${entry.path}`),
    },
  });
  assert.equal(installed.id, "com.example.demo");
  assert.deepEqual(events, ["manifest:com.example.demo", "entry:assets/hello.txt"]);

  // file:// asset URI and binary reads.
  const uri = await runtime.getAssetUri("com.example.demo", "assets/hello.txt", "all");
  assert.ok(uri.startsWith("file://"));
  const asset = await runtime.readAssetBytes("com.example.demo", "assets/hello.txt", "all");
  assert.equal(new TextDecoder().decode(asset), "hello-v1");

  // Echo across json, msgpack, and raw codecs.
  const jsonRes = await runtime.call("com.example.demo", "echo", { greet: "hola" });
  assert.deepEqual(jsonRes.data, { greet: "hola" });
  assert.equal(jsonRes.codec, "json");

  const mpRes = await runtime.call(
    "com.example.demo",
    "echo",
    { bin: new Uint8Array([1, 2, 3]) },
    { codec: "msgpack" },
  );
  assert.equal(mpRes.codec, "msgpack");
  assert.ok(encodeMsgpack(mpRes.data).byteLength > 0);

  const rawPayload = new Uint8Array([10, 20, 30, 40]);
  const rawRes = await runtime.call("com.example.demo", "echo", rawPayload, { codec: "raw" });
  assert.deepEqual(rawRes.data, rawPayload);

  // Chained async host calls with verified HostCallContext.
  const seenContexts = [];
  runtime.registerHostFunction("kv.get", {
    permission: "kv.read",
    codec: "raw",
    handler: async (bytes, _codec, context) => {
      seenContexts.push(context);
      return new TextEncoder().encode(`got:${new TextDecoder().decode(bytes)}`);
    },
  });
  runtime.registerHostFunction("kv.transform", {
    permission: "kv.write",
    codec: "raw",
    handler: async (bytes, _codec, context) => {
      seenContexts.push(context);
      return new TextEncoder().encode(`${new TextDecoder().decode(bytes)}->done`);
    },
  });

  const chainRes = await runtime.call("com.example.demo", "chain", new TextEncoder().encode("k"), {
    codec: "raw",
  });
  assert.equal(chainRes.hostCalls, 2);
  assert.equal(new TextDecoder().decode(chainRes.data), "got:k->done");
  assert.deepEqual(seenContexts, [
    {
      extensionId: "com.example.demo",
      functionName: "chain",
      hostFunction: "kv.get",
      permission: "kv.read",
    },
    {
      extensionId: "com.example.demo",
      functionName: "chain",
      hostFunction: "kv.transform",
      permission: "kv.write",
    },
  ]);

  // Dynamic permission check blocks second host call.
  runtime.setPermissionChecker((req) => req.hostFunction !== "kv.transform");
  await assert.rejects(
    () =>
      runtime.call("com.example.demo", "chain", new TextEncoder().encode("k"), { codec: "raw" }),
    (err) => err instanceof RnxError && err.code === "PERMISSION_DENIED",
  );

  // verifyOnLoad tamper error propagates as typed RnxError STORAGE_CORRUPTED.
  mock.setTampered(true);
  await assert.rejects(
    () => runtime.verifyExtension("com.example.demo", "wasm-only"),
    (err) => err instanceof RnxError && err.code === "STORAGE_CORRUPTED",
  );
  await assert.rejects(
    () => runtime.call("com.example.demo", "echo", {}),
    (err) => err instanceof RnxError && err.code === "STORAGE_CORRUPTED",
  );
  await runtime.verifyExtension("com.example.demo", "none");

  // Uninstall cleans registry.
  await runtime.uninstall("com.example.demo");
  assert.equal(await runtime.storage.get("com.example.demo"), null);
  runtime.dispose();
});

test("getNativeRnxModule resolves __turboModuleProxy first, falls back to TurboModuleRegistry and nativeModuleProxy, and errors when absent", () => {
  const g = globalThis;
  const prevProxy = g.__turboModuleProxy;
  const prevRegistry = g.TurboModuleRegistry;
  const prevNativeProxy = g.nativeModuleProxy;
  const proxyMod = { tag: "proxy" };
  const registryMod = { tag: "registry" };
  const nativeProxyMod = { tag: "nativeProxy" };
  const explicitMod = { tag: "explicit" };

  try {
    setNativeRnxModule(null);
    delete g.__turboModuleProxy;
    delete g.TurboModuleRegistry;
    delete g.nativeModuleProxy;
    assert.throws(
      () => getNativeRnxModule(),
      (err) => err instanceof RnxError && err.code === "CONFIG_INVALID",
    );

    g.nativeModuleProxy = { RnxExtended: nativeProxyMod };
    assert.equal(getNativeRnxModule(), nativeProxyMod);

    g.__turboModuleProxy = () => {
      throw new Error("boom");
    };
    assert.equal(getNativeRnxModule(), nativeProxyMod);

    g.TurboModuleRegistry = { get: (name) => (name === "RnxExtended" ? registryMod : null) };
    assert.equal(getNativeRnxModule(), registryMod);

    g.__turboModuleProxy = (name) => (name === "RnxExtended" ? proxyMod : null);
    assert.equal(getNativeRnxModule(), proxyMod);

    setNativeRnxModule(explicitMod);
    assert.equal(getNativeRnxModule(), explicitMod);
  } finally {
    setNativeRnxModule(null);
    if (prevProxy === undefined) {
      delete g.__turboModuleProxy;
    } else {
      g.__turboModuleProxy = prevProxy;
    }
    if (prevRegistry === undefined) {
      delete g.TurboModuleRegistry;
    } else {
      g.TurboModuleRegistry = prevRegistry;
    }
    if (prevNativeProxy === undefined) {
      delete g.nativeModuleProxy;
    } else {
      g.nativeModuleProxy = prevNativeProxy;
    }
  }
});

test("react-native entrypoint wires TurboModuleRegistry and NativeModules fallback without polluting default entrypoint", () => {
  const require = createRequire(import.meta.url);
  const Module = require("node:module");
  const loadKey = "_load";
  const g = globalThis;
  const prevProxy = g.__turboModuleProxy;
  const prevRegistry = g.TurboModuleRegistry;
  const prevNativeProxy = g.nativeModuleProxy;
  const prevLoad = Module[loadKey];
  const rnMod = { tag: "rn-turbomodule-registry" };
  const legacyMod = { tag: "rn-native-modules" };

  const rnMock = {
    TurboModuleRegistry: {
      get: (name) => (name === "RnxExtended" ? rnMod : null),
    },
    NativeModules: {},
  };

  const rnEntryPath = require.resolve("../../dist/cjs/index.rn.js");
  const rnLookupPath = require.resolve("../../dist/cjs/native/rnLookup.js");
  const nativeModPath = require.resolve("../../dist/cjs/native/NativeRnxExtended.js");
  let loadedRnPkg = null;

  try {
    delete g.__turboModuleProxy;
    delete g.TurboModuleRegistry;
    delete g.nativeModuleProxy;

    delete require.cache[rnEntryPath];
    delete require.cache[rnLookupPath];
    delete require.cache[nativeModPath];

    Module[loadKey] = function patchedLoad(request, parent, isMain) {
      if (request === "react-native") {
        return rnMock;
      }
      return prevLoad.call(this, request, parent, isMain);
    };

    loadedRnPkg = require("../../dist/cjs/index.rn.js");
    loadedRnPkg.native.setNativeRnxModule(null);
    assert.equal(loadedRnPkg.native.getNativeRnxModule(), rnMod);

    rnMock.TurboModuleRegistry.get = () => null;
    rnMock.NativeModules.RnxExtended = legacyMod;
    assert.equal(loadedRnPkg.native.getNativeRnxModule(), legacyMod);

    const distRoot = path.resolve(import.meta.dirname, "../../dist");
    const esmNative = fs.readFileSync(
      path.join(distRoot, "esm/native/NativeRnxExtended.js"),
      "utf8",
    );
    const cjsNative = fs.readFileSync(
      path.join(distRoot, "cjs/native/NativeRnxExtended.js"),
      "utf8",
    );
    const esmLookup = fs.readFileSync(path.join(distRoot, "esm/native/rnLookup.js"), "utf8");
    const esmLookupDts = fs.readFileSync(path.join(distRoot, "esm/native/rnLookup.d.ts"), "utf8");
    assert.equal(stripComments(esmNative).includes("react-native"), false);
    assert.equal(stripComments(cjsNative).includes("react-native"), false);
    assert.match(esmLookup, /from\s+["']react-native["']/);
    assert.equal(esmLookupDts.includes("react-native"), false);

    const esmDir = path.join(distRoot, "esm");
    assert.ok(
      walkGraph(esmDir, path.join(esmDir, "index.rn.js"), /(?:from|import)\s+["'](\.[^"']+)["']/g) >
        1,
    );
    const cjsDir = path.join(distRoot, "cjs");
    assert.ok(
      walkGraph(cjsDir, path.join(cjsDir, "index.rn.js"), /require\(["'](\.[^"']+)["']\)/g) > 1,
    );
  } finally {
    Module[loadKey] = prevLoad;
    loadedRnPkg?.native?.setNativeRnxModule(null);
    loadedRnPkg?.native?.setReactNativeModuleFallback?.(null);
    delete require.cache[rnEntryPath];
    delete require.cache[rnLookupPath];
    delete require.cache[nativeModPath];
    if (prevProxy === undefined) {
      delete g.__turboModuleProxy;
    } else {
      g.__turboModuleProxy = prevProxy;
    }
    if (prevRegistry === undefined) {
      delete g.TurboModuleRegistry;
    } else {
      g.TurboModuleRegistry = prevRegistry;
    }
    if (prevNativeProxy === undefined) {
      delete g.nativeModuleProxy;
    } else {
      g.nativeModuleProxy = prevNativeProxy;
    }
  }
});

test("createNativeRuntimeAdapter forwards appVersion/libraryVersion, callbacks, promotes staged dir without re-extracting, cleans up on rollback, and supports installFromBytes", async () => {
  const mock = createMockNativeModule();
  const runtime = new NativeExtensionRuntime({
    appVersion: "2.3.4",
    libraryVersion: "0.3.0",
    nativeModule: mock.mod,
  });
  const adapter = createNativeRuntimeAdapter(runtime, "android");
  const manager = new ExtensionManager({
    appVersion: "2.3.4",
    libraryVersion: "0.3.0",
    adapter,
    signaturePolicy: { policy: "optional" },
  });

  // 1. Abort inside stageFromFile callback propagates OPERATION_ABORTED.
  await assert.rejects(
    () =>
      manager.installFromFile("file:///tmp/demo.zip", {
        onEntry: (_entry, abort) => abort(),
      }),
    (err) => err instanceof RnxError && err.code === "OPERATION_ABORTED",
  );
  assert.equal(mock.stageCalls[0].options.appVersion, "2.3.4");
  assert.equal(mock.stageCalls[0].options.libraryVersion, "0.3.0");

  // 2. onBeforeCommit returning false rolls back staged dir via storageCleanupStaged.
  const events = [];
  await assert.rejects(
    () =>
      manager.installFromFile("file:///tmp/demo.zip", {
        onManifest: (manifest) => events.push(`manifest:${manifest.id}`),
        onBeforeCommit: async () => false,
      }),
    (err) => err instanceof RnxError && err.code === "OPERATION_ABORTED",
  );
  assert.deepEqual(events, ["manifest:com.example.demo"]);
  assert.equal(mock.cleanedDirs.length, 1);
  assert.equal(mock.committedDirs.length, 0);

  // 3. Clean installFromFile promotes via storageCommitStaged and never calls storageInstallFromFile.
  const installed = await manager.installFromFile("file:///tmp/demo.zip", {
    source: "file://local",
  });
  assert.equal(installed.id, "com.example.demo");
  assert.equal(mock.committedDirs.length, 1);
  assert.equal(mock.storageInstallCount, 0);

  // 4. installFromBytes works end-to-end via stageFromBytes -> validateAndExtractBytes -> commitStaged.
  const upgraded = await manager.installFromBytes(new Uint8Array([80, 75, 3, 4]), {
    allowUpgrade: true,
    source: "repo:test",
  });
  assert.equal(upgraded.id, "com.example.demo");
  assert.equal(mock.stageCalls.at(-1).kind, "bytes");
  assert.equal(mock.stageCalls.at(-1).options.appVersion, "2.3.4");
  assert.equal(mock.stageCalls.at(-1).options.libraryVersion, "0.3.0");
  assert.equal(mock.committedDirs.length, 2);

  manager.dispose();
});

test("CommonJS build loads cleanly via require()", () => {
  const require = createRequire(import.meta.url);
  const pkg = require("../../dist/cjs/index.js");
  assert.equal(typeof pkg.ExtensionManager, "function");
  assert.equal(typeof pkg.createNativeRuntimeAdapter, "function");
  assert.equal(typeof pkg.createWebRuntimeAdapter, "function");
  assert.equal(typeof pkg.RnxError, "function");
  assert.equal(typeof pkg.native?.getNativeRnxModule, "function");
  assert.equal("web" in pkg, false);

  const webPkg = require("../../dist/cjs/web/index.js");
  assert.equal(typeof webPkg.WebExtensionRuntime, "function");
  assert.equal(typeof webPkg.WebStorageBackend, "function");
  assert.equal(typeof webPkg.WebWorkerPool, "function");
});

function stripComments(source) {
  return source.replace(/\/\*[\s\S]*?\*\//g, "").replace(/\/\/.*$/gm, "");
}

function walkGraph(baseDir, entryFile, specifierRegex) {
  const visited = new Set();
  const queue = [entryFile];
  while (queue.length > 0) {
    const file = queue.pop();
    if (visited.has(file)) {
      continue;
    }
    visited.add(file);
    const rel = path.relative(baseDir, file).replaceAll(path.sep, "/");
    assert.equal(rel.startsWith("web/"), false, `Root entrypoint reached Web-only module '${rel}'`);
    const content = stripComments(fs.readFileSync(file, "utf8"));
    assert.equal(
      /\bimport\s*\(/.test(content),
      false,
      `Root entrypoint module '${rel}' contains a dynamic import()`,
    );
    for (const match of content.matchAll(specifierRegex)) {
      const spec = match[1];
      const next = path.resolve(path.dirname(file), spec);
      assert.equal(fs.existsSync(next), true, `Missing resolved module '${spec}' from '${rel}'`);
      queue.push(next);
    }
  }
  return visited.size;
}

test("root entrypoint graph excludes web runtime and dynamic imports (Metro compatibility)", async () => {
  const distRoot = path.resolve(import.meta.dirname, "../../dist");

  const esmDir = path.join(distRoot, "esm");
  const esmCount = walkGraph(
    esmDir,
    path.join(esmDir, "index.js"),
    /(?:from|import)\s+["'](\.[^"']+)["']/g,
  );
  assert.ok(esmCount > 1, "Expected ESM entrypoint graph to include multiple modules");

  const cjsDir = path.join(distRoot, "cjs");
  const cjsCount = walkGraph(
    cjsDir,
    path.join(cjsDir, "index.js"),
    /require\(["'](\.[^"']+)["']\)/g,
  );
  assert.ok(cjsCount > 1, "Expected CJS entrypoint graph to include multiple modules");

  const webEsm = await import("../../dist/esm/web/index.js");
  assert.equal(typeof webEsm.WebExtensionRuntime, "function");
  const nativeEsm = await import("../../dist/esm/native/index.js");
  assert.equal(typeof nativeEsm.NativeExtensionRuntime, "function");
});

test("native packaging uses C++20, codegen-free autolinking, and single Android CMake build", () => {
  const pkgRoot = path.resolve(import.meta.dirname, "../..");
  const pkgJson = JSON.parse(fs.readFileSync(path.join(pkgRoot, "package.json"), "utf8"));
  assert.equal("codegenConfig" in pkgJson, false);

  const require = createRequire(import.meta.url);
  const rnConfig = require(path.join(pkgRoot, "react-native.config.js"));
  const androidCfg = rnConfig?.dependency?.platforms?.android;
  assert.equal(androidCfg?.libraryName, "RnxExtendedSpec");
  assert.equal(androidCfg?.cxxModuleCMakeListsPath, "src/main/jni/CMakeLists.txt");
  assert.equal(androidCfg?.cxxModuleCMakeListsModuleName, "rnx_extended_cxxmodule");
  assert.equal(androidCfg?.cxxModuleHeaderName, "RnxExtendedTurboModule");

  const cmake = fs.readFileSync(path.join(pkgRoot, "android/src/main/jni/CMakeLists.txt"), "utf8");
  assert.match(cmake, /set\(CMAKE_CXX_STANDARD 20\)/);
  assert.match(cmake, /target_compile_features\(rnx_extended_cxxmodule PRIVATE cxx_std_20\)/);

  const podspec = fs.readFileSync(path.join(pkgRoot, "react-native-extended.podspec"), "utf8");
  assert.match(podspec, /"CLANG_CXX_LANGUAGE_STANDARD"\s*=>\s*"c\+\+20"/);

  const gradle = fs.readFileSync(path.join(pkgRoot, "android/build.gradle"), "utf8");
  assert.equal(gradle.includes("externalNativeBuild"), false);
  assert.equal(gradle.includes("jniLibs.srcDirs"), false);

  const specHeader = fs.readFileSync(path.join(pkgRoot, "cpp/RnxExtendedSpec.h"), "utf8");
  assert.match(
    specHeader,
    /#if defined\(__ANDROID__\) \|\| __has_include\(<ReactCommon\/JavaTurboModule\.h>\)/,
  );
  assert.match(specHeader, /RnxExtendedSpec_ModuleProvider/);

  const turboHeader = fs.readFileSync(path.join(pkgRoot, "cpp/RnxExtendedTurboModule.h"), "utf8");
  assert.match(
    turboHeader,
    /namespace facebook::react\s*\{\s*using RnxExtendedTurboModule = ::rnx::RnxExtendedTurboModule;/,
  );

  const iosProvider = fs.readFileSync(
    path.join(pkgRoot, "ios/RnxExtendedModuleProvider.mm"),
    "utf8",
  );
  assert.match(iosProvider, /registerCxxModuleToGlobalModuleMap/);
});
