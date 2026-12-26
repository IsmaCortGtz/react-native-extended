//! Core ZIP validator, manifest verifier, and `wasmi` runtime for `react-native-extended`.

pub mod callbacks;
pub mod config;
pub mod error;
pub mod extract;
pub mod manifest;
pub mod runtime;
pub mod signature;
pub mod validator;
pub mod zip;

/// Current crate version exported for cross-layer checks.
pub const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use rnx_test_utils::extension_builder::ExtensionFixtureBuilder;
    use rnx_test_utils::signing::TestKeyPair;
    use rnx_test_utils::wasm::minimal_echo_wasm;

    use super::*;

    #[test]
    fn crate_version_is_non_empty() {
        assert!(!CRATE_VERSION.is_empty());
    }

    #[test]
    fn test_utils_produces_reproducible_signed_extension_fixture() {
        let key_pair = TestKeyPair::from_seed([7u8; 32]);
        let wasm = minimal_echo_wasm();
        let build = || {
            ExtensionFixtureBuilder::new("com.example.smoke", "0.1.0")
                .add_function("echo", "wasm/echo.wasm", wasm.clone(), Some("raw"))
                .sign(&key_pair)
                .build()
        };

        let first = build();
        let second = build();
        assert_eq!(first, second);
        let sig = first.signature_bytes.as_deref().expect("signature present");
        assert!(key_pair.verify_signature(&first.manifest_bytes, sig));
    }
}
