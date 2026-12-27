# @react-native-extended/cli

Command-line toolkit (`rnx`) to initialize, generate Ed25519 keys, pack, sign, and verify extensions for `react-native-extended`.

## Documentation

Full CLI reference and extension authoring guide:
https://ismacortgtz.github.io/react-native-extended/reference/cli

## Usage

```bash
pnpm add -D @react-native-extended/cli

rnx init ./my-ext --id com.example.myext --template rust
rnx keygen --out ./signing-key.json
rnx pack --dir ./my-ext --out ./dist/my-ext.zip --key ./signing-key.json
rnx verify --zip ./dist/my-ext.zip --app-version 1.0.0 --policy pinned --trusted-key <BASE64_PUBKEY>
```

## License

MIT © 2026 IsmaCortGtz
