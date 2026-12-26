//! Typed error catalog aligned with `docs/spec/errors.md`.

use std::collections::BTreeMap;
use std::fmt;

use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};
use serde_json::Value;

/// Top-level category for every [`ErrorCode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ErrorCategory {
    /// Archive parsing, structural checks, and anti-zip-bomb limits (`1000..=1099`).
    Zip,
    /// Manifest parsing, schema, SemVer, and integrity checks (`1100..=1199`).
    Manifest,
    /// Ed25519 manifest signature verification (`1200..=1299`).
    Signature,
    /// WASM compilation, ABI framing, resource caps, and permissions (`1300..=1399`).
    Wasm,
    /// Installation lifecycle, storage, and cancellation (`1400..=1499`).
    Lifecycle,
    /// Remote repository discovery and download errors (`1500..=1599`).
    Repository,
    /// Configuration validation and internal invariants (`1600..=1699`).
    Config,
}

/// Stable error identifier matching `docs/spec/errors.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    /// Corrupt archive structure, missing EOCD, invalid deflate stream, or CRC-32 mismatch.
    ZipInvalidArchive,
    /// Encrypted ZIP entries are disallowed.
    ZipEncryptedNotAllowed,
    /// Compression method is neither `Stored` (`0`) nor `Deflate` (`8`).
    ZipUnsupportedCompression,
    /// Path violates anti-Zip-Slip normalization rules.
    ZipSlipPathRejected,
    /// Unix symbolic link entry rejected.
    ZipSymlinkRejected,
    /// Two entries normalize to the same path.
    ZipDuplicateEntry,
    /// Local File Header disagrees with Central Directory.
    ZipHeaderDiscrepancy,
    /// Input `.zip` file exceeds `maxZipSize`.
    ZipArchiveSizeLimitExceeded,
    /// Streamed entry exceeds `maxFileSize`.
    ZipEntrySizeLimitExceeded,
    /// Cumulative streamed decompressed bytes exceed `maxTotalUncompressedSize`.
    ZipTotalSizeLimitExceeded,
    /// Entry count exceeds `maxEntries`.
    ZipEntryCountLimitExceeded,
    /// Decompressed-to-compressed ratio exceeds `maxCompressionRatio`.
    ZipCompressionRatioExceeded,
    /// Entry path byte length exceeds `maxPathLength`.
    ZipPathLengthLimitExceeded,
    /// `manifest.json` or `manifest.sig` exceeds configured size ceiling.
    ZipManifestSizeLimitExceeded,

    /// Root `manifest.json` entry is absent.
    ManifestMissing,
    /// `manifest.json` is not valid UTF-8 or valid JSON.
    ManifestInvalidJson,
    /// `manifest.json` violates `manifest.schema.json` or cross-field rules.
    ManifestSchemaViolation,
    /// `manifestVersion` is not supported (expected `1`).
    ManifestUnsupportedVersion,
    /// Current library version does not satisfy `requiredLibraryVersion`.
    ManifestIncompatibleLibraryVersion,
    /// Host app version does not satisfy `requiredAppVersion`.
    ManifestIncompatibleAppVersion,
    /// Invalid permission identifier or function permission outside root set.
    ManifestInvalidPermission,
    /// Streamed SHA-256 digest or exact size disagrees with `manifest.json`.
    IntegrityHashMismatch,
    /// Declared file is missing from the archive.
    IntegrityMissingFile,
    /// Undeclared file exists in the archive.
    IntegrityOrphanFile,

    /// Required `manifest.sig` is missing under active policy.
    SignatureMissing,
    /// `manifest.sig` failed JSON parsing, schema validation, or base64 decoding.
    SignatureInvalidFormat,
    /// Ed25519 signature verification failed over `manifest.json` bytes.
    SignatureInvalid,
    /// Signer public key is not trusted under `pinned` policy.
    SignatureKeyNotTrusted,
    /// Upgrade public key fingerprint changed under `tofu` policy.
    SignatureKeyMismatch,

    /// Module bytes failed WebAssembly validation or header check.
    WasmInvalidModule,
    /// Module memory limits missing or exceeded.
    WasmMemoryLimitExceeded,
    /// Module compilation failed.
    WasmCompilationFailed,
    /// Module instantiation failed.
    WasmInstantiationFailed,
    /// Exported `rnx_abi_version()` returned an unsupported version.
    AbiUnsupportedVersion,
    /// ABI envelope header is truncated or malformed.
    AbiMalformedEnvelope,
    /// Guest `rnx_alloc` returned `0` or out-of-bounds offset.
    AbiAllocFailed,
    /// Request or response payload exceeds `maxPayloadBytes`.
    AbiPayloadTooLarge,
    /// Payload failed UTF-8, JSON, or MessagePack codec processing.
    AbiCodecError,
    /// Execution exhausted fuel metering budget.
    WasmOutOfFuel,
    /// Execution exceeded timeout budget.
    WasmTimeout,
    /// Unauthorized host import or dynamic permission denial.
    PermissionDenied,
    /// Guest trapped during execution.
    WasmTrap,
    /// Guest returned a `Response Error` envelope.
    WasmGuestError,
    /// Host function handler failed.
    HostFunctionError,

    /// Caller or callback aborted the operation.
    OperationAborted,
    /// Extension ID is already installed without upgrade semantics.
    ExtensionAlreadyInstalled,
    /// Extension ID is not registered.
    ExtensionNotFound,
    /// Extension is disabled.
    ExtensionDisabled,
    /// Candidate version is lower than installed version.
    ExtensionDowngradeRejected,
    /// Host rejected newly requested upgrade permissions.
    ExtensionPermissionUpgradeRejected,
    /// Function name not declared in manifest.
    FunctionNotFound,
    /// Asset path not declared in manifest or missing on storage.
    AssetNotFound,
    /// Filesystem, OPFS, or IndexedDB I/O error.
    StorageIoError,
    /// Persisted state or `verifyOnLoad` check failed integrity verification.
    StorageCorrupted,

    /// Repository ID is not registered.
    RepoNotFound,
    /// URL template contains an unresolved or invalid placeholder.
    RepoTemplateError,
    /// Network request failed while contacting repository.
    RepoNetworkError,
    /// Remote `repository.json` failed validation.
    RepoInvalidIndex,
    /// Streamed download exceeded size limit.
    RepoDownloadLimitExceeded,
    /// Downloaded archive SHA-256 mismatched `release.sha256`.
    RepoPackageHashMismatch,

    /// Invalid configuration or inconsistent limit relationships.
    ConfigInvalid,
    /// Unexpected internal invariant violation.
    InternalError,
}

