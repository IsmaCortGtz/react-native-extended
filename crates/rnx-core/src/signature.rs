//! Ed25519 `manifest.sig` parsing and verification across all four signature policies (`ADR-005`).

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};

use crate::config::SignaturePolicy;
use crate::error::{ErrorCode, RnxError};
use crate::zip::sha256_hex;

/// Outcome of manifest signature verification attached to a validated package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum SignatureVerification {
    /// Signature verification was skipped (`signaturePolicy: "none"`).
    Skipped,
    /// No signature was present under `optional` or first-install `tofu` policy.
    Unverified,
    /// Valid Ed25519 signature verified over the exact raw bytes of `manifest.json`.
    Verified {
        /// Standard base64-encoded 32-byte Ed25519 public key.
        #[serde(rename = "publicKey")]
        public_key: String,
        /// Lowercase hexadecimal SHA-256 fingerprint of the raw 32-byte public key.
        fingerprint: String,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawSignatureEnvelope {
    version: u64,
    algorithm: String,
    public_key: String,
    signature: String,
}

struct VerifiedSignature {
    public_key_b64: String,
    fingerprint: String,
}

/// Verifies optional `manifest.sig` bytes against the exact raw bytes of `manifest.json`
/// according to `policy`.
///
/// # Errors
///
/// Returns:
/// - [`ErrorCode::SignatureMissing`] when `pinned` or returning `tofu` requires a signature.
/// - [`ErrorCode::SignatureInvalidFormat`] when `manifest.sig` violates `manifest-sig.schema.json`.
/// - [`ErrorCode::SignatureInvalid`] when Ed25519 verification fails.
/// - [`ErrorCode::SignatureKeyNotTrusted`] when `pinned` rejects an unknown public key.
/// - [`ErrorCode::SignatureKeyMismatch`] when `tofu` detects a public key fingerprint change.
pub fn verify_manifest_signature(
    manifest_bytes: &[u8],
    sig_bytes: Option<&[u8]>,
    policy: &SignaturePolicy,
    extension_id: &str,
) -> Result<SignatureVerification, RnxError> {
    match policy {
        SignaturePolicy::None => Ok(SignatureVerification::Skipped),
        SignaturePolicy::Optional => match sig_bytes {
            None => Ok(SignatureVerification::Unverified),
            Some(bytes) => {
                let verified = parse_and_verify(manifest_bytes, bytes)?;
                Ok(SignatureVerification::Verified {
                    public_key: verified.public_key_b64,
                    fingerprint: verified.fingerprint,
                })
            }
        },
        SignaturePolicy::Pinned {
            trusted_public_keys,
        } => {
            let bytes = sig_bytes.ok_or_else(|| missing_signature_error("pinned", extension_id))?;
            let verified = parse_and_verify(manifest_bytes, bytes)?;
            if !trusted_public_keys
                .iter()
                .any(|key| key == &verified.public_key_b64)
            {
                return Err(RnxError::new(
                    ErrorCode::SignatureKeyNotTrusted,
                    format!(
                        "Signer public key '{}' is not in trustedPublicKeys",
                        verified.fingerprint
                    ),
                )
                .with_detail("fingerprint", verified.fingerprint));
            }
            Ok(SignatureVerification::Verified {
                public_key: verified.public_key_b64,
                fingerprint: verified.fingerprint,
            })
        }
        SignaturePolicy::Tofu { pinned_fingerprint } => match (pinned_fingerprint, sig_bytes) {
            (None, None) => Ok(SignatureVerification::Unverified),
            (Some(_), None) => Err(missing_signature_error("tofu", extension_id)),
            (None, Some(bytes)) => {
                let verified = parse_and_verify(manifest_bytes, bytes)?;
                Ok(SignatureVerification::Verified {
                    public_key: verified.public_key_b64,
                    fingerprint: verified.fingerprint,
                })
            }
            (Some(expected), Some(bytes)) => {
                let verified = parse_and_verify(manifest_bytes, bytes)?;
                if verified.fingerprint != *expected {
                    return Err(RnxError::new(
                        ErrorCode::SignatureKeyMismatch,
                        format!(
                            "TOFU key mismatch for '{extension_id}': expected '{expected}', got '{}'",
                            verified.fingerprint
                        ),
                    )
                    .with_detail("extensionId", extension_id)
                    .with_detail("expectedFingerprint", expected.as_str())
                    .with_detail("actualFingerprint", verified.fingerprint));
                }
                Ok(SignatureVerification::Verified {
                    public_key: verified.public_key_b64,
                    fingerprint: verified.fingerprint,
                })
            }
        },
    }
}

fn parse_and_verify(
    manifest_bytes: &[u8],
    sig_bytes: &[u8],
) -> Result<VerifiedSignature, RnxError> {
    let text = std::str::from_utf8(sig_bytes)
        .map_err(|_| invalid_format_error("manifest.sig is not valid UTF-8"))?;
    let envelope: RawSignatureEnvelope = serde_json::from_str(text)
        .map_err(|err| invalid_format_error(&format!("invalid manifest.sig JSON: {err}")))?;

    if envelope.version != 1 {
        return Err(invalid_format_error("manifest.sig version must be 1"));
    }
    if envelope.algorithm != "ed25519" {
        return Err(invalid_format_error(
            "manifest.sig algorithm must be 'ed25519'",
        ));
    }
    if envelope.public_key.len() != 44 {
        return Err(invalid_format_error(
            "publicKey must be 44 base64 characters encoding 32 bytes",
        ));
    }
    if envelope.signature.len() != 88 {
        return Err(invalid_format_error(
            "signature must be 88 base64 characters encoding 64 bytes",
        ));
    }

    let pub_decoded = STANDARD
        .decode(&envelope.public_key)
        .map_err(|_| invalid_format_error("publicKey is not valid standard base64"))?;
    let sig_decoded = STANDARD
        .decode(&envelope.signature)
        .map_err(|_| invalid_format_error("signature is not valid standard base64"))?;

    let pub_array: [u8; 32] = pub_decoded
        .try_into()
        .map_err(|_| invalid_format_error("publicKey must decode to exactly 32 bytes"))?;
    let sig_array: [u8; 64] = sig_decoded
        .try_into()
        .map_err(|_| invalid_format_error("signature must decode to exactly 64 bytes"))?;

    let verifying_key = VerifyingKey::from_bytes(&pub_array)
        .map_err(|err| invalid_format_error(&format!("invalid Ed25519 public key: {err}")))?;
    let fingerprint = sha256_hex(&pub_array);
    let signature = Signature::from_bytes(&sig_array);

    verifying_key
        .verify_strict(manifest_bytes, &signature)
        .map_err(|_| {
            RnxError::new(
                ErrorCode::SignatureInvalid,
                "Ed25519 signature verification failed for manifest.json",
            )
            .with_detail("fingerprint", fingerprint.as_str())
        })?;

    Ok(VerifiedSignature {
        public_key_b64: envelope.public_key,
        fingerprint,
    })
}

fn missing_signature_error(policy: &str, extension_id: &str) -> RnxError {
    RnxError::new(
        ErrorCode::SignatureMissing,
        format!("Missing manifest.sig required by '{policy}' policy for '{extension_id}'"),
    )
    .with_detail("policy", policy)
    .with_detail("extensionId", extension_id)
}

fn invalid_format_error(reason: &str) -> RnxError {
    RnxError::new(
        ErrorCode::SignatureInvalidFormat,
        format!("Invalid manifest.sig format: {reason}"),
    )
    .with_detail("reason", reason)
}

#[cfg(test)]
mod tests {
    use rnx_test_utils::signing::TestKeyPair;

    use super::*;

    #[test]
    fn enforces_all_four_signature_policies() {
        let manifest = br#"{"id":"com.example.sig"}"#;
        let kp_a = TestKeyPair::from_seed([1u8; 32]);
        let kp_b = TestKeyPair::from_seed([2u8; 32]);
        let sig_a = kp_a.sign_manifest_bytes(manifest);
        let sig_b = kp_b.sign_manifest_bytes(manifest);

        // none
        assert_eq!(
            verify_manifest_signature(manifest, None, &SignaturePolicy::None, "com.example.sig")
                .unwrap(),
            SignatureVerification::Skipped
        );

        // optional
        assert_eq!(
            verify_manifest_signature(
                manifest,
                None,
                &SignaturePolicy::Optional,
                "com.example.sig"
            )
            .unwrap(),
            SignatureVerification::Unverified
        );
        assert_eq!(
            verify_manifest_signature(
                manifest,
                Some(&sig_a),
                &SignaturePolicy::Optional,
                "com.example.sig"
            )
            .unwrap(),
            SignatureVerification::Verified {
                public_key: kp_a.public_key_base64(),
                fingerprint: kp_a.fingerprint_hex(),
            }
        );

        // pinned
        let pinned = SignaturePolicy::Pinned {
            trusted_public_keys: vec![kp_a.public_key_base64()],
        };
        assert_eq!(
            verify_manifest_signature(manifest, None, &pinned, "com.example.sig")
                .unwrap_err()
                .code(),
            ErrorCode::SignatureMissing
        );
        assert!(verify_manifest_signature(manifest, Some(&sig_a), &pinned, "x").is_ok());
        assert_eq!(
            verify_manifest_signature(manifest, Some(&sig_b), &pinned, "x")
                .unwrap_err()
                .code(),
            ErrorCode::SignatureKeyNotTrusted
        );

        // tofu first install & upgrade
        let tofu_first = SignaturePolicy::Tofu {
            pinned_fingerprint: None,
        };
        assert_eq!(
            verify_manifest_signature(manifest, None, &tofu_first, "x").unwrap(),
            SignatureVerification::Unverified
        );
        assert!(matches!(
            verify_manifest_signature(manifest, Some(&sig_a), &tofu_first, "x").unwrap(),
            SignatureVerification::Verified { .. }
        ));

        let tofu_upgrade = SignaturePolicy::Tofu {
            pinned_fingerprint: Some(kp_a.fingerprint_hex()),
        };
        assert_eq!(
            verify_manifest_signature(manifest, None, &tofu_upgrade, "x")
                .unwrap_err()
                .code(),
            ErrorCode::SignatureMissing
        );
        assert!(verify_manifest_signature(manifest, Some(&sig_a), &tofu_upgrade, "x").is_ok());
        assert_eq!(
            verify_manifest_signature(manifest, Some(&sig_b), &tofu_upgrade, "x")
                .unwrap_err()
                .code(),
            ErrorCode::SignatureKeyMismatch
        );
    }

    #[test]
    fn rejects_malformed_envelope_and_tampered_manifest() {
        let manifest = br#"{"id":"com.example.sig"}"#;
        let kp = TestKeyPair::from_seed([9u8; 32]);
        let sig = kp.sign_manifest_bytes(manifest);

        assert_eq!(
            verify_manifest_signature(
                manifest,
                Some(b"{bad json"),
                &SignaturePolicy::Optional,
                "x"
            )
            .unwrap_err()
            .code(),
            ErrorCode::SignatureInvalidFormat
        );

        let mut tampered = manifest.to_vec();
        tampered.push(b' ');
        assert_eq!(
            verify_manifest_signature(&tampered, Some(&sig), &SignaturePolicy::Optional, "x")
                .unwrap_err()
                .code(),
            ErrorCode::SignatureInvalid
        );
    }
}
