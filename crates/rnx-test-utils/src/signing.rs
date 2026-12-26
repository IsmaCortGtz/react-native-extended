//! Deterministic Ed25519 signing and SHA-256 hashing helpers for tests.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// JSON envelope format for `manifest.sig` matching `docs/spec/manifest-sig.schema.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignatureEnvelope {
    /// Signature envelope version (always `1`).
    pub version: u32,
    /// Cryptographic algorithm identifier (always `"ed25519"`).
    pub algorithm: String,
    /// Standard base64-encoded 32-byte raw Ed25519 public key.
    pub public_key: String,
    /// Standard base64-encoded 64-byte raw Ed25519 signature over `manifest.json` bytes.
    pub signature: String,
}

/// Deterministic Ed25519 key pair constructed from a 32-byte seed.
#[derive(Debug, Clone)]
pub struct TestKeyPair {
    signing_key: SigningKey,
}

impl TestKeyPair {
    /// Creates a deterministic key pair from a 32-byte secret seed.
    #[must_use]
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self {
            signing_key: SigningKey::from_bytes(&seed),
        }
    }

    /// Returns the raw 32-byte Ed25519 public key.
    #[must_use]
    pub fn public_key_bytes(&self) -> [u8; 32] {
        self.signing_key.verifying_key().to_bytes()
    }

    /// Returns the standard base64-encoded 32-byte Ed25519 public key.
    #[must_use]
    pub fn public_key_base64(&self) -> String {
        STANDARD.encode(self.public_key_bytes())
    }

    /// Returns the lowercase hexadecimal SHA-256 fingerprint of the raw 32-byte public key.
    #[must_use]
    pub fn fingerprint_hex(&self) -> String {
        sha256_hex(&self.public_key_bytes())
    }

    /// Signs the exact raw bytes of `manifest.json` and encodes a `manifest.sig` JSON document.
    ///
    /// # Panics
    ///
    /// Panics if JSON serialization unexpectedly fails.
    #[must_use]
    pub fn sign_manifest_bytes(&self, manifest_bytes: &[u8]) -> Vec<u8> {
        let sig = self.signing_key.sign(manifest_bytes);
        let envelope = SignatureEnvelope {
            version: 1,
            algorithm: "ed25519".to_owned(),
            public_key: self.public_key_base64(),
            signature: STANDARD.encode(sig.to_bytes()),
        };
        serde_json::to_vec_pretty(&envelope).expect("serializing SignatureEnvelope cannot fail")
    }

    /// Verifies a `manifest.sig` JSON document against `manifest_bytes` and this key pair.
    #[must_use]
    pub fn verify_signature(&self, manifest_bytes: &[u8], sig_json: &[u8]) -> bool {
        let Ok(envelope) = serde_json::from_slice::<SignatureEnvelope>(sig_json) else {
            return false;
        };
        if envelope.version != 1 || envelope.algorithm != "ed25519" {
            return false;
        }
        let Ok(pub_bytes) = STANDARD.decode(envelope.public_key) else {
            return false;
        };
        let Ok(sig_bytes) = STANDARD.decode(envelope.signature) else {
            return false;
        };
        let Ok(pub_array): Result<[u8; 32], _> = pub_bytes.try_into() else {
            return false;
        };
        let Ok(sig_array): Result<[u8; 64], _> = sig_bytes.try_into() else {
            return false;
        };
        if pub_array != self.public_key_bytes() {
            return false;
        }
        let Ok(verifying_key) = VerifyingKey::from_bytes(&pub_array) else {
            return false;
        };
        let signature = Signature::from_bytes(&sig_array);
        verifying_key.verify(manifest_bytes, &signature).is_ok()
    }
}

/// Computes the lowercase hexadecimal SHA-256 digest of `bytes`.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        write!(&mut hex, "{byte:02x}").expect("writing to String cannot fail");
    }
    hex
}
