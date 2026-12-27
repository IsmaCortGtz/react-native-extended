import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { pathToFileURL, fileURLToPath } from "node:url";

const rootDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const pkgDir = resolve(rootDir, "crates/rnx-wasm/pkg");
const corpusDir = mkdtempSync(join(tmpdir(), "rnx-wasm-smoke-"));

try {
  const exp = spawnSync(
    "cargo",
    ["run", "-p", "rnx-test-utils", "--example", "export_corpus", "--", corpusDir],
    { cwd: rootDir, stdio: "inherit" },
  );
  if (exp.status !== 0) {
    throw new Error("Failed to export fixture corpus");
  }

  const wasmMod = await import(pathToFileURL(join(pkgDir, "rnx_wasm.js")).href);
  const wasmBytes = readFileSync(join(pkgDir, "rnx_wasm_bg.wasm"));
  await wasmMod.default({ module_or_path: wasmBytes });

  const expectedVersion = JSON.parse(
    readFileSync(resolve(rootDir, "packages/react-native-extended/package.json"), "utf8"),
  ).version;
  assert.equal(wasmMod.coreVersion(), expectedVersion);

  // Validate valid signed package
  const validZip = readFileSync(join(corpusDir, "valid_v1_signed_a.zip"));
  const meta = JSON.parse(readFileSync(join(corpusDir, "meta.json"), "utf8"));
  const result = wasmMod.validateExtensionZip(
    validZip,
    JSON.stringify({
      appVersion: "1.0.0",
      signaturePolicy: { policy: "pinned", trustedPublicKeys: [meta.keyA.publicKey] },
    }),
  );
  const summary = JSON.parse(result.summaryJson);
  assert.equal(summary.manifest.id, "com.example.demo");
  assert.equal(summary.signature.status, "verified");
  assert.equal(result.files.length, 5);

  // Reject zip slip
  const slipZip = readFileSync(join(corpusDir, "zip_slip.zip"));
  assert.throws(
    () => wasmMod.validateExtensionZip(slipZip, JSON.stringify({ appVersion: "1.0.0" })),
    (err) => JSON.parse(String(err)).code === "ZIP_SLIP_PATH_REJECTED",
  );

  // Reject zip bomb
  const bombZip = readFileSync(join(corpusDir, "zip_bomb.zip"));
  assert.throws(
    () =>
      wasmMod.validateExtensionZip(
        bombZip,
        JSON.stringify({
          appVersion: "1.0.0",
          limits: {
            maxZipSize: 50 * 1024 * 1024,
            maxFileSize: 20 * 1024 * 1024,
            maxTotalUncompressedSize: 100 * 1024 * 1024,
            maxEntries: 512,
            maxCompressionRatio: 10,
            minBytesForRatioCheck: 32 * 1024,
            maxManifestSize: 256 * 1024,
            maxSignatureSize: 4 * 1024,
            maxPathLength: 256,
          },
        }),
      ),
    (err) => JSON.parse(String(err)).code === "ZIP_COMPRESSION_RATIO_EXCEEDED",
  );

  // Smoke-test ResumableWasmRuntime on echo + chained host calls
  const rt = new wasmMod.ResumableWasmRuntime();
  rt.registerHostFunction(
    JSON.stringify({ name: "kv.get", requiredPermission: "kv.read", isAsync: true }),
  );
  rt.registerHostFunction(
    JSON.stringify({ name: "kv.transform", requiredPermission: "kv.write", isAsync: true }),
  );

  const echoKey = JSON.stringify({ extensionId: "demo", functionName: "echo", sha256: "e1" });
  rt.compileModule(echoKey, readFileSync(join(corpusDir, "echo.wasm")));
  const echoStep = rt.startInvocation(
    echoKey,
    JSON.stringify({ extensionId: "demo", codec: "json" }),
    new TextEncoder().encode('{"ok":true}'),
  );
  assert.equal(echoStep.isFinished(), true);
  assert.equal(new TextDecoder().decode(echoStep.takeOutputPayload()), '{"ok":true}');

  const chainKey = JSON.stringify({ extensionId: "demo", functionName: "chain", sha256: "c1" });
  rt.compileModule(chainKey, readFileSync(join(corpusDir, "host_chain.wasm")));
  const chainStep = rt.startInvocation(
    chainKey,
    JSON.stringify({
      extensionId: "demo",
      effectivePermissions: ["kv.read", "kv.write"],
      codec: "raw",
    }),
    new TextEncoder().encode("key"),
  );
  assert.equal(chainStep.isFinished(), false);
  assert.equal(JSON.parse(chainStep.hostCallMetaJson()).hostFunction, "kv.get");
  assert.equal(new TextDecoder().decode(chainStep.takeHostCallPayload()), "key");

  chainStep.resumeOk("raw", new TextEncoder().encode("val"));
  assert.equal(chainStep.isFinished(), false);
  assert.equal(JSON.parse(chainStep.hostCallMetaJson()).hostFunction, "kv.transform");
  assert.equal(new TextDecoder().decode(chainStep.takeHostCallPayload()), "val");

  chainStep.resumeOk("raw", new TextEncoder().encode("VAL!"));
  assert.equal(chainStep.isFinished(), true);
  assert.equal(new TextDecoder().decode(chainStep.takeOutputPayload()), "VAL!");

  console.log("rnx-wasm Node.js smoke tests passed");
} finally {
  rmSync(corpusDir, { recursive: true, force: true });
}
