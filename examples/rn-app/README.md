# react-native-extended Example App

Minimal React Native New Architecture (>= 0.76) example demonstrating:

- Installing a `.zip` extension from a `file://` URI with live progress callbacks
- Previewing an extracted asset via a sandboxed `file://` URI
- Calling an isolated WASM function backed by `wasmi` on a Rust worker thread
- Uninstalling an extension and cleaning up its OS sandbox slot

## Prerequisites

- React Native New Architecture enabled (`newArchEnabled=true` on Android, `RCT_NEW_ARCH_ENABLED=1` on iOS)
- Android: NDK 26/27 installed and Rust targets added:
  ```bash
  rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
  pnpm build:android
  ```
- iOS (macOS with Xcode):
  ```bash
  rustup target add aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios
  pnpm build:ios
  ```

## Dry-run verification

Both packaging scripts support `--dry-run` on any host OS:

```bash
node ../../scripts/build-android.mjs --dry-run
node ../../scripts/build-ios.mjs --dry-run
```
