import { RnxError } from "../../src/index.js";
import { WebExtensionRuntime } from "../../src/web/index.js";
import { WebWorkerPool } from "../../src/web/worker/pool.js";
import { hasJspiSupport } from "../../src/web/worker/jspi.js";

interface CorpusMeta {
  keyA: { publicKey: string; fingerprint: string };
  keyB: { publicKey: string; fingerprint: string };
}

interface TestResult {
  name: string;
  ok: boolean;
  detail?: string;
}

const textEnc = new TextEncoder();
const textDec = new TextDecoder();

function assert(cond: unknown, message: string): asserts cond {
  if (!cond) {
    throw new Error(message);
  }
}

function assertEqual<T>(actual: T, expected: T, message: string): void {
  if (actual !== expected) {
    throw new Error(`${message}: expected ${String(expected)}, got ${String(actual)}`);
  }
}

function bytesEqual(a: Uint8Array, b: Uint8Array): boolean {
  if (a.byteLength !== b.byteLength) {
    return false;
  }
  for (let i = 0; i < a.byteLength; i += 1) {
    if (a[i] !== b[i]) {
      return false;
    }
  }
  return true;
}

async function fetchBytes(path: string): Promise<Uint8Array> {
  const res = await fetch(path);
  if (!res.ok) {
    throw new Error(`Failed fetching ${path}: HTTP ${res.status}`);
  }
  return new Uint8Array(await res.arrayBuffer());
}

async function runErrorCase(
  fn: () => Promise<unknown>,
  expectedCode: string,
  label: string,
): Promise<void> {
  try {
    await fn();
  } catch (err) {
    const rnx = RnxError.fromUnknown(err);
    assertEqual(rnx.code, expectedCode, `${label} error code`);
    return;
  }
  throw new Error(`${label}: expected RnxError '${expectedCode}', but call succeeded`);
}

function makeWorker(): Worker {
  return new Worker("/worker.js", { type: "module" });
}

