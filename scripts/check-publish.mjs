import { execFileSync } from "node:child_process";
import fs from "node:fs";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";

const ROOT = path.resolve(import.meta.dirname, "..");
const REQUIRE_NATIVE =
  process.argv.includes("--require-native") || process.env.RNX_REQUIRE_NATIVE === "1";

const NATIVE_REQUIRED_PATHS = [
  "packages/react-native-extended/android/src/main/jniLibs/arm64-v8a/librnx_ffi.a",
  "packages/react-native-extended/android/src/main/jniLibs/armeabi-v7a/librnx_ffi.a",
  "packages/react-native-extended/android/src/main/jniLibs/x86_64/librnx_ffi.a",
  "packages/react-native-extended/ios/Frameworks/RnxFfi.xcframework/Info.plist",
  "packages/react-native-extended/ios/Frameworks/RnxFfi.xcframework/ios-arm64/librnx_ffi.a",
  "packages/react-native-extended/ios/Frameworks/RnxFfi.xcframework/ios-arm64_x86_64-simulator/librnx_ffi.a",
];

function assertExists(relPath, hint = "") {
  const full = path.join(ROOT, relPath);
  if (!fs.existsSync(full)) {
    throw new Error(`Missing required artifact '${relPath}'. ${hint}`.trim());
  }
}

function collectDtsFiles(dir) {
  const out = [];
  if (!fs.existsSync(dir)) {
    return out;
  }
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...collectDtsFiles(full));
    } else if (full.endsWith(".d.ts")) {
      out.push(full);
    }
  }
  return out;
}

function assertCleanDtsImports(distDir) {
  const badSpecifierRe = /(?:from|import)\s*\(?\s*["'][^"']+\.ts["']/;
  for (const dtsFile of collectDtsFiles(distDir)) {
    const text = fs.readFileSync(dtsFile, "utf8");
    if (badSpecifierRe.test(text)) {
      throw new Error(
        `Declaration file '${path.relative(ROOT, dtsFile)}' contains a .ts import/export extension.`,
      );
    }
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

  assertExists("packages/react-native-extended/dist/esm/index.js", "Run pnpm build first.");
  assertExists("packages/react-native-extended/dist/esm/index.rn.js", "Run pnpm build first.");
  assertExists("packages/react-native-extended/dist/esm/index.d.ts", "Run pnpm build first.");
  assertExists(
    "packages/react-native-extended/dist/esm/native/index.rn.js",
    "Run pnpm build first.",
  );
  assertExists(
    "packages/react-native-extended/dist/esm/native/rnLookup.js",
    "Run pnpm build first.",
  );
  assertExists("packages/react-native-extended/dist/esm/package.json", "Run pnpm build first.");
  assertExists("packages/react-native-extended/dist/cjs/index.js", "Run pnpm build first.");
  assertExists("packages/react-native-extended/dist/cjs/index.d.ts", "Run pnpm build first.");
  assertExists("packages/react-native-extended/wasm/package.json", "Run pnpm wasm:build first.");
  assertExists("packages/react-native-extended/wasm/rnx_wasm.js", "Run pnpm wasm:build first.");
  assertExists(
    "packages/react-native-extended/wasm/rnx_wasm_bg.wasm",
    "Run pnpm wasm:build first.",
  );
  assertExists("packages/cli/dist/cli.js", "Run pnpm build first.");

  if (REQUIRE_NATIVE) {
    for (const rel of NATIVE_REQUIRED_PATHS) {
      assertExists(
        rel,
        "Build Android/iOS prebuilt Rust libraries before publishing with --require-native.",
      );
    }
  }

  // Hygiene assertions: no .ts extensions in .d.ts, no `export * as` in ESM entry, CJS loads cleanly.
  assertCleanDtsImports(path.join(ROOT, "packages/react-native-extended/dist"));
  assertCleanDtsImports(path.join(ROOT, "packages/cli/dist"));

  const esmEntry = fs.readFileSync(
    path.join(ROOT, "packages/react-native-extended/dist/esm/index.js"),
    "utf8",
  );
  if (esmEntry.includes("export * as")) {
    throw new Error("dist/esm/index.js must not use `export * as` syntax.");
  }
  if (esmEntry.includes("./web/")) {
    throw new Error("dist/esm/index.js must not re-export or import from `./web/`.");
  }
  const esmRnEntry = fs.readFileSync(
    path.join(ROOT, "packages/react-native-extended/dist/esm/index.rn.js"),
    "utf8",
  );
  if (esmRnEntry.includes("./web/")) {
    throw new Error("dist/esm/index.rn.js must not re-export or import from `./web/`.");
  }

  const require = createRequire(import.meta.url);
  const cjsPkg = require(path.join(ROOT, "packages/react-native-extended/dist/cjs/index.js"));
  if (typeof cjsPkg.ExtensionManager !== "function") {
    throw new Error("Failed loading ExtensionManager from dist/cjs/index.js");
  }
  if ("web" in cjsPkg) {
    throw new Error("dist/cjs/index.js must not re-export `web`.");
  }
  const cjsWebPkg = require(
    path.join(ROOT, "packages/react-native-extended/dist/cjs/web/index.js"),
  );
  if (typeof cjsWebPkg.WebExtensionRuntime !== "function") {
    throw new Error("Failed loading WebExtensionRuntime from dist/cjs/web/index.js");
  }

  const rnxRequiredEntries = [
    "package/dist/esm/index.js",
    "package/dist/esm/index.rn.js",
    "package/dist/esm/index.d.ts",
    "package/dist/esm/native/index.rn.js",
    "package/dist/esm/native/rnLookup.js",
    "package/dist/esm/package.json",
    "package/dist/esm/web/worker/entry.js",
    "package/dist/cjs/index.js",
    "package/dist/cjs/index.d.ts",
    "package/wasm/package.json",
    "package/wasm/rnx_wasm.js",
    "package/wasm/rnx_wasm_bg.wasm",
    "package/cpp/RnxExtendedBridge.cpp",
    "package/cpp/RnxExtendedSpec.h",
    "package/cpp/include/rnx_ffi.h",
    "package/android/build.gradle",
    "package/android/src/main/java/com/rnxextended/RnxExtendedInitProvider.java",
    "package/react-native-extended.podspec",
    "package/react-native.config.js",
    "package/README.md",
    "package/LICENSE",
  ];
  if (REQUIRE_NATIVE) {
    for (const rel of NATIVE_REQUIRED_PATHS) {
      rnxRequiredEntries.push(rel.replace(/^packages\/react-native-extended\//, "package/"));
    }
  }

  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "rnx-publish-check-"));
  try {
    packAndInspect("packages/react-native-extended", tmpDir, rnxRequiredEntries, [
      "package/cpp/tests/",
    ]);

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
  for (const crate of ["rnx-ffi", "rnx-wasm"]) {
    const out = execFileSync("cargo", ["package", "--list", "--allow-dirty", "-p", crate], {
      cwd: ROOT,
      encoding: "utf8",
    });
    const count = out.split(/\r?\n/).filter(Boolean).length;
    console.log(`Verified cargo package manifest/file list for ${crate} (${count} files).`);
  }

  console.log(
    REQUIRE_NATIVE
      ? "All npm (including native prebuilts) and crates.io publish checks passed."
      : "All npm and crates.io publish checks passed (native prebuilt check skipped; pass --require-native in release CI).",
  );
}

main();
