//! Configuration presets, resource limits, signature policies, and validation options.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use semver::Version;
use serde::{Deserialize, Serialize};

use crate::CRATE_VERSION;
use crate::error::{ErrorCode, RnxError};

const KIB: u64 = 1024;
const MIB: u64 = 1024 * 1024;
const MIN_EMPTY_ZIP_SIZE: u64 = 22;
const MIN_MANIFEST_SIZE: u64 = 2;
const MIN_SIGNATURE_SIZE: u64 = 128;
const MIN_PATH_LENGTH: usize = 13;
const MAX_WASM32_MEMORY_PAGES: u32 = 65_536;

/// Built-in configuration preset defined in `docs/spec/presets.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Preset {
    /// Balanced general-purpose defaults.
    #[default]
    Balanced,
    /// Tuned for media, theme, and asset-heavy packages.
    AssetHeavy,
    /// Tuned for high-volume `raw` binary conversion workflows.
    DataIntensive,
    /// Tuned for CPU-intensive WASM compute workloads.
    ComputeHeavy,
    /// High-security preset with conservative limits and `pinned` signatures.
    Strict,
}

/// Strategy for verifying stored files when loading an installed extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VerifyOnLoad {
    /// Re-verify only `.wasm` modules on load.
    #[default]
    WasmOnly,
    /// Re-verify all declared assets and `.wasm` modules on load.
    All,
    /// Skip on-load hash verification (install-time checks still apply).
    None,
}

/// Streaming ZIP and manifest validation limits (`docs/spec/presets.md`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationLimits {
    /// Maximum allowed input `.zip` archive size in bytes.
    pub max_zip_size: u64,
    /// Maximum allowed decompressed byte size for any single file.
    pub max_file_size: u64,
    /// Maximum allowed cumulative decompressed bytes across the whole archive.
    pub max_total_uncompressed_size: u64,
    /// Maximum allowed number of entries in the archive.
    pub max_entries: usize,
    /// Maximum allowed decompressed-to-compressed ratio after `min_bytes_for_ratio_check`.
    pub max_compression_ratio: f64,
    /// Minimum streamed bytes in an entry before enforcing `max_compression_ratio`.
    pub min_bytes_for_ratio_check: u64,
    /// Maximum allowed uncompressed byte size of `manifest.json`.
    pub max_manifest_size: u64,
    /// Maximum allowed uncompressed byte size of `manifest.sig`.
    pub max_signature_size: u64,
    /// Maximum allowed UTF-8 byte length of any archive entry path.
    pub max_path_length: usize,
}

impl ValidationLimits {
    /// Returns the default validation limits for the given [`Preset`].
    #[must_use]
    pub const fn for_preset(preset: Preset) -> Self {
        match preset {
            Preset::Balanced => Self {
                max_zip_size: 50 * MIB,
                max_file_size: 20 * MIB,
                max_total_uncompressed_size: 100 * MIB,
                max_entries: 512,
                max_compression_ratio: 25.0,
                min_bytes_for_ratio_check: 64 * KIB,
                max_manifest_size: 256 * KIB,
                max_signature_size: 4 * KIB,
                max_path_length: 256,
            },
            Preset::AssetHeavy => Self {
                max_zip_size: 500 * MIB,
                max_file_size: 250 * MIB,
                max_total_uncompressed_size: 1024 * MIB,
                max_entries: 2048,
                max_compression_ratio: 20.0,
                min_bytes_for_ratio_check: 64 * KIB,
                max_manifest_size: 512 * KIB,
                max_signature_size: 4 * KIB,
                max_path_length: 256,
            },
            Preset::DataIntensive => Self {
                max_zip_size: 200 * MIB,
                max_file_size: 150 * MIB,
                max_total_uncompressed_size: 500 * MIB,
                max_entries: 512,
                max_compression_ratio: 25.0,
                min_bytes_for_ratio_check: 64 * KIB,
                max_manifest_size: 256 * KIB,
                max_signature_size: 4 * KIB,
                max_path_length: 256,
            },
            Preset::ComputeHeavy => Self {
                max_zip_size: 50 * MIB,
                max_file_size: 16 * MIB,
                max_total_uncompressed_size: 100 * MIB,
                max_entries: 256,
                max_compression_ratio: 25.0,
                min_bytes_for_ratio_check: 64 * KIB,
                max_manifest_size: 256 * KIB,
                max_signature_size: 4 * KIB,
                max_path_length: 256,
            },
            Preset::Strict => Self {
                max_zip_size: 10 * MIB,
                max_file_size: 2 * MIB,
                max_total_uncompressed_size: 20 * MIB,
                max_entries: 64,
                max_compression_ratio: 10.0,
                min_bytes_for_ratio_check: 32 * KIB,
                max_manifest_size: 64 * KIB,
                max_signature_size: 4 * KIB,
                max_path_length: 128,
            },
        }
    }

