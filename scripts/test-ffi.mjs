import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const ROOT = path.resolve(import.meta.dirname, "..");
const SRC_HEADER = path.join(ROOT, "crates/rnx-ffi/include/rnx_ffi.h");
const PKG_HEADER = path.join(ROOT, "packages/react-native-extended/cpp/include/rnx_ffi.h");
const STATIC_LIB = path.join(ROOT, "target/debug/librnx_ffi.a");

function main() {
  const srcBytes = fs.readFileSync(SRC_HEADER);
  const pkgBytes = fs.readFileSync(PKG_HEADER);
  if (!srcBytes.equals(pkgBytes)) {
    throw new Error(
      "Header drift detected: packages/react-native-extended/cpp/include/rnx_ffi.h differs from crates/rnx-ffi/include/rnx_ffi.h",
    );
  }

  execFileSync("cargo", ["build", "-p", "rnx-ffi"], { cwd: ROOT, stdio: "inherit" });

  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "rnx-ffi-verify-"));
  try {
    execFileSync(
      "cargo",
      ["run", "-p", "rnx-test-utils", "--example", "export_corpus", "--", tmpDir],
      {
        cwd: ROOT,
        stdio: "inherit",
      },
    );

    const cBin = path.join(tmpDir, "c_ffi_host");
    execFileSync(
      "cc",
      [
        "-std=c11",
        "-Wall",
        "-Wextra",
        "-Werror",
        "-Icrates/rnx-ffi/include",
        "crates/rnx-ffi/tests/c_ffi_host.c",
        STATIC_LIB,
        "-lpthread",
        "-ldl",
        "-lm",
        "-o",
        cBin,
      ],
      { cwd: ROOT, stdio: "inherit" },
    );
    execFileSync(cBin, [tmpDir], { cwd: ROOT, stdio: "inherit" });

    const cppBin = path.join(tmpDir, "bridge_test");
    execFileSync(
      "c++",
      [
        "-std=c++20",
        "-Wall",
        "-Wextra",
        "-Werror",
        "-Ipackages/react-native-extended/cpp",
        "packages/react-native-extended/cpp/RnxExtendedBridge.cpp",
        "packages/react-native-extended/cpp/RnxExtendedTurboModule.cpp",
        "packages/react-native-extended/cpp/tests/bridge_test.cpp",
        STATIC_LIB,
        "-lpthread",
        "-ldl",
        "-lm",
        "-o",
        cppBin,
      ],
      { cwd: ROOT, stdio: "inherit" },
    );
    execFileSync(cppBin, [tmpDir], { cwd: ROOT, stdio: "inherit" });
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }

  console.log("FFI verification suite PASS.");
}

main();
