import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const ROOT = path.resolve(import.meta.dirname, "..");

function assertExists(relPath, hint = "") {
  const full = path.join(ROOT, relPath);
  if (!fs.existsSync(full)) {
    throw new Error(`Missing required artifact '${relPath}'. ${hint}`.trim());
  }
}

function packAndInspect(pkgDir, tmpDir, requiredEntries, forbiddenEntries) {
  const absPkg = path.join(ROOT, pkgDir);
  execFileSync("pnpm", ["pack", "--pack-destination", tmpDir], {
    cwd: absPkg,
    stdio: "inherit",
  });

  const pkgJson = JSON.parse(fs.readFileSync(path.join(absPkg, "package.json"), "utf8"));
  const safeName = pkgJson.name.replace(/^@/, "").replaceAll("/", "-");
  const tarball = path.join(tmpDir, `${safeName}-${pkgJson.version}.tgz`);
  if (!fs.existsSync(tarball)) {
    throw new Error(`Expected tarball not found: ${tarball}`);
  }

  const listing = execFileSync("tar", ["-tzf", tarball], { encoding: "utf8" })
    .split(/\r?\n/)
    .filter(Boolean);

  for (const needle of requiredEntries) {
    if (!listing.some((line) => line.includes(needle))) {
      throw new Error(`Tarball ${path.basename(tarball)} is missing '${needle}'`);
    }
  }
  for (const forbidden of forbiddenEntries) {
    if (listing.some((line) => line.includes(forbidden))) {
      throw new Error(`Tarball ${path.basename(tarball)} unexpectedly contains '${forbidden}'`);
    }
  }

  const packedPkgJson = execFileSync("tar", ["-xOzf", tarball, "package/package.json"], {
    encoding: "utf8",
  });
  if (packedPkgJson.includes('"workspace:')) {
    throw new Error(`Tarball ${path.basename(tarball)} contains unresolved workspace: protocol`);
  }

  console.log(`Verified ${path.basename(tarball)} (${listing.length} entries).`);
}

function main() {
  execFileSync("pnpm", ["build"], { cwd: ROOT, stdio: "inherit" });

  assertExists("packages/react-native-extended/dist/index.js", "Run pnpm build first.");
  assertExists("packages/react-native-extended/dist/index.d.ts", "Run pnpm build first.");
  assertExists("packages/react-native-extended/wasm/rnx_wasm.js", "Run pnpm wasm:build first.");
  assertExists(
    "packages/react-native-extended/wasm/rnx_wasm_bg.wasm",
    "Run pnpm wasm:build first.",
  );
  assertExists("packages/cli/dist/cli.js", "Run pnpm build first.");

  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "rnx-publish-check-"));
  try {
    packAndInspect(
      "packages/react-native-extended",
      tmpDir,
      [
        "package/dist/index.js",
        "package/dist/index.d.ts",
        "package/dist/web/worker/entry.js",
        "package/wasm/rnx_wasm.js",
        "package/wasm/rnx_wasm_bg.wasm",
        "package/cpp/RnxExtendedBridge.cpp",
        "package/cpp/include/rnx_ffi.h",
        "package/android/build.gradle",
        "package/react-native-extended.podspec",
        "package/react-native.config.js",
        "package/README.md",
        "package/LICENSE",
      ],
      ["package/cpp/tests/"],
    );

    packAndInspect(
      "packages/cli",
      tmpDir,
      [
        "package/bin/rnx.mjs",
        "package/dist/cli.js",
        "package/dist/index.d.ts",
        "package/README.md",
        "package/LICENSE",
      ],
      [],
    );
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }

  execFileSync("cargo", ["package", "--allow-dirty", "-p", "rnx-core"], {
    cwd: ROOT,
    stdio: "inherit",
  });
  // rnx-ffi and rnx-wasm depend on rnx-core 0.1.0 (not published to crates.io yet),
  // so verify their package manifests and included file lists locally without index resolution.
  for (const crate of ["rnx-ffi", "rnx-wasm"]) {
    const out = execFileSync("cargo", ["package", "--list", "--allow-dirty", "-p", crate], {
      cwd: ROOT,
      encoding: "utf8",
    });
    const count = out.split(/\r?\n/).filter(Boolean).length;
    console.log(`Verified cargo package manifest/file list for ${crate} (${count} files).`);
  }

  console.log("All npm and crates.io publish checks passed.");
}

main();