    /// Validates all limit invariants defined in `docs/spec/presets.md`.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorCode::ConfigInvalid`] if any invariant is violated.
    pub fn validate(&self) -> Result<(), RnxError> {
        if self.max_zip_size < MIN_EMPTY_ZIP_SIZE {
            return Err(config_error(
                "maxZipSize",
                "must be at least 22 bytes for a valid ZIP archive",
            ));
        }
        if self.max_file_size == 0 {
            return Err(config_error("maxFileSize", "must be greater than 0"));
        }
        if self.max_total_uncompressed_size == 0 {
            return Err(config_error(
                "maxTotalUncompressedSize",
                "must be greater than 0",
            ));
        }
        if self.max_file_size > self.max_total_uncompressed_size {
            return Err(config_error(
                "maxFileSize",
                "must not exceed maxTotalUncompressedSize",
            ));
        }
        if self.max_entries < 1 {
            return Err(config_error("maxEntries", "must be at least 1"));
        }
        if !self.max_compression_ratio.is_finite() || self.max_compression_ratio < 1.0 {
            return Err(config_error(
                "maxCompressionRatio",
                "must be finite and at least 1.0",
            ));
        }
        if self.min_bytes_for_ratio_check < 1 {
            return Err(config_error("minBytesForRatioCheck", "must be at least 1"));
        }
        if self.max_manifest_size < MIN_MANIFEST_SIZE || self.max_manifest_size > self.max_file_size
        {
            return Err(config_error(
                "maxManifestSize",
                "must be between 2 and maxFileSize",
            ));
        }
        if self.max_signature_size < MIN_SIGNATURE_SIZE
            || self.max_signature_size > self.max_file_size
        {
            return Err(config_error(
                "maxSignatureSize",
                "must be between 128 and maxFileSize",
            ));
        }
        if self.max_path_length < MIN_PATH_LENGTH {
            return Err(config_error(
                "maxPathLength",
                "must be at least 13 bytes to allow 'manifest.json'",
            ));
        }
        Ok(())
    }
}

impl Default for ValidationLimits {
    fn default() -> Self {
        Self::for_preset(Preset::Balanced)
    }
}

/// WASM runtime execution limits and load verification defaults (`docs/spec/presets.md`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeLimits {
    /// Maximum linear-memory pages (`64 KiB` each).
    pub max_memory_pages: u32,
    /// Maximum elements in any WebAssembly table.
    pub max_table_elements: u32,
    /// Fuel budget per function invocation.
    pub fuel_limit: u64,
    /// Timeout ceiling per function invocation in milliseconds.
    pub timeout_ms: u64,
    /// Maximum ABI envelope payload size in bytes.
    pub max_payload_bytes: u64,
    /// File integrity verification policy applied when loading installed extensions.
    pub verify_on_load: VerifyOnLoad,
}

impl RuntimeLimits {
    /// Returns the default runtime limits for the given [`Preset`].
    #[must_use]
    pub const fn for_preset(preset: Preset) -> Self {
        match preset {
            Preset::Balanced => Self {
                max_memory_pages: 256,
                max_table_elements: 1024,
                fuel_limit: 10_000_000,
                timeout_ms: 5_000,
                max_payload_bytes: 16 * MIB,
                verify_on_load: VerifyOnLoad::WasmOnly,
            },
            Preset::AssetHeavy => Self {
                max_memory_pages: 128,
                max_table_elements: 512,
                fuel_limit: 2_000_000,
                timeout_ms: 2_000,
                max_payload_bytes: 8 * MIB,
                verify_on_load: VerifyOnLoad::WasmOnly,
            },
            Preset::DataIntensive => Self {
                max_memory_pages: 2048,
                max_table_elements: 1024,
                fuel_limit: 50_000_000,
                timeout_ms: 30_000,
                max_payload_bytes: 128 * MIB,
                verify_on_load: VerifyOnLoad::WasmOnly,
            },
            Preset::ComputeHeavy => Self {
                max_memory_pages: 1024,
                max_table_elements: 4096,
                fuel_limit: 200_000_000,
                timeout_ms: 60_000,
                max_payload_bytes: 16 * MIB,
                verify_on_load: VerifyOnLoad::WasmOnly,
            },
            Preset::Strict => Self {
                max_memory_pages: 64,
                max_table_elements: 256,
                fuel_limit: 1_000_000,
                timeout_ms: 1_000,
                max_payload_bytes: MIB,
                verify_on_load: VerifyOnLoad::All,
            },
        }
    }

