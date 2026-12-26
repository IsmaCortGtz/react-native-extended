import { spawnSync } from "node:child_process";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const rootDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const wasmPath = resolve(rootDir, "target/wasm32-unknown-unknown/release/rnx_wasm.wasm");
const outDir = resolve(rootDir, "crates/rnx-wasm/pkg");

function run(cmd, args) {
  const result = spawnSync(cmd, args, { cwd: rootDir, stdio: "inherit" });
  if (result.status !== 0) {
    process.exit(result.status ?? 1);
  }
}

run("cargo", ["build", "-p", "rnx-wasm", "--target", "wasm32-unknown-unknown", "--release"]);
run("wasm-bindgen", ["--target", "web", "--out-dir", outDir, wasmPath]);
console.log(`Built rnx-wasm package in ${outDir}`);