impl ErrorCode {
    /// Returns the canonical numeric code defined in `docs/spec/errors.md`.
    #[must_use]
    pub const fn numeric_code(self) -> u16 {
        match self {
            Self::ZipInvalidArchive => 1001,
            Self::ZipEncryptedNotAllowed => 1002,
            Self::ZipUnsupportedCompression => 1003,
            Self::ZipSlipPathRejected => 1004,
            Self::ZipSymlinkRejected => 1005,
            Self::ZipDuplicateEntry => 1006,
            Self::ZipHeaderDiscrepancy => 1007,
            Self::ZipArchiveSizeLimitExceeded => 1008,
            Self::ZipEntrySizeLimitExceeded => 1009,
            Self::ZipTotalSizeLimitExceeded => 1010,
            Self::ZipEntryCountLimitExceeded => 1011,
            Self::ZipCompressionRatioExceeded => 1012,
            Self::ZipPathLengthLimitExceeded => 1013,
            Self::ZipManifestSizeLimitExceeded => 1014,

            Self::ManifestMissing => 1101,
            Self::ManifestInvalidJson => 1102,
            Self::ManifestSchemaViolation => 1103,
            Self::ManifestUnsupportedVersion => 1104,
            Self::ManifestIncompatibleLibraryVersion => 1105,
            Self::ManifestIncompatibleAppVersion => 1106,
            Self::ManifestInvalidPermission => 1107,
            Self::IntegrityHashMismatch => 1108,
            Self::IntegrityMissingFile => 1109,
            Self::IntegrityOrphanFile => 1110,

            Self::SignatureMissing => 1201,
            Self::SignatureInvalidFormat => 1202,
            Self::SignatureInvalid => 1203,
            Self::SignatureKeyNotTrusted => 1204,
            Self::SignatureKeyMismatch => 1205,

            Self::WasmInvalidModule => 1301,
            Self::WasmMemoryLimitExceeded => 1302,
            Self::WasmCompilationFailed => 1303,
            Self::WasmInstantiationFailed => 1304,
            Self::AbiUnsupportedVersion => 1305,
            Self::AbiMalformedEnvelope => 1306,
            Self::AbiAllocFailed => 1307,
            Self::AbiPayloadTooLarge => 1308,
            Self::AbiCodecError => 1309,
            Self::WasmOutOfFuel => 1310,
            Self::WasmTimeout => 1311,
            Self::PermissionDenied => 1312,
            Self::WasmTrap => 1313,
            Self::WasmGuestError => 1314,
            Self::HostFunctionError => 1315,

            Self::OperationAborted => 1401,
            Self::ExtensionAlreadyInstalled => 1402,
            Self::ExtensionNotFound => 1403,
            Self::ExtensionDisabled => 1404,
            Self::ExtensionDowngradeRejected => 1405,
            Self::ExtensionPermissionUpgradeRejected => 1406,
            Self::FunctionNotFound => 1407,
            Self::AssetNotFound => 1408,
            Self::StorageIoError => 1409,
            Self::StorageCorrupted => 1410,

            Self::RepoNotFound => 1501,
            Self::RepoTemplateError => 1502,
            Self::RepoNetworkError => 1503,
            Self::RepoInvalidIndex => 1504,
            Self::RepoDownloadLimitExceeded => 1505,
            Self::RepoPackageHashMismatch => 1506,

            Self::ConfigInvalid => 1601,
            Self::InternalError => 1699,
        }
    }

