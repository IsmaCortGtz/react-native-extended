import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const ROOT = path.resolve(import.meta.dirname, "..");
const SOURCE_HEADER = path.join(ROOT, "crates/rnx-ffi/include/rnx_ffi.h");
const DEST_HEADER = path.join(ROOT, "packages/react-native-extended/cpp/include/rnx_ffi.h");
const JNI_LIBS_ROOT = path.join(ROOT, "packages/react-native-extended/android/src/main/jniLibs");

const ABI_TARGETS = {
  "arm64-v8a": {
    rustTarget: "aarch64-linux-android",
    clangPrefix: "aarch64-linux-android",
    linkerEnv: "CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER",
    arEnv: "CARGO_TARGET_AARCH64_LINUX_ANDROID_AR",
    ccEnv: "CC_aarch64_linux_android",
    arCcEnv: "AR_aarch64_linux_android",
  },
  "armeabi-v7a": {
    rustTarget: "armv7-linux-androideabi",
    clangPrefix: "armv7a-linux-androideabi",
    linkerEnv: "CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER",
    arEnv: "CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_AR",
    ccEnv: "CC_armv7_linux_androideabi",
    arCcEnv: "AR_armv7_linux_androideabi",
  },
  x86_64: {
    rustTarget: "x86_64-linux-android",
    clangPrefix: "x86_64-linux-android",
    linkerEnv: "CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER",
    arEnv: "CARGO_TARGET_X86_64_LINUX_ANDROID_AR",
    ccEnv: "CC_x86_64_linux_android",
    arCcEnv: "AR_x86_64_linux_android",
  },
};

function parseArgs(argv) {
  let abis = Object.keys(ABI_TARGETS);
  let profile = "release";
  let api = "24";
  let dryRun = false;

  for (const arg of argv) {
    if (arg.startsWith("--abis=")) {
      abis = arg
        .slice("--abis=".length)
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean);
    } else if (arg.startsWith("--profile=")) {
      profile = arg.slice("--profile=".length);
    } else if (arg.startsWith("--api=")) {
      api = arg.slice("--api=".length);
    } else if (arg === "--dry-run") {
      dryRun = true;
    } else {
      throw new Error(`Unknown flag: ${arg}`);
    }
  }

  if (profile !== "release" && profile !== "debug") {
    throw new Error(`Invalid --profile=${profile} (expected release or debug)`);
  }
  for (const abi of abis) {
    if (!ABI_TARGETS[abi]) {
      throw new Error(`Unsupported Android ABI: ${abi}`);
    }
  }
  return { abis, profile, api, dryRun };
}

function detectNdk() {
  const direct = process.env.ANDROID_NDK_HOME || process.env.ANDROID_NDK_ROOT;
  if (direct && fs.existsSync(direct)) {
    return direct;
  }
  const sdk = process.env.ANDROID_HOME || process.env.ANDROID_SDK_ROOT;
  if (!sdk) {
    return null;
  }
  const ndkRoot = path.join(sdk, "ndk");
  if (!fs.existsSync(ndkRoot)) {
    return null;
  }
  const versions = fs
    .readdirSync(ndkRoot)
    .filter((entry) => fs.statSync(path.join(ndkRoot, entry)).isDirectory())
    .toSorted((a, b) => a.localeCompare(b, undefined, { numeric: true }));
  return versions.length > 0 ? path.join(ndkRoot, versions.at(-1)) : null;
}

function hostTag() {
  if (process.platform === "darwin") {
    return "darwin-x86_64";
  }
  if (process.platform === "win32") {
    return "windows-x86_64";
  }
  return os.arch() === "arm64" ? "linux-aarch64" : "linux-x86_64";
}

function main() {
  const { abis, profile, api, dryRun } = parseArgs(process.argv.slice(2));
  const ndk = detectNdk();
  if (!ndk) {
    throw new Error(
      "Android NDK not found. Set ANDROID_NDK_HOME or install an NDK under ANDROID_HOME/ndk/.",
    );
  }

  const binDir = path.join(ndk, "toolchains", "llvm", "prebuilt", hostTag(), "bin");
  if (!fs.existsSync(binDir)) {
    throw new Error(`Android NDK LLVM bin directory not found: ${binDir}`);
  }
  const arBin = path.join(binDir, process.platform === "win32" ? "llvm-ar.exe" : "llvm-ar");
  if (!fs.existsSync(arBin)) {
    throw new Error(`llvm-ar not found at ${arBin}`);
  }

  const installedTargets = new Set(
    execFileSync("rustup", ["target", "list", "--installed"], { encoding: "utf8" })
      .split(/\r?\n/)
      .map((s) => s.trim())
      .filter(Boolean),
  );

  console.log(`Android NDK: ${ndk}`);
  console.log(`Profile: ${profile}, API level: ${api}, Dry run: ${dryRun}`);

  if (!dryRun) {
    fs.mkdirSync(path.dirname(DEST_HEADER), { recursive: true });
    fs.copyFileSync(SOURCE_HEADER, DEST_HEADER);
  }

  for (const abi of abis) {
    const spec = ABI_TARGETS[abi];
    const clangExt = process.platform === "win32" ? ".cmd" : "";
    const clangBin = path.join(binDir, `${spec.clangPrefix}${api}-clang${clangExt}`);
    if (!fs.existsSync(clangBin)) {
      throw new Error(`Missing NDK clang compiler for ${abi}: ${clangBin}`);
    }

    const args = ["build", "-p", "rnx-ffi", "--target", spec.rustTarget];
    if (profile === "release") {
      args.push("--release");
    }
    const builtLib = path.join(ROOT, "target", spec.rustTarget, profile, "librnx_ffi.a");
    const destLib = path.join(JNI_LIBS_ROOT, abi, "librnx_ffi.a");

    const hasTarget = installedTargets.has(spec.rustTarget);
    console.log(
      `[${abi}] target=${spec.rustTarget} installed=${hasTarget} clang=${clangBin} -> ${path.relative(ROOT, destLib)}`,
    );

    if (dryRun) {
      console.log(`  cmd: cargo ${args.join(" ")}`);
      continue;
    }
    if (!hasTarget) {
      throw new Error(
        `Rust target '${spec.rustTarget}' is not installed. Run: rustup target add ${spec.rustTarget}`,
      );
    }

    const pageSizeFlag = "-C link-arg=-Wl,-z,max-page-size=16384";
    const rustFlags = process.env.RUSTFLAGS
      ? `${process.env.RUSTFLAGS} ${pageSizeFlag}`
      : pageSizeFlag;

    execFileSync("cargo", args, {
      cwd: ROOT,
      stdio: "inherit",
      env: {
        ...process.env,
        RUSTFLAGS: rustFlags,
        [spec.linkerEnv]: clangBin,
        [spec.arEnv]: arBin,
        [spec.ccEnv]: clangBin,
        [spec.arCcEnv]: arBin,
      },
    });
    fs.mkdirSync(path.dirname(destLib), { recursive: true });
    fs.copyFileSync(builtLib, destLib);
  }

  console.log(dryRun ? "Android dry-run check OK." : "Android build complete.");
}

main();
