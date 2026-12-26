import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

const ROOT = path.resolve(import.meta.dirname, "..");
const SOURCE_HEADER = path.join(ROOT, "crates/rnx-ffi/include/rnx_ffi.h");
const DEST_HEADER = path.join(ROOT, "packages/react-native-extended/cpp/include/rnx_ffi.h");
const OUT_XCFRAMEWORK = path.join(
  ROOT,
  "packages/react-native-extended/ios/Frameworks/RnxFfi.xcframework",
);

const IOS_TARGETS = ["aarch64-apple-ios", "aarch64-apple-ios-sim", "x86_64-apple-ios"];

function parseArgs(argv) {
  let profile = "release";
  let dryRun = false;
  for (const arg of argv) {
    if (arg.startsWith("--profile=")) {
      profile = arg.slice("--profile=".length);
    } else if (arg === "--dry-run") {
      dryRun = true;
    } else {
      throw new Error(`Unknown flag: ${arg}`);
    }
  }
  if (profile !== "release" && profile !== "debug") {
    throw new Error(`Invalid --profile=${profile} (expected release or debug)`);
  }
  return { profile, dryRun };
}

function main() {
  const { profile, dryRun } = parseArgs(process.argv.slice(2));
  console.log(`iOS XCFramework plan — profile: ${profile}, dryRun: ${dryRun}`);
  console.log(`Targets: ${IOS_TARGETS.join(", ")}`);
  console.log(`Output: ${path.relative(ROOT, OUT_XCFRAMEWORK)}`);

  if (dryRun) {
    for (const target of IOS_TARGETS) {
      const releaseFlag = profile === "release" ? " --release" : "";
      console.log(`  cmd: cargo build -p rnx-ffi --target ${target}${releaseFlag}`);
    }
    console.log(
      "  cmd: lipo -create <sim-arm64> <sim-x86_64> -output <stage>/ios-sim/librnx_ffi.a",
    );
    console.log(
      `  cmd: xcodebuild -create-xcframework -library <device> -headers <headers> -library <sim-fat> -headers <headers> -output ${path.relative(ROOT, OUT_XCFRAMEWORK)}`,
    );
    console.log("iOS dry-run check OK.");
    return;
  }

  if (process.platform !== "darwin") {
    throw new Error(
      "Building RnxFfi.xcframework requires macOS with Xcode command-line tools. Use --dry-run to inspect the build plan on non-macOS hosts.",
    );
  }

  fs.mkdirSync(path.dirname(DEST_HEADER), { recursive: true });
  fs.copyFileSync(SOURCE_HEADER, DEST_HEADER);

  for (const target of IOS_TARGETS) {
    const args = ["build", "-p", "rnx-ffi", "--target", target];
    if (profile === "release") {
      args.push("--release");
    }
    execFileSync("cargo", args, { cwd: ROOT, stdio: "inherit" });
  }

  const stageDir = path.join(ROOT, "target/rnx-ios-xcframework-stage");
  const headersDir = path.join(stageDir, "headers");
  const simDir = path.join(stageDir, "ios-sim");
  fs.rmSync(stageDir, { recursive: true, force: true });
  fs.mkdirSync(headersDir, { recursive: true });
  fs.mkdirSync(simDir, { recursive: true });

  fs.copyFileSync(SOURCE_HEADER, path.join(headersDir, "rnx_ffi.h"));
  fs.writeFileSync(
    path.join(headersDir, "module.modulemap"),
    `module RnxFfi {\n  header "rnx_ffi.h"\n  export *\n}\n`,
  );

  const deviceLib = path.join(ROOT, "target/aarch64-apple-ios", profile, "librnx_ffi.a");
  const simArm64Lib = path.join(ROOT, "target/aarch64-apple-ios-sim", profile, "librnx_ffi.a");
  const simX64Lib = path.join(ROOT, "target/x86_64-apple-ios", profile, "librnx_ffi.a");
  const simFatLib = path.join(simDir, "librnx_ffi.a");

  execFileSync("lipo", ["-create", simArm64Lib, simX64Lib, "-output", simFatLib], {
    stdio: "inherit",
  });

  fs.rmSync(OUT_XCFRAMEWORK, { recursive: true, force: true });
  fs.mkdirSync(path.dirname(OUT_XCFRAMEWORK), { recursive: true });
  execFileSync(
    "xcodebuild",
    [
      "-create-xcframework",
      "-library",
      deviceLib,
      "-headers",
      headersDir,
      "-library",
      simFatLib,
      "-headers",
      headersDir,
      "-output",
      OUT_XCFRAMEWORK,
    ],
    { stdio: "inherit" },
  );

  console.log(`iOS XCFramework written to ${path.relative(ROOT, OUT_XCFRAMEWORK)}`);
}

main();
