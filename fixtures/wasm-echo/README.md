# wasm-echo Fixture

Minimal standalone Rust fixture implementing the `react-native-extended` ABI v1 echo contract (`docs/spec/abi.md`).

This crate is excluded from the root Cargo workspace so its `cdylib` configuration stays isolated while remaining independently testable on the host.

## Host Unit Tests

```bash
cargo test --manifest-path fixtures/wasm-echo/Cargo.toml
```

## Build WebAssembly Binary

Once the `wasm32-unknown-unknown` target is installed:

```bash
cargo build --manifest-path fixtures/wasm-echo/Cargo.toml --target wasm32-unknown-unknown --release
```