    /// Returns the canonical `SCREAMING_SNAKE_CASE` identifier string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ZipInvalidArchive => "ZIP_INVALID_ARCHIVE",
            Self::ZipEncryptedNotAllowed => "ZIP_ENCRYPTED_NOT_ALLOWED",
            Self::ZipUnsupportedCompression => "ZIP_UNSUPPORTED_COMPRESSION",
            Self::ZipSlipPathRejected => "ZIP_SLIP_PATH_REJECTED",
            Self::ZipSymlinkRejected => "ZIP_SYMLINK_REJECTED",
            Self::ZipDuplicateEntry => "ZIP_DUPLICATE_ENTRY",
            Self::ZipHeaderDiscrepancy => "ZIP_HEADER_DISCREPANCY",
            Self::ZipArchiveSizeLimitExceeded => "ZIP_ARCHIVE_SIZE_LIMIT_EXCEEDED",
            Self::ZipEntrySizeLimitExceeded => "ZIP_ENTRY_SIZE_LIMIT_EXCEEDED",
            Self::ZipTotalSizeLimitExceeded => "ZIP_TOTAL_SIZE_LIMIT_EXCEEDED",
            Self::ZipEntryCountLimitExceeded => "ZIP_ENTRY_COUNT_LIMIT_EXCEEDED",
            Self::ZipCompressionRatioExceeded => "ZIP_COMPRESSION_RATIO_EXCEEDED",
            Self::ZipPathLengthLimitExceeded => "ZIP_PATH_LENGTH_LIMIT_EXCEEDED",
            Self::ZipManifestSizeLimitExceeded => "ZIP_MANIFEST_SIZE_LIMIT_EXCEEDED",

            Self::ManifestMissing => "MANIFEST_MISSING",
            Self::ManifestInvalidJson => "MANIFEST_INVALID_JSON",
            Self::ManifestSchemaViolation => "MANIFEST_SCHEMA_VIOLATION",
            Self::ManifestUnsupportedVersion => "MANIFEST_UNSUPPORTED_VERSION",
            Self::ManifestIncompatibleLibraryVersion => "MANIFEST_INCOMPATIBLE_LIBRARY_VERSION",
            Self::ManifestIncompatibleAppVersion => "MANIFEST_INCOMPATIBLE_APP_VERSION",
            Self::ManifestInvalidPermission => "MANIFEST_INVALID_PERMISSION",
            Self::IntegrityHashMismatch => "INTEGRITY_HASH_MISMATCH",
            Self::IntegrityMissingFile => "INTEGRITY_MISSING_FILE",
            Self::IntegrityOrphanFile => "INTEGRITY_ORPHAN_FILE",

