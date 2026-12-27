import assert from "node:assert/strict";
import test from "node:test";

import { encode as encodeMsgpack } from "@msgpack/msgpack";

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
      validateAndExtractFile: async () => "{}",
      invokeBytes: async () => ({
        codec: 2,
        payload: new ArrayBuffer(0),
        metaJson: JSON.stringify({ fuelConsumed: 0, hostCalls: 0 }),
      }),
      storageInstallFromFile: async (opId) => {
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

  // Chained async host calls.
  runtime.registerHostFunction("kv.get", {
    permission: "kv.read",
    codec: "raw",
    handler: async (bytes) => new TextEncoder().encode(`got:${new TextDecoder().decode(bytes)}`),
  });
  runtime.registerHostFunction("kv.transform", {
    permission: "kv.write",
    codec: "raw",
    handler: async (bytes) => new TextEncoder().encode(`${new TextDecoder().decode(bytes)}->done`),
  });

  const chainRes = await runtime.call("com.example.demo", "chain", new TextEncoder().encode("k"), {
    codec: "raw",
  });
  assert.equal(chainRes.hostCalls, 2);
  assert.equal(new TextDecoder().decode(chainRes.data), "got:k->done");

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
