import { spawnSync } from "node:child_process";
import fs from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const rootDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const wasmPath = resolve(rootDir, "target/wasm32-unknown-unknown/release/rnx_wasm.wasm");
const outDir = resolve(rootDir, "crates/rnx-wasm/pkg");
const pkgWasmDir = resolve(rootDir, "packages/react-native-extended/wasm");
const WASM_ARTIFACTS = [
  "rnx_wasm.js",
  "rnx_wasm.d.ts",
  "rnx_wasm_bg.wasm",
  "rnx_wasm_bg.wasm.d.ts",
];

function run(cmd, args) {
  const result = spawnSync(cmd, args, { cwd: rootDir, stdio: "inherit" });
  if (result.status !== 0) {
    process.exit(result.status ?? 1);
  }
}

run("cargo", [
  "build",
  "-p",
  "rnx-wasm",
  "--target",
  "wasm32-unknown-unknown",
  "--release",
  "--config",
  'profile.release.strip="none"',
]);
run("wasm-bindgen", ["--target", "web", "--out-dir", outDir, wasmPath]);

fs.mkdirSync(pkgWasmDir, { recursive: true });
for (const file of WASM_ARTIFACTS) {
  fs.copyFileSync(resolve(outDir, file), resolve(pkgWasmDir, file));
}
fs.writeFileSync(
  resolve(pkgWasmDir, "package.json"),
  JSON.stringify({ type: "module" }, null, 2) + "\n",
);

console.log(`Built rnx-wasm package in ${outDir} and synced to ${pkgWasmDir}`);
