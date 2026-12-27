//! Shared test utilities and deterministic fixture generators for `react-native-extended`.

pub mod extension_builder;
pub mod signing;
pub mod wasm;
pub mod zip_builder;

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::path::PathBuf;

    use flate2::read::DeflateDecoder;
    use serde_json::Value;

    use crate::extension_builder::ExtensionFixtureBuilder;
    use crate::signing::{SignatureEnvelope, TestKeyPair, sha256_hex};
    use crate::wasm::{
        CODEC_JSON, ENVELOPE_HEADER_LEN, KIND_REQUEST, encode_envelope, minimal_echo_wasm,
        minimal_noop_wasm,
    };
    use crate::zip_builder::{CompressionMethod, ZipEntrySpec, ZipFixtureBuilder};

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("workspace root must resolve")
    }

    fn read_u16_le(bytes: &[u8], offset: usize) -> u16 {
        u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
    }

    fn read_u32_le(bytes: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ])
    }

    #[test]
    fn json_schemas_parse_as_draft_2020_12() {
        let spec_dir = repo_root().join("docs/spec");
        for name in [
            "manifest.schema.json",
            "manifest-sig.schema.json",
            "repository.schema.json",
        ] {
            let content = std::fs::read_to_string(spec_dir.join(name))
                .unwrap_or_else(|err| panic!("failed to read {name}: {err}"));
            let value: Value = serde_json::from_str(&content)
                .unwrap_or_else(|err| panic!("invalid JSON in {name}: {err}"));
            assert_eq!(
                value.get("$schema").and_then(Value::as_str),
                Some("https://json-schema.org/draft/2020-12/schema"),
                "{name} must declare Draft 2020-12"
            );
            assert!(value.get("$id").and_then(Value::as_str).is_some());
            assert!(value.get("properties").and_then(Value::as_object).is_some());
        }
    }

    #[test]
    fn extension_fixture_matches_schema_fields_and_is_deterministic() {
        let key_pair = TestKeyPair::from_seed([42u8; 32]);
        let echo_wasm = minimal_echo_wasm();
        let build = || {
            ExtensionFixtureBuilder::new("com.example.demo", "1.2.3")
                .name("Demo Extension")
                .author("Example Org")
                .permissions(["storage.read"])
                .icon("assets/icon.png")
                .add_asset("assets/icon.png", b"png-bytes".to_vec(), Some("image/png"))
                .add_function("echo", "wasm/echo.wasm", echo_wasm.clone(), Some("json"))
                .sign(&key_pair)
                .build()
        };

        let first = build();
        let second = build();
        assert_eq!(first, second);

        let manifest: Value =
            serde_json::from_slice(&first.manifest_bytes).expect("valid manifest JSON");
        assert_eq!(manifest["manifestVersion"], 1);
        assert_eq!(manifest["id"], "com.example.demo");
        assert_eq!(manifest["author"], "Example Org");
        assert_eq!(manifest["requiredLibraryVersion"], ">=0.1.0");
        assert_eq!(manifest["requiredAppVersion"], "^1.0.0");
        assert_eq!(
            manifest["assets"][0]["sha256"].as_str().map(str::len),
            Some(64)
        );
        assert_eq!(
            manifest["functions"][0]["sha256"].as_str().map(str::len),
            Some(64)
        );
        assert_eq!(
            manifest["functions"][0]["size"].as_u64(),
            Some(echo_wasm.len() as u64)
        );

        let sig_bytes = first.signature_bytes.as_deref().expect("signature present");
        let sig: SignatureEnvelope =
            serde_json::from_slice(sig_bytes).expect("valid signature JSON");
        assert_eq!(sig.version, 1);
        assert_eq!(sig.algorithm, "ed25519");
        assert_eq!(sig.public_key.len(), 44);
        assert_eq!(sig.signature.len(), 88);
        assert_eq!(key_pair.fingerprint_hex().len(), 64);
        assert!(key_pair.verify_signature(&first.manifest_bytes, sig_bytes));

        let mut tampered = first.manifest_bytes.clone();
        tampered.push(b' ');
        assert!(!key_pair.verify_signature(&tampered, sig_bytes));
        assert_eq!(first.zip_sha256_hex, sha256_hex(&first.zip_bytes));
    }

    #[test]
    fn zip_builder_round_trips_deflate_and_crc32_deterministically() {
        let payload = b"hello react-native-extended zip fixture!".repeat(16);
        let mut builder = ZipFixtureBuilder::new();
        builder.add_deflated("assets/hello.txt", payload.clone());

        let zip_a = builder.build();
        let zip_b = builder.build();
        assert_eq!(zip_a, zip_b);

        // Parse Local File Header
        assert_eq!(read_u32_le(&zip_a, 0), 0x0403_4b50);
        assert_eq!(read_u16_le(&zip_a, 8), CompressionMethod::Deflate.code());
        let expected_crc = read_u32_le(&zip_a, 14);
        let compressed_len = read_u32_le(&zip_a, 18) as usize;
        let uncompressed_len = read_u32_le(&zip_a, 22) as usize;
        let name_len = read_u16_le(&zip_a, 26) as usize;
        let data_offset = 30 + name_len;
        let name = std::str::from_utf8(&zip_a[30..data_offset]).expect("UTF-8 name");
        assert_eq!(name, "assets/hello.txt");
        assert_eq!(uncompressed_len, payload.len());

        let mut decoder = DeflateDecoder::new(&zip_a[data_offset..data_offset + compressed_len]);
        let mut inflated = Vec::new();
        decoder
            .read_to_end(&mut inflated)
            .expect("raw DEFLATE stream must decompress");
        assert_eq!(inflated, payload);
        assert_eq!(crc32fast::hash(&inflated), expected_crc);

        // Parse EOCD at tail
        let eocd = zip_a.len() - 22;
        assert_eq!(read_u32_le(&zip_a, eocd), 0x0605_4b50);
        assert_eq!(read_u16_le(&zip_a, eocd + 10), 1);
    }

    #[test]
    fn zip_builder_emits_adversarial_headers() {
        let mut builder = ZipFixtureBuilder::new();
        builder
            .add_entry(ZipEntrySpec::stored("../escape.txt", b"evil"))
            .add_entry(ZipEntrySpec::symlink("link.txt", "/etc/passwd"))
            .add_entry(ZipEntrySpec::stored("dup.txt", b"a"))
            .add_entry(ZipEntrySpec::stored("dup.txt", b"b"))
            .add_entry(
                ZipEntrySpec::stored("mismatch.txt", b"data")
                    .with_encrypted_flag(true)
                    .with_spoofed_lfh_uncompressed_size(1)
                    .with_spoofed_cd_uncompressed_size(999)
                    .with_spoofed_cd_path("other.txt")
                    .with_spoofed_cd_crc32(0xDEAD_BEEF)
                    .with_spoofed_cd_compression(12),
            )
            .add_entry(ZipEntrySpec::with_method(
                "bzip.txt",
                b"raw",
                CompressionMethod::Custom(12),
            ));

        let archive = builder.build();
        let eocd = archive.len() - 22;
        assert_eq!(read_u16_le(&archive, eocd + 10), 6);
        let cd_offset = read_u32_le(&archive, eocd + 16) as usize;

        // Walk all 6 Central Directory records
        let mut pos = cd_offset;
        let mut paths = Vec::new();
        let mut modes = Vec::new();
        let mut flags = Vec::new();
        let mut methods = Vec::new();
        let mut crcs = Vec::new();
        let mut uncomp_sizes = Vec::new();
        for _ in 0..6 {
            assert_eq!(read_u32_le(&archive, pos), 0x0201_4b50);
            flags.push(read_u16_le(&archive, pos + 8));
            methods.push(read_u16_le(&archive, pos + 10));
            crcs.push(read_u32_le(&archive, pos + 16));
            uncomp_sizes.push(read_u32_le(&archive, pos + 24));
            let name_len = read_u16_le(&archive, pos + 28) as usize;
            let extra_len = read_u16_le(&archive, pos + 30) as usize;
            let comment_len = read_u16_le(&archive, pos + 32) as usize;
            modes.push(read_u32_le(&archive, pos + 38) >> 16);
            let name = std::str::from_utf8(&archive[pos + 46..pos + 46 + name_len])
                .expect("UTF-8 CD path")
                .to_owned();
            paths.push(name);
            pos += 46 + name_len + extra_len + comment_len;
        }

        assert_eq!(paths[0], "../escape.txt");
        assert_eq!(modes[1], 0o120777);
        assert_eq!(paths[2], "dup.txt");
        assert_eq!(paths[3], "dup.txt");
        assert_eq!(flags[4] & 0x0001, 0x0001);
        assert_eq!(uncomp_sizes[4], 999);
        assert_eq!(paths[4], "other.txt");
        assert_eq!(crcs[4], 0xDEAD_BEEF);
        assert_eq!(methods[4], 12);
        assert_eq!(methods[5], 12);
    }

    #[test]
    fn wasm_fixtures_are_valid_headers_deterministic_and_distinct() {
        let noop_a = minimal_noop_wasm();
        let noop_b = minimal_noop_wasm();
        let echo_a = minimal_echo_wasm();
        let echo_b = minimal_echo_wasm();

        assert_eq!(noop_a, noop_b);
        assert_eq!(echo_a, echo_b);
        assert_ne!(noop_a, echo_a);
        assert!(noop_a.starts_with(b"\0asm\x01\0\0\0"));
        assert!(echo_a.starts_with(b"\0asm\x01\0\0\0"));
    }

    #[test]
    fn encode_envelope_matches_abi_v1_header() {
        let env = encode_envelope(KIND_REQUEST, CODEC_JSON, br#"{"ok":true}"#);
        assert_eq!(env.len(), ENVELOPE_HEADER_LEN + 11);
        assert_eq!(&env[0..4], &[0x01, 0x00, 0x02, 0x00]);
        assert_eq!(read_u32_le(&env, 4), 11);
        assert_eq!(&env[8..], br#"{"ok":true}"#);
    }
}