            Self::SignatureMissing => "SIGNATURE_MISSING",
            Self::SignatureInvalidFormat => "SIGNATURE_INVALID_FORMAT",
            Self::SignatureInvalid => "SIGNATURE_INVALID",
            Self::SignatureKeyNotTrusted => "SIGNATURE_KEY_NOT_TRUSTED",
            Self::SignatureKeyMismatch => "SIGNATURE_KEY_MISMATCH",

            Self::WasmInvalidModule => "WASM_INVALID_MODULE",
            Self::WasmMemoryLimitExceeded => "WASM_MEMORY_LIMIT_EXCEEDED",
            Self::WasmCompilationFailed => "WASM_COMPILATION_FAILED",
            Self::WasmInstantiationFailed => "WASM_INSTANTIATION_FAILED",
            Self::AbiUnsupportedVersion => "ABI_UNSUPPORTED_VERSION",
            Self::AbiMalformedEnvelope => "ABI_MALFORMED_ENVELOPE",
            Self::AbiAllocFailed => "ABI_ALLOC_FAILED",
            Self::AbiPayloadTooLarge => "ABI_PAYLOAD_TOO_LARGE",
            Self::AbiCodecError => "ABI_CODEC_ERROR",
            Self::WasmOutOfFuel => "WASM_OUT_OF_FUEL",
            Self::WasmTimeout => "WASM_TIMEOUT",
            Self::PermissionDenied => "PERMISSION_DENIED",
            Self::WasmTrap => "WASM_TRAP",
            Self::WasmGuestError => "WASM_GUEST_ERROR",
            Self::HostFunctionError => "HOST_FUNCTION_ERROR",

            Self::OperationAborted => "OPERATION_ABORTED",
            Self::ExtensionAlreadyInstalled => "EXTENSION_ALREADY_INSTALLED",
            Self::ExtensionNotFound => "EXTENSION_NOT_FOUND",
            Self::ExtensionDisabled => "EXTENSION_DISABLED",
            Self::ExtensionDowngradeRejected => "EXTENSION_DOWNGRADE_REJECTED",
            Self::ExtensionPermissionUpgradeRejected => "EXTENSION_PERMISSION_UPGRADE_REJECTED",
            Self::FunctionNotFound => "FUNCTION_NOT_FOUND",
            Self::AssetNotFound => "ASSET_NOT_FOUND",
            Self::StorageIoError => "STORAGE_IO_ERROR",
            Self::StorageCorrupted => "STORAGE_CORRUPTED",

            Self::RepoNotFound => "REPO_NOT_FOUND",
            Self::RepoTemplateError => "REPO_TEMPLATE_ERROR",
            Self::RepoNetworkError => "REPO_NETWORK_ERROR",
            Self::RepoInvalidIndex => "REPO_INVALID_INDEX",
            Self::RepoDownloadLimitExceeded => "REPO_DOWNLOAD_LIMIT_EXCEEDED",
            Self::RepoPackageHashMismatch => "REPO_PACKAGE_HASH_MISMATCH",

            Self::ConfigInvalid => "CONFIG_INVALID",
            Self::InternalError => "INTERNAL_ERROR",
        }
    }

    /// Returns the error category corresponding to this code's numeric range.
    #[must_use]
    pub const fn category(self) -> ErrorCategory {
        match self.numeric_code() {
            1000..=1099 => ErrorCategory::Zip,
            1100..=1199 => ErrorCategory::Manifest,
            1200..=1299 => ErrorCategory::Signature,
            1300..=1399 => ErrorCategory::Wasm,
            1400..=1499 => ErrorCategory::Lifecycle,
            1500..=1599 => ErrorCategory::Repository,
            _ => ErrorCategory::Config,
        }
    }
}