async function runAllTests(): Promise<TestResult[]> {
  const results: TestResult[] = [];
  const run = async (name: string, fn: () => Promise<void>) => {
    try {
      await fn();
      results.push({ name, ok: true });
    } catch (err) {
      results.push({
        name,
        ok: false,
        detail: err instanceof Error ? err.message : String(err),
      });
    }
  };

  const meta = (await (await fetch("/corpus/meta.json")).json()) as CorpusMeta;
  const rnxWasmJsUrl = "/pkg/rnx_wasm.js";
  const rnxWasmBinaryUrl = "/pkg/rnx_wasm_bg.wasm";

  await run("no_shared_array_buffer_or_coop_coep", async () => {
    assertEqual(globalThis.crossOriginIsolated, false, "crossOriginIsolated must be false");
  });

  await run("zip_manifest_semver_and_signature_parity", async () => {
    const rt = new WebExtensionRuntime({
      appVersion: "1.0.0",
      dbName: `rnx_parity_${Date.now()}`,
      workerFactory: makeWorker,
      rnxWasmJsUrl,
      rnxWasmBinaryUrl,
    });
    await rt.init();
    try {
      const bombLimits = {
        maxZipSize: 50 * 1024 * 1024,
        maxFileSize: 20 * 1024 * 1024,
        maxTotalUncompressedSize: 100 * 1024 * 1024,
        maxEntries: 512,
        maxCompressionRatio: 10,
        minBytesForRatioCheck: 32 * 1024,
        maxManifestSize: 256 * 1024,
        maxSignatureSize: 4 * 1024,
        maxPathLength: 256,
      };

      const cases: Array<[string, string, Parameters<WebExtensionRuntime["installFromBytes"]>[1]]> =
        [
          ["zip_bomb.zip", "ZIP_COMPRESSION_RATIO_EXCEEDED", { limits: bombLimits }],
          ["spoof_lfh.zip", "ZIP_HEADER_DISCREPANCY", {}],
          ["spoof_cd.zip", "ZIP_HEADER_DISCREPANCY", {}],
          ["cd_crc_mismatch.zip", "ZIP_HEADER_DISCREPANCY", {}],
          ["zip_slip.zip", "ZIP_SLIP_PATH_REJECTED", {}],
          ["zip_slip_abs.zip", "ZIP_SLIP_PATH_REJECTED", {}],
          ["symlink.zip", "ZIP_SYMLINK_REJECTED", {}],
          ["dup_exact.zip", "ZIP_DUPLICATE_ENTRY", {}],
          ["dup_case.zip", "ZIP_DUPLICATE_ENTRY", {}],
          ["encrypted.zip", "ZIP_ENCRYPTED_NOT_ALLOWED", {}],
          ["bad_compression.zip", "ZIP_UNSUPPORTED_COMPRESSION", {}],
          ["orphan.zip", "INTEGRITY_ORPHAN_FILE", {}],
          ["missing_file.zip", "INTEGRITY_MISSING_FILE", {}],
          ["tampered_hash.zip", "INTEGRITY_HASH_MISMATCH", {}],
          ["bad_semver.zip", "MANIFEST_INCOMPATIBLE_APP_VERSION", {}],
          ["tampered_sig.zip", "SIGNATURE_INVALID", { signaturePolicy: { policy: "optional" } }],
          [
            "valid_v2_signed_b.zip",
            "SIGNATURE_KEY_NOT_TRUSTED",
            { signaturePolicy: { policy: "pinned", trustedPublicKeys: [meta.keyA.publicKey] } },
          ],
          [
            "valid_unsigned.zip",
            "SIGNATURE_MISSING",
            { signaturePolicy: { policy: "pinned", trustedPublicKeys: [meta.keyA.publicKey] } },
          ],
          [
            "valid_v2_signed_b.zip",
            "SIGNATURE_KEY_MISMATCH",
            { signaturePolicy: { policy: "tofu", pinnedFingerprint: meta.keyA.fingerprint } },
          ],
        ];

      for (const [file, expectedCode, opts] of cases) {
        const bytes = await fetchBytes(`/corpus/${file}`);
        await runErrorCase(() => rt.installFromBytes(bytes, opts), expectedCode, file);
      }

      const valid = await fetchBytes("/corpus/valid_unsigned.zip");
      await runErrorCase(
        () =>
          rt.installFromBytes(valid, {
            callbacks: {
              onManifest: (_m, _s, abort) => abort(),
            },
          }),
        "OPERATION_ABORTED",
        "abort onManifest",
      );
    } finally {
      rt.dispose();
    }
  });

  await run("opfs_indexeddb_atomic_upgrade_and_blob_lifecycle", async () => {
    const rt = new WebExtensionRuntime({
      appVersion: "1.0.0",
      dbName: `rnx_storage_${Date.now()}`,
      workerFactory: makeWorker,
      rnxWasmJsUrl,
      rnxWasmBinaryUrl,
    });
    await rt.init();
    try {
      const v1 = await fetchBytes("/corpus/valid_v1_signed_a.zip");
      const v2a = await fetchBytes("/corpus/valid_v2_signed_a.zip");
      const v2b = await fetchBytes("/corpus/valid_v2_signed_b.zip");

      const rec1 = await rt.installFromBytes(v1, {
        signaturePolicy: { policy: "tofu", pinnedFingerprint: null },
      });
      assertEqual(rec1.version, "1.0.0", "installed version");
      assertEqual(rec1.tofuFingerprint, meta.keyA.fingerprint, "TOFU fingerprint");
      assertEqual((await rt.listExtensions()).length, 1, "listExtensions count");
      assertEqual(
        textDec.decode(await rt.readAssetBytes(rec1.id, "assets/hello.txt")),
        "hello-v1",
        "v1 asset bytes",
      );
      const blobUri = await rt.getAssetUri(rec1.id, "assets/hello.txt");
      assert(blobUri.startsWith("blob:"), "expected blob: URL");
      assertEqual(await (await fetch(blobUri)).text(), "hello-v1", "blob URL fetch content");
      assertEqual(rt.storage.blobUrls.activeCount(rec1.id), 1, "active blob URL count");

      // Failed upgrade must leave v1 intact
      await runErrorCase(
        () =>
          rt.installFromBytes(v2b, {
            signaturePolicy: { policy: "tofu", pinnedFingerprint: rec1.tofuFingerprint },
          }),
        "SIGNATURE_KEY_MISMATCH",
        "rotated TOFU upgrade",
      );
      assertEqual(
        (await rt.getExtension(rec1.id))?.version,
        "1.0.0",
        "v1 remains active after failed upgrade",
      );
      assertEqual(
        textDec.decode(await rt.readAssetBytes(rec1.id, "assets/hello.txt")),
        "hello-v1",
        "v1 asset remains intact",
      );

      // Valid upgrade revokes old Blob URLs and switches atomically
      const rec2 = await rt.installFromBytes(v2a, {
        signaturePolicy: { policy: "tofu", pinnedFingerprint: rec1.tofuFingerprint },
      });
      assertEqual(rec2.version, "2.0.0", "upgraded version");
      assertEqual(rt.storage.blobUrls.activeCount(rec1.id), 0, "old blob URLs revoked on upgrade");
      assertEqual(
        textDec.decode(await rt.readAssetBytes(rec2.id, "assets/hello.txt")),
        "hello-v2",
        "v2 asset bytes",
      );

      // Uninstall cleans IDB, OPFS, and Blob URLs
      const uri2 = await rt.getAssetUri(rec2.id, "assets/hello.txt");
      assertEqual(rt.storage.blobUrls.activeCount(rec2.id), 1, "blob URL tracked before uninstall");
      await rt.uninstall(rec2.id);
      assertEqual(await rt.getExtension(rec2.id), null, "record removed after uninstall");
      assertEqual(rt.storage.blobUrls.activeCount(), 0, "blob URLs revoked after uninstall");
      await runErrorCase(
        () => rt.storage.files.readFileBytes(rec2.id, rec2.activeSlot, "assets/hello.txt"),
        "ASSET_NOT_FOUND",
        "OPFS slot removed after uninstall",
      );
      void uri2;
    } finally {
      rt.dispose();
    }
  });

  await run("worker_pool_transferable_timeout_oom_and_isolation", async () => {
    const pool = new WebWorkerPool({
      workerFactory: makeWorker,
      maxWorkers: 2,
      rnxWasmJsUrl,
      rnxWasmBinaryUrl,
    });
    const limits = {
      maxMemoryPages: 128,
      maxTableElements: 1024,
      fuelLimit: 10_000_000,
      timeoutMs: 5_000,
      maxPayloadBytes: 4 * 1024 * 1024,
      verifyOnLoad: "wasm-only" as const,
    };

    try {
      const echoWasm = await fetchBytes("/corpus/echo.wasm");
      const counterWasm = await fetchBytes("/corpus/counter.wasm");
      const loopWasm = await fetchBytes("/corpus/infinite_loop.wasm");
      const oomWasm = await fetchBytes("/corpus/oom_grow.wasm");
      const trapWasm = await fetchBytes("/corpus/trap.wasm");
      const guestErrWasm = await fetchBytes("/corpus/guest_error.wasm");
      const badAbiWasm = await fetchBytes("/corpus/bad_abi.wasm");

      // Explicit zero-copy Transferable detachment check
      const rawBytes = textEnc.encode("zero-copy-payload");
      const standalone = new ArrayBuffer(rawBytes.byteLength);
      new Uint8Array(standalone).set(rawBytes);
      const echoRes = await pool.invoke({
        extensionId: "pool-test",
        functionName: "echo",
        sha256: "e1",
        wasmBytes: echoWasm,
        codec: "raw",
        payload: new Uint8Array(0),
        transferPayloadBuffer: standalone,
        effectivePermissions: [],
        limits,
      });
      assertEqual(standalone.byteLength, 0, "ArrayBuffer must be detached after transfer");
      assertEqual(textDec.decode(echoRes.payload), "zero-copy-payload", "echoed payload");

      // State isolation across calls
      for (let i = 0; i < 3; i += 1) {
        const res = await pool.invoke({
          extensionId: "pool-test",
          functionName: "counter",
          sha256: "c1",
          wasmBytes: counterWasm,
          codec: "raw",
          payload: new Uint8Array(0),
          effectivePermissions: [],
          limits,
        });
        const view = new DataView(res.payload.buffer, res.payload.byteOffset, 8);
        assertEqual(view.getUint32(0, true), 1, `global counter run ${i}`);
        assertEqual(view.getUint32(4, true), 1, `memory counter run ${i}`);
      }

      // Timeout terminates runaway Worker, and next call succeeds cleanly
      await runErrorCase(
        () =>
          pool.invoke({
            extensionId: "pool-test",
            functionName: "spin",
            sha256: "s1",
            wasmBytes: loopWasm,
            codec: "raw",
            payload: new Uint8Array(0),
            effectivePermissions: [],
            limits: { ...limits, timeoutMs: 80 },
          }),
        "WASM_TIMEOUT",
        "infinite loop timeout",
      );
      const postTimeout = await pool.invoke({
        extensionId: "pool-test",
        functionName: "echo",
        sha256: "e1",
        wasmBytes: echoWasm,
        codec: "json",
        payload: textEnc.encode('{"recovered":true}'),
        effectivePermissions: [],
        limits,
      });
      assertEqual(
        textDec.decode(postTimeout.payload),
        '{"recovered":true}',
        "post-timeout recovery",
      );

      // OOM (no declared max), trap, guest error, bad ABI
      await runErrorCase(
        () =>
          pool.invoke({
            extensionId: "pool-test",
            functionName: "oom",
            sha256: "o1",
            wasmBytes: oomWasm,
            codec: "raw",
            payload: new Uint8Array(0),
            effectivePermissions: [],
            limits,
          }),
        "WASM_MEMORY_LIMIT_EXCEEDED",
        "missing memory max",
      );
      await runErrorCase(
        () =>
          pool.invoke({
            extensionId: "pool-test",
            functionName: "trap",
            sha256: "t1",
            wasmBytes: trapWasm,
            codec: "raw",
            payload: new Uint8Array(0),
            effectivePermissions: [],
            limits,
          }),
        "WASM_TRAP",
        "unreachable trap",
      );
      try {
        await pool.invoke({
          extensionId: "pool-test",
          functionName: "guest_err",
          sha256: "g1",
          wasmBytes: guestErrWasm,
          codec: "raw",
          payload: new Uint8Array(0),
          effectivePermissions: [],
          limits,
        });
        throw new Error("expected WASM_GUEST_ERROR");
      } catch (err) {
        const rnx = RnxError.fromUnknown(err);
        assertEqual(rnx.code, "WASM_GUEST_ERROR", "guest error code");
        assertEqual(rnx.details["guestCode"], "GUEST_BOOM", "guestCode detail");
      }
      await runErrorCase(
        () =>
          pool.invoke({
            extensionId: "pool-test",
            functionName: "bad_abi",
            sha256: "b1",
            wasmBytes: badAbiWasm,
            codec: "raw",
            payload: new Uint8Array(0),
            effectivePermissions: [],
            limits,
          }),
        "ABI_UNSUPPORTED_VERSION",
        "bad ABI version",
      );
    } finally {
      pool.dispose();
    }
  });

  await run("all_three_codecs_and_2mib_raw_transfer", async () => {
    const echoLarge = await fetchBytes("/corpus/echo_large.wasm");
    const { encodePayload, decodePayload } = await import("../../src/web/abi.js");
    const pool = new WebWorkerPool({
      workerFactory: makeWorker,
      maxWorkers: 1,
      rnxWasmJsUrl,
      rnxWasmBinaryUrl,
    });
    const limits = {
      maxMemoryPages: 128,
      maxTableElements: 1024,
      fuelLimit: 10_000_000,
      timeoutMs: 5_000,
      maxPayloadBytes: 4 * 1024 * 1024,
      verifyOnLoad: "wasm-only" as const,
    };
    try {
      const jsonObj = { msg: "hola", nums: [1, 2, 3] };
      const jsonOut = await pool.invoke({
        extensionId: "codec",
        functionName: "echo",
        sha256: "el1",
        wasmBytes: echoLarge,
        codec: "json",
        payload: encodePayload("json", jsonObj),
        effectivePermissions: [],
        limits,
      });
      assertEqual(
        JSON.stringify(decodePayload("json", jsonOut.payload)),
        JSON.stringify(jsonObj),
        "json round-trip",
      );

      const mpDoc = { tag: "bin", blob: new Uint8Array([0, 1, 2, 255]) };
      const mpOut = await pool.invoke({
        extensionId: "codec",
        functionName: "echo",
        sha256: "el1",
        wasmBytes: echoLarge,
        codec: "msgpack",
        payload: encodePayload("msgpack", mpDoc),
        effectivePermissions: [],
        limits,
      });
      const decodedMp = decodePayload<{ tag: string; blob: Uint8Array }>("msgpack", mpOut.payload);
      assertEqual(decodedMp.tag, "bin", "msgpack tag");
      assert(bytesEqual(decodedMp.blob, mpDoc.blob), "msgpack binary blob equality");

      const twoMib = new Uint8Array(2 * 1024 * 1024);
      for (let i = 0; i < twoMib.byteLength; i += 1) {
        twoMib[i] = i % 251;
      }
      const expectedTwoMib = twoMib.slice();
      const rawOut = await pool.invoke({
        extensionId: "codec",
        functionName: "echo",
        sha256: "el1",
        wasmBytes: echoLarge,
        codec: "raw",
        payload: twoMib,
        effectivePermissions: [],
        limits,
      });
      assertEqual(twoMib.byteLength, 0, "2 MiB raw input buffer transferred zero-copy");
      assert(bytesEqual(rawOut.payload, expectedTwoMib), "2 MiB raw binary round-trip equality");
    } finally {
      pool.dispose();
    }
  });

  await run("permissions_and_chained_async_host_calls_jspi_and_fallback", async () => {
    const rt = new WebExtensionRuntime({
      appVersion: "1.0.0",
      dbName: `rnx_async_${Date.now()}`,
      workerFactory: makeWorker,
      rnxWasmJsUrl,
      rnxWasmBinaryUrl,
    });
    await rt.init();

    const called: string[] = [];
    const seenContexts: string[] = [];
    rt.registerHostFunction("kv.get", {
      permission: "kv.read",
      codec: "raw",
      isAsync: true,
      handler: async (payload, _codec, context) => {
        called.push("kv.get");
        seenContexts.push(
          `${context.extensionId}|${context.functionName}|${context.hostFunction}|${context.permission ?? ""}`,
        );
        await new Promise((r) => setTimeout(r, 5));
        const key = textDec.decode(payload as Uint8Array);
        return textEnc.encode(`val(${key})`);
      },
    });
    rt.registerHostFunction("kv.transform", {
      permission: "kv.write",
      codec: "raw",
      isAsync: true,
      handler: async (payload, _codec, context) => {
        called.push("kv.transform");
        seenContexts.push(
          `${context.extensionId}|${context.functionName}|${context.hostFunction}|${context.permission ?? ""}`,
        );
        await new Promise((r) => setTimeout(r, 5));
        const value = textDec.decode(payload as Uint8Array);
        return textEnc.encode(value.toUpperCase());
      },
    });

    try {
      const v1 = await fetchBytes("/corpus/valid_v1_signed_a.zip");
      const rec = await rt.installFromBytes(v1, {
        signaturePolicy: { policy: "pinned", trustedPublicKeys: [meta.keyA.publicKey] },
      });

      // Pure function stays on native WASM even with forceFallback=true
      const pureRes = await rt.call<{ ok: boolean }, { ok: boolean }>(
        rec.id,
        "echo",
        { ok: true },
        { codec: "json", forceFallback: true },
      );
      assertEqual(pureRes.engineUsed, "native", "pure function must stay native");
      assertEqual(pureRes.data.ok, true, "pure function output");

      // Chained async host calls on JSPI path (if browser supports JSPI)
      if (hasJspiSupport()) {
        called.length = 0;
        const jspiRes = await rt.call<Uint8Array, Uint8Array>(
          rec.id,
          "chain",
          textEnc.encode("seed"),
          { codec: "raw" },
        );
        assertEqual(jspiRes.engineUsed, "native-jspi", "JSPI engine used");
        assertEqual(textDec.decode(jspiRes.data), "VAL(SEED)", "JSPI chained output");
        assertEqual(called.join(","), "kv.get,kv.transform", "JSPI host call sequence");
      }

      // Chained async host calls on resumable wasmi fallback path
      called.length = 0;
      seenContexts.length = 0;
      const fallbackRes = await rt.call<Uint8Array, Uint8Array>(
        rec.id,
        "chain",
        textEnc.encode("seed"),
        { codec: "raw", forceFallback: true },
      );
      assertEqual(fallbackRes.engineUsed, "wasmi-fallback", "fallback engine used");
      assertEqual(textDec.decode(fallbackRes.data), "VAL(SEED)", "fallback chained output");
      assertEqual(called.join(","), "kv.get,kv.transform", "fallback host call sequence");
      assertEqual(
        seenContexts.join(";"),
        `${rec.id}|chain|kv.get|kv.read;${rec.id}|chain|kv.transform|kv.write`,
        "HostCallContext verified on Web",
      );

      // Dynamic permission denial blocks kv.transform without invoking handler
      called.length = 0;
      rt.setPermissionChecker((req) => req.hostFunction !== "kv.transform");
      try {
        await rt.call<Uint8Array, Uint8Array>(rec.id, "chain", textEnc.encode("seed"), {
          codec: "raw",
          forceFallback: true,
        });
        throw new Error("expected dynamic PERMISSION_DENIED");
      } catch (err) {
        const rnx = RnxError.fromUnknown(err);
        assertEqual(rnx.code, "WASM_GUEST_ERROR", "denied guest error wrapper");
        assertEqual(rnx.details["guestCode"], "PERMISSION_DENIED", "denied guestCode");
        assertEqual(called.join(","), "kv.get", "kv.transform must not execute when denied");
      }

      // Static permission denial on unauthorized import
      rt.setPermissionChecker(undefined);
      const chainBytes = await fetchBytes("/corpus/host_chain.wasm");
      await runErrorCase(
        () =>
          rt.workerPool.invoke({
            extensionId: "static-deny",
            functionName: "chain",
            sha256: "sd1",
            wasmBytes: chainBytes,
            codec: "raw",
            payload: textEnc.encode("x"),
            effectivePermissions: ["kv.read"],
            limits: {
              maxMemoryPages: 64,
              maxTableElements: 256,
              fuelLimit: 10_000_000,
              timeoutMs: 5_000,
              maxPayloadBytes: 1024 * 1024,
              verifyOnLoad: "wasm-only",
            },
          }),
        "PERMISSION_DENIED",
        "static unauthorized import",
      );
    } finally {
      rt.dispose();
    }
  });

  return results;
}

(globalThis as unknown as { runRnxWebTests: () => Promise<TestResult[]> }).runRnxWebTests =
  runAllTests;
