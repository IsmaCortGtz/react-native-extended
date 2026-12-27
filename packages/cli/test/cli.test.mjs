import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";

import { runCli } from "../dist/cli.js";
import { buildDeterministicZip, readAndValidateZip } from "../dist/zip.js";
import initRnxWasm, {
  ResumableWasmRuntime,
  validateExtensionZip,
} from "../../../crates/rnx-wasm/pkg/rnx_wasm.js";

const CLI_BIN = path.resolve(import.meta.dirname, "../bin/rnx.mjs");
const RNX_WASM_BINARY = path.resolve(
  import.meta.dirname,
  "../../../crates/rnx-wasm/pkg/rnx_wasm_bg.wasm",
);

async function ensureRnxWasmReady() {
  const bytes = fs.readFileSync(RNX_WASM_BINARY);
  await initRnxWasm({ module_or_path: bytes });
}

test("CLI init -> keygen -> pack -> sign -> verify works for rust and assemblyscript and passes rnx-core validation + execution", async () => {
  await ensureRnxWasmReady();
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "rnx-cli-test-"));

  try {
    for (const template of ["rust", "assemblyscript"]) {
      const extDir = path.join(root, `ext-${template}`);
      const keyPath = path.join(root, `key-${template}.json`);
      const otherKeyPath = path.join(root, `other-${template}.json`);
      const unsignedZip = path.join(root, `unsigned-${template}.zip`);
      const signedZip = path.join(root, `signed-${template}.zip`);
      const extId = `com.example.${template}`;

      assert.equal(
        await runCli([
          "init",
          extDir,
          "--id",
          extId,
          "--template",
          template,
          "--name",
          `Sample ${template}`,
          "--version",
          "1.0.0",
          "--author",
          "CLI Tester",
        ]),
        0,
      );

      assert.equal(await runCli(["keygen", "--out", keyPath]), 0);
      assert.equal(await runCli(["keygen", "--out", otherKeyPath]), 0);
      const keyJson = JSON.parse(fs.readFileSync(keyPath, "utf8"));
      const otherKeyJson = JSON.parse(fs.readFileSync(otherKeyPath, "utf8"));

      assert.equal(await runCli(["pack", "--dir", extDir, "--out", unsignedZip]), 0);

      // Executable bin smoke check for sign + verify.
      execFileSync(
        process.execPath,
        [CLI_BIN, "sign", "--zip", unsignedZip, "--key", keyPath, "--out", signedZip],
        { stdio: "pipe" },
      );
      execFileSync(
        process.execPath,
        [
          CLI_BIN,
          "verify",
          "--zip",
          signedZip,
          "--app-version",
          "1.0.0",
          "--policy",
          "pinned",
          "--trusted-key",
          keyJson.publicKey,
        ],
        { stdio: "pipe" },
      );

      // Rejects untrusted key under pinned policy.
      assert.equal(
        await runCli([
          "verify",
          "--zip",
          signedZip,
          "--app-version",
          "1.0.0",
          "--policy",
          "pinned",
          "--trusted-key",
          otherKeyJson.publicKey,
        ]),
        1,
      );

      // Real rnx-core (rnx-wasm) validation parity & pinned Ed25519 verification!
      const signedBytes = new Uint8Array(fs.readFileSync(signedZip));
      const validated = validateExtensionZip(
        signedBytes,
        JSON.stringify({
          appVersion: "1.0.0",
          signaturePolicy: { policy: "pinned", trustedPublicKeys: [keyJson.publicKey] },
        }),
      );
      const summary = JSON.parse(validated.summaryJson);
      assert.equal(summary.manifest.id, extId);
      assert.equal(summary.signature.status, "verified");
      assert.equal(summary.signature.fingerprint, keyJson.fingerprint);

      // Execute packed echo.wasm via rnx-core ResumableWasmRuntime.
      const echoEntry = validated.files.find((entry) => entry.path === "wasm/echo.wasm");
      assert.ok(echoEntry);
      const rt = new ResumableWasmRuntime();
      const key = JSON.stringify({
        extensionId: extId,
        functionName: "echo",
        sha256: summary.manifest.functions[0].sha256,
      });
      rt.compileModule(key, echoEntry.bytes);
      const input = new TextEncoder().encode(JSON.stringify({ hello: template }));
      const step = rt.startInvocation(
        key,
        JSON.stringify({
          extensionId: extId,
          effectivePermissions: [],
          codec: "json",
          requireDeclaredMemoryMax: true,
        }),
        input,
      );
      assert.equal(step.isFinished(), true);
      assert.deepEqual(JSON.parse(new TextDecoder().decode(step.takeOutputPayload())), {
        hello: template,
      });
      step.free();
      rt.free();

      // Tampering an asset fails CLI verify.
      const tamperedZip = path.join(root, `tampered-${template}.zip`);
      const map = readAndValidateZip(signedBytes);
      map.set("assets/hello.txt", new TextEncoder().encode("tampered"));
      fs.writeFileSync(
        tamperedZip,
        buildDeterministicZip(Array.from(map.entries(), ([p, data]) => ({ path: p, data }))),
      );
      assert.equal(await runCli(["verify", "--zip", tamperedZip, "--app-version", "1.0.0"]), 1);
    }
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});