/// Structured error returned across `rnx-core`, `rnx-ffi`, and `rnx-wasm`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RnxError {
    code: ErrorCode,
    message: String,
    details: BTreeMap<String, Value>,
}

impl RnxError {
    /// Creates a new error with the given code and human-readable English message.
    #[must_use]
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: BTreeMap::new(),
        }
    }

    /// Attaches a machine-readable detail entry matching `docs/spec/errors.md`.
    #[must_use]
    pub fn with_detail(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.details.insert(key.into(), value.into());
        self
    }

    /// Returns the typed [`ErrorCode`].
    #[must_use]
    pub const fn code(&self) -> ErrorCode {
        self.code
    }

    /// Returns the human-readable error message.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Returns optional structured error details.
    #[must_use]
    pub const fn details(&self) -> &BTreeMap<String, Value> {
        &self.details
    }
}

impl fmt::Display for RnxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} ({}): {}",
            self.code.as_str(),
            self.code.numeric_code(),
            self.message
        )
    }
}

impl std::error::Error for RnxError {}

impl Serialize for RnxError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let field_count = if self.details.is_empty() { 4 } else { 5 };
        let mut state = serializer.serialize_struct("RnxError", field_count)?;
        state.serialize_field("code", &self.code)?;
        state.serialize_field("numericCode", &self.code.numeric_code())?;
        state.serialize_field("category", &self.code.category())?;
        state.serialize_field("message", &self.message)?;
        if !self.details.is_empty() {
            state.serialize_field("details", &self.details)?;
        }
        state.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_error_matching_wire_spec_with_and_without_details() {
        let plain = RnxError::new(ErrorCode::ManifestMissing, "manifest.json not found");
        let plain_json = serde_json::to_value(&plain).expect("serialize plain error");
        assert_eq!(plain_json["code"], "MANIFEST_MISSING");
        assert_eq!(plain_json["numericCode"], 1101);
        assert_eq!(plain_json["category"], "manifest");
        assert_eq!(plain_json["message"], "manifest.json not found");
        assert!(plain_json.get("details").is_none());

        let detailed = RnxError::new(
            ErrorCode::ZipEntrySizeLimitExceeded,
            "Entry exceeded maxFileSize limit",
        )
        .with_detail("path", "assets/big.bin")
        .with_detail("limit", 10_485_760u64)
        .with_detail("actual", 10_485_761u64);
        let detailed_json = serde_json::to_value(&detailed).expect("serialize detailed error");
        assert_eq!(detailed_json["code"], "ZIP_ENTRY_SIZE_LIMIT_EXCEEDED");
        assert_eq!(detailed_json["numericCode"], 1009);
        assert_eq!(detailed_json["category"], "zip");
        assert_eq!(detailed_json["details"]["path"], "assets/big.bin");
        assert_eq!(detailed_json["details"]["limit"], 10_485_760);
        assert_eq!(detailed_json["details"]["actual"], 10_485_761);
    }

    #[test]
    fn error_categories_match_numeric_ranges() {
        assert_eq!(ErrorCode::ZipInvalidArchive.numeric_code(), 1001);
        assert_eq!(ErrorCode::ZipInvalidArchive.category(), ErrorCategory::Zip);
        assert_eq!(ErrorCode::ZipManifestSizeLimitExceeded.numeric_code(), 1014);
        assert_eq!(
            ErrorCode::IntegrityOrphanFile.category(),
            ErrorCategory::Manifest
        );
        assert_eq!(
            ErrorCode::SignatureKeyMismatch.category(),
            ErrorCategory::Signature
        );
        assert_eq!(ErrorCode::HostFunctionError.numeric_code(), 1315);
        assert_eq!(ErrorCode::HostFunctionError.category(), ErrorCategory::Wasm);
        assert_eq!(
            ErrorCode::StorageCorrupted.category(),
            ErrorCategory::Lifecycle
        );
        assert_eq!(
            ErrorCode::RepoPackageHashMismatch.category(),
            ErrorCategory::Repository
        );
        assert_eq!(ErrorCode::InternalError.numeric_code(), 1699);
        assert_eq!(ErrorCode::InternalError.category(), ErrorCategory::Config);
    }
}