    /// Validates all runtime limit invariants defined in `docs/spec/presets.md`.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorCode::ConfigInvalid`] if any invariant is violated.
    pub fn validate(&self) -> Result<(), RnxError> {
        if self.max_memory_pages < 1 || self.max_memory_pages > MAX_WASM32_MEMORY_PAGES {
            return Err(config_error(
                "maxMemoryPages",
                "must be between 1 and 65536",
            ));
        }
        if self.fuel_limit < 1 {
            return Err(config_error("fuelLimit", "must be at least 1"));
        }
        if self.timeout_ms < 1 {
            return Err(config_error("timeoutMs", "must be at least 1"));
        }
        if self.max_payload_bytes < 1 {
            return Err(config_error("maxPayloadBytes", "must be at least 1"));
        }
        Ok(())
    }
}

impl Default for RuntimeLimits {
    fn default() -> Self {
        Self::for_preset(Preset::Balanced)
    }
}

/// Ed25519 manifest signature policy (`ADR-005`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "policy", rename_all = "lowercase")]
pub enum SignaturePolicy {
    /// Signature is not required and ignored for trust decisions.
    #[default]
    None,
    /// Verifies `manifest.sig` when present and reports `verified` or `unverified`.
    Optional,
    /// Requires a valid signature from one of the host-configured trusted public keys.
    Pinned {
        /// Standard base64-encoded 32-byte Ed25519 public keys trusted by the host.
        #[serde(rename = "trustedPublicKeys")]
        trusted_public_keys: Vec<String>,
    },
    /// Trust On First Use: pins the signer key fingerprint on initial install and requires the
    /// same key on subsequent upgrades of the same extension ID.
    Tofu {
        /// Previously recorded lowercase hex SHA-256 public key fingerprint, if any.
        #[serde(rename = "pinnedFingerprint")]
        pinned_fingerprint: Option<String>,
    },
}

impl SignaturePolicy {
    /// Validates policy configuration before running archive verification.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorCode::ConfigInvalid`] if `Pinned` lacks valid 32-byte base64 public keys
    /// or `Tofu` carries an invalid SHA-256 fingerprint string.
    pub fn validate(&self) -> Result<(), RnxError> {
        match self {
            Self::None | Self::Optional => Ok(()),
            Self::Pinned {
                trusted_public_keys,
            } => {
                if trusted_public_keys.is_empty() {
                    return Err(config_error(
                        "signaturePolicy.trustedPublicKeys",
                        "pinned policy requires at least one trusted Ed25519 public key",
                    ));
                }
                for key in trusted_public_keys {
                    let decoded = STANDARD.decode(key).map_err(|_| {
                        config_error(
                            "signaturePolicy.trustedPublicKeys",
                            "public key must be valid standard base64",
                        )
                    })?;
                    if key.len() != 44 || decoded.len() != 32 {
                        return Err(config_error(
                            "signaturePolicy.trustedPublicKeys",
                            "public key must encode a 32-byte Ed25519 key (44 base64 chars)",
                        ));
                    }
                }
                Ok(())
            }
            Self::Tofu { pinned_fingerprint } => {
                if let Some(fp) = pinned_fingerprint {
                    let valid = fp.len() == 64
                        && fp
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
                    if !valid {
                        return Err(config_error(
                            "signaturePolicy.pinnedFingerprint",
                            "pinnedFingerprint must be a 64-character lowercase hex SHA-256 digest",
                        ));
                    }
                }
                Ok(())
            }
        }
    }
}

/// Complete options governing archive and manifest validation.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidationOptions {
    /// Current `react-native-extended` library version.
    pub library_version: Version,
    /// Host application version.
    pub app_version: Version,
    /// Streaming ZIP and manifest limits.
    pub limits: ValidationLimits,
    /// Ed25519 manifest signature policy.
    pub signature_policy: SignaturePolicy,
}

