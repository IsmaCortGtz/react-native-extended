# Building Extensions

Use `@react-native-extended/cli` (`rnx`) to scaffold, pack, sign, and verify extensions written in **Rust**, **AssemblyScript**, or any language that compiles to WebAssembly.

## 1. Install the CLI

```bash
pnpm add -D @react-native-extended/cli
```

## 2. Scaffold a Project

Choose either the `rust` or `assemblyscript` template:

```bash
rnx init ./my-ext \
  --id com.example.myext \
  --template rust \
  --name "My Extension" \
  --version 1.0.0 \
  --author "Example Corp"
```

Pass `--template assemblyscript` for an AssemblyScript starter project.

## 3. Compile Your `.wasm` Module

Every function `.wasm` module must implement the minimal ABI v1 exports:

- `memory` — exported 32-bit linear memory (declare an explicit `max` for Web compatibility).
- `rnx_alloc(size: i32) -> i32` — allocate linear-memory bytes.
- `rnx_dealloc(ptr: i32, size: i32)` — free linear-memory bytes.
- `rnx_invoke(req_ptr: i32, req_len: i32) -> i64` — return packed `(res_ptr << 32) | res_len`.
- `rnx_abi_version() -> i32` *(optional)* — return `1`.

See [ABI v1 Specification](/spec/abi) for envelope framing details.

## 4. Generate an Ed25519 Signing Key

```bash
rnx keygen --out ./signing-key.json
```

The command prints the base64 `publicKey` (for `trustedPublicKeys` under `pinned`) and its SHA-256 `fingerprint` (for `tofu`). Keep `signing-key.json` private.

## 5. Pack, Sign, and Verify

```bash
# Pack and sign in one step
rnx pack --dir ./my-ext --out ./dist/my-ext.zip --key ./signing-key.json

# Or sign an already packed archive
rnx sign --zip ./dist/my-ext.zip --key ./signing-key.json --out ./dist/my-ext-signed.zip

# Verify structure, hashes, SemVer compatibility, and Ed25519 signature
rnx verify \
  --zip ./dist/my-ext.zip \
  --app-version 1.0.0 \
  --policy pinned \
  --trusted-key "<BASE64_PUBLIC_KEY>"
```

The produced `.zip` can be installed immediately with `extensions.installFromFile()`, `extensions.installFromBytes()`, or hosted behind a [Remote Repository](/guide/remote-repositories).
