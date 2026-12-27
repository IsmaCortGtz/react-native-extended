# react-native-extended

Cross-platform React Native library (**iOS**, **Android** New Architecture >= 0.76, and **`react-native-web`**) to install, validate, and execute sandboxed `.zip` extensions with SHA-256 verified assets, optional Ed25519 signing, and 100% isolated WebAssembly functions.

## Documentation

Full integration guides and API reference:
https://ismacortgtz.github.io/react-native-extended/

## Installation

```bash
pnpm add react-native-extended
```

- **iOS**: requires New Architecture (`RCT_NEW_ARCH_ENABLED=1`, iOS 15.1+).
- **Android**: requires New Architecture (`newArchEnabled=true`, API 24+).
- **Web (`react-native-web`)**: no `SharedArrayBuffer` or `COOP`/`COEP` headers required. Bundles the compiled Rust validator and resumable `wasmi` fallback under `react-native-extended/wasm`.

## License

MIT © 2026 IsmaCortGtz