impl ValidationOptions {
    /// Creates validation options targeting the provided host `app_version` with `Balanced`
    /// limits, `CRATE_VERSION` as `library_version`, and [`SignaturePolicy::None`].
    ///
    /// # Panics
    ///
    /// Panics only if `CRATE_VERSION` is not valid SemVer (impossible for Cargo package versions).
    #[must_use]
    pub fn new(app_version: Version) -> Self {
        Self {
            library_version: Version::parse(CRATE_VERSION)
                .expect("CRATE_VERSION must be valid SemVer"),
            app_version,
            limits: ValidationLimits::default(),
            signature_policy: SignaturePolicy::None,
        }
    }

    /// Overrides the library version checked against `requiredLibraryVersion`.
    #[must_use]
    pub fn with_library_version(mut self, library_version: Version) -> Self {
        self.library_version = library_version;
        self
    }

    /// Replaces `limits` with custom [`ValidationLimits`].
    #[must_use]
    pub const fn with_limits(mut self, limits: ValidationLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Applies the [`ValidationLimits`] for `preset`.
    #[must_use]
    pub const fn with_preset(mut self, preset: Preset) -> Self {
        self.limits = ValidationLimits::for_preset(preset);
        self
    }

    /// Configures the [`SignaturePolicy`].
    #[must_use]
    pub fn with_signature_policy(mut self, policy: SignaturePolicy) -> Self {
        self.signature_policy = policy;
        self
    }

    /// Validates all nested limits and signature policy settings.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorCode::ConfigInvalid`] if any constraint fails.
    pub fn validate(&self) -> Result<(), RnxError> {
        self.limits.validate()?;
        self.signature_policy.validate()
    }
}

fn config_error(field: &str, reason: &str) -> RnxError {
    RnxError::new(
        ErrorCode::ConfigInvalid,
        format!("Invalid configuration for '{field}': {reason}"),
    )
    .with_detail("field", field)
    .with_detail("reason", reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_presets_satisfy_validation_invariants() {
        for preset in [
            Preset::Balanced,
            Preset::AssetHeavy,
            Preset::DataIntensive,
            Preset::ComputeHeavy,
            Preset::Strict,
        ] {
            assert!(ValidationLimits::for_preset(preset).validate().is_ok());
            assert!(RuntimeLimits::for_preset(preset).validate().is_ok());
        }
    }

    #[test]
    fn rejects_invalid_validation_limits() {
        let limits = ValidationLimits {
            max_zip_size: 10,
            ..Default::default()
        };
        assert_eq!(
            limits.validate().unwrap_err().code(),
            ErrorCode::ConfigInvalid
        );

        let mut limits = ValidationLimits::default();
        limits.max_file_size = limits.max_total_uncompressed_size + 1;
        assert_eq!(
            limits.validate().unwrap_err().code(),
            ErrorCode::ConfigInvalid
        );

        let limits = ValidationLimits {
            max_compression_ratio: f64::NAN,
            ..Default::default()
        };
        assert_eq!(
            limits.validate().unwrap_err().code(),
            ErrorCode::ConfigInvalid
        );

        let mut limits = ValidationLimits::default();
        limits.max_manifest_size = limits.max_file_size + 1;
        assert_eq!(
            limits.validate().unwrap_err().code(),
            ErrorCode::ConfigInvalid
        );

        let limits = ValidationLimits {
            max_signature_size: 64,
            ..Default::default()
        };
        assert_eq!(
            limits.validate().unwrap_err().code(),
            ErrorCode::ConfigInvalid
        );

        let limits = ValidationLimits {
            max_path_length: 12,
            ..Default::default()
        };
        assert_eq!(
            limits.validate().unwrap_err().code(),
            ErrorCode::ConfigInvalid
        );
    }

    #[test]
    fn validates_runtime_limits_and_signature_policies() {
        let runtime = RuntimeLimits {
            max_memory_pages: 65_537,
            ..Default::default()
        };
        assert_eq!(
            runtime.validate().unwrap_err().code(),
            ErrorCode::ConfigInvalid
        );

        let pinned_empty = SignaturePolicy::Pinned {
            trusted_public_keys: Vec::new(),
        };
        assert_eq!(
            pinned_empty.validate().unwrap_err().code(),
            ErrorCode::ConfigInvalid
        );

        let valid_key = STANDARD.encode([1u8; 32]);
        let pinned_ok = SignaturePolicy::Pinned {
            trusted_public_keys: vec![valid_key],
        };
        assert!(pinned_ok.validate().is_ok());

        let bad_tofu = SignaturePolicy::Tofu {
            pinned_fingerprint: Some("NOT_HEX".to_owned()),
        };
        assert_eq!(
            bad_tofu.validate().unwrap_err().code(),
            ErrorCode::ConfigInvalid
        );
    }
}
