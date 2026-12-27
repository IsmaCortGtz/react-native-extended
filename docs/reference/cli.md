# CLI Reference (`rnx`)

`@react-native-extended/cli` installs the `rnx` executable for scaffolding, packing, signing, and verifying extensions.

## Commands

### `rnx init`

Scaffold a new Rust or AssemblyScript extension project.

```bash
rnx init <dir> --id <id> [--template rust|assemblyscript] [--name <name>] [--version <ver>] [--author <author>] [--force]
```

### `rnx keygen`

Generate a new Ed25519 signing key file (saved with mode `0600`). Prints the base64 `publicKey` and lowercase hex SHA-256 `fingerprint`.

```bash
rnx keygen --out <key.json> [--force]
```

### `rnx pack`

Validate `rnx.config.json`, verify WASM headers, compute SHA-256 hashes and exact sizes, generate `manifest.json`, optionally sign `manifest.sig`, and write a deterministic PKZIP 2.0 `.zip` archive.

```bash
rnx pack --dir <projectDir> --out <ext.zip> [--key <key.json>]
```

### `rnx sign`

Embed or replace `manifest.sig` over the exact raw bytes of `manifest.json` inside an existing `.zip` archive (atomic replace when overwriting in place).

```bash
rnx sign --zip <ext.zip> --key <key.json> [--out <signed.zip>]
```

### `rnx verify`

Validate archive structure, anti-Zip-Slip rules, manifest schema, SemVer compatibility, exact 0-orphan / 0-missing file parity, SHA-256 digests, and Ed25519 signatures.

```bash
rnx verify --zip <ext.zip> --app-version <ver> \
  [--lib-version <ver>] \
  [--policy none|optional|pinned|tofu] \
  [--trusted-key <base64>] \
  [--pinned-fingerprint <hex>]
```

Multiple `--trusted-key` flags may be passed when verifying under `--policy pinned`.
