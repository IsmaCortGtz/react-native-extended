# iOS & Android Setup

`react-native-extended` targets **React Native New Architecture (`>= 0.76.0`)** exclusively using a C++ **CxxTurboModule / JSI** bridge linked to the Rust `rnx-ffi` library. Old bridge architecture is not supported.

## Android

### 1. Enable New Architecture

In `android/gradle.properties`:

```properties
newArchEnabled=true
hermesEnabled=true
reactNativeArchitectures=arm64-v8a,armeabi-v7a,x86_64
```

### 2. Verify Minimum SDK

The library requires `minSdkVersion >= 24` and Java 17. Gradle autolinks `rnx_extended_cxxmodule` automatically via `react-native.config.js`.

### 3. Build Native Rust Static Libraries (Source Builds)

When developing inside the monorepo or building from source, cross-compile `librnx_ffi.a` for all Android ABIs before running Gradle:

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
pnpm build:android
```

You can verify NDK detection without compiling using `--dry-run`:

```bash
node scripts/build-android.mjs --dry-run
```

## iOS

### 1. Enable New Architecture and Install Pods

In `ios/Podfile`:

```ruby
ENV["RCT_NEW_ARCH_ENABLED"] = "1"
platform :ios, "15.1"
```

Then install CocoaPods dependencies:

```bash
cd ios && bundle exec pod install
```

### 2. Build `RnxFfi.xcframework` (Source Builds on macOS)

When building from source on macOS with Xcode installed:

```bash
rustup target add aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios
pnpm build:ios
```

This creates `packages/react-native-extended/ios/Frameworks/RnxFfi.xcframework`, vendored automatically by `react-native-extended.podspec`.

## Initializing the Native Runtime

```ts
import { Platform } from "react-native";
import {
  ExtensionManager,
  createNativeRuntimeAdapter,
  native,
} from "react-native-extended";

const nativeRuntime = new native.NativeExtensionRuntime({
  appVersion: "1.4.0",
  defaultLimits: {
    verifyOnLoad: "wasm-only",
  },
});

export const extensions = new ExtensionManager({
  appVersion: "1.4.0",
  appId: "com.example.myapp",
  preset: "balanced",
  adapter: createNativeRuntimeAdapter(
    nativeRuntime,
    Platform.OS === "ios" ? "ios" : "android",
  ),
});
```

## Private Sandbox Storage

The library manages all extension files inside an OS-private directory that users and other apps cannot modify directly:

- **Android**: `<Context.getFilesDir()>/react-native-extended/`
- **iOS**: `<NSApplicationSupportDirectory>/react-native-extended/`

Layout inside the sandbox:

```text
react-native-extended/
├── registry.json                      # Atomically written via temp + fsync + rename
├── staging/                           # Temporary extraction dirs (deleted on abort/error)
└── extensions/<safe-id>-<hash>/<slot>/
    ├── manifest.json
    ├── manifest.sig
    ├── assets/...
    └── wasm/...
```

## Load-Time Integrity (`verifyOnLoad`)

- `"wasm-only"` *(default)* — Re-hashes `.wasm` modules on disk **before** serving even a warm cached compiled module.
- `"all"` — Re-hashes both `.wasm` modules and every asset read or URI request.
- `"none"` — Skips load-time hashing (install-time checks always remain active).

If a stored file is tampered with or missing, calls reject with `STORAGE_CORRUPTED` (`1410`) and evict any cached module for that extension.
