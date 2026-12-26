//! JSON wire DTOs, codec conversions, error serialization, and `file://` path normalization.

use std::path::PathBuf;

use rnx_core::config::{
    Preset, RuntimeLimits, SignaturePolicy, ValidationLimits, ValidationOptions,
};
use rnx_core::error::{ErrorCode, RnxError};
use rnx_core::manifest::{Codec, Manifest};
use rnx_core::runtime::cache::ModuleCacheKey;
use rnx_core::signature::SignatureVerification;
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Raw envelope codec byte (`0x00`).
pub const CODEC_RAW: u8 = 0;
/// MessagePack envelope codec byte (`0x01`).
pub const CODEC_MSGPACK: u8 = 1;
/// JSON envelope codec byte (`0x02`).
pub const CODEC_JSON: u8 = 2;

/// JSON validation options matching `rnx-wasm` wire format.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FfiValidationOptions {
    /// Host application SemVer string.
    pub app_version: String,
    /// Optional override for library SemVer string.
    pub library_version: Option<String>,
    /// Optional preset name.
    pub preset: Option<Preset>,
    /// Optional explicit validation limits override.
    pub limits: Option<ValidationLimits>,
    /// Optional Ed25519 signature policy override.
    pub signature_policy: Option<SignaturePolicy>,
}

/// JSON summary returned after streaming validation and extraction succeed.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FfiValidationSummary {
    /// Validated manifest.
    pub manifest: Manifest,
    /// Signature verification result.
    pub signature: SignatureVerification,
    /// Total decompressed bytes streamed across the package.
    pub total_uncompressed_bytes: u64,
    /// Total number of extracted files.
    pub processed_entries: usize,
}

/// JSON specification for registering a host function under `"rnx_host"`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FfiHostFunctionSpec {
    /// Host import name under `"rnx_host"`.
    pub name: String,
    /// Optional permission required to link and invoke the function.
    pub required_permission: Option<String>,
    /// Default codec advertised to callers.
    #[serde(default)]
    pub default_codec: Codec,
    /// Whether the host function resolves asynchronously.
    #[serde(default)]
    pub is_async: bool,
}

/// JSON key uniquely identifying a compiled `.wasm` module in cache.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FfiModuleCacheKey {
    /// Owning extension ID.
    pub extension_id: String,
    /// Function name within the extension manifest.
    pub function_name: String,
    /// Lowercase hex SHA-256 digest of the `.wasm` bytes.
    pub sha256: String,
}

/// JSON parameters describing an isolated WASM invocation.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FfiInvocationRequest {
    /// Calling extension identifier.
    pub extension_id: String,
    /// Effective permissions granted to this module.
    #[serde(default)]
    pub effective_permissions: Vec<String>,
    /// Request envelope codec.
    pub codec: Codec,
    /// Runtime resource limits and timeouts.
    #[serde(default)]
    pub limits: RuntimeLimits,
    /// Native mobile runtime defaults to `false` (Web requires explicit max).
    #[serde(default)]
    pub require_declared_memory_max: bool,
    /// Optional maximum host calls per invocation.
    pub max_host_calls: Option<u32>,
}

/// JSON metadata sent alongside every host call callback.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FfiHostCallMeta {
    /// Calling extension identifier.
    pub extension_id: String,
    /// Calling WASM function name.
    pub function_name: String,
    /// Target host function name under `"rnx_host"`.
    pub host_function: String,
    /// Envelope codec chosen by the guest.
    pub codec: Codec,
    /// Required permission associated with the host function, if any.
    pub required_permission: Option<String>,
}

/// JSON metadata returned upon successful invocation completion.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FfiOutputMeta {
    /// Response envelope codec.
    pub codec: Codec,
    /// Total fuel consumed during execution.
    pub fuel_consumed: u64,
    /// Number of host calls dispatched during execution.
    pub host_calls: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FfiErrorInput {
    code: Option<String>,
    message: String,
    details: Option<serde_json::Map<String, Value>>,
}

/// Converts a C codec identifier byte to a [`Codec`].
///
/// # Errors
///
/// Returns [`ErrorCode::AbiCodecError`] for unknown values.
pub fn codec_from_u8(value: u8) -> Result<Codec, RnxError> {
    match value {
        CODEC_RAW => Ok(Codec::Raw),
        CODEC_MSGPACK => Ok(Codec::Msgpack),
        CODEC_JSON => Ok(Codec::Json),
        _ => Err(RnxError::new(
            ErrorCode::AbiCodecError,
            format!("Unsupported codec identifier {value}"),
        )
        .with_detail("codec", value)
        .with_detail("reason", "expected 0 (raw), 1 (msgpack), or 2 (json)")),
    }
}

/// Converts a [`Codec`] to its C codec identifier byte.
#[must_use]
pub const fn codec_to_u8(codec: Codec) -> u8 {
    match codec {
        Codec::Raw => CODEC_RAW,
        Codec::Msgpack => CODEC_MSGPACK,
        Codec::Json => CODEC_JSON,
    }
}

/// Serializes an [`RnxError`] into canonical wire JSON matching `docs/spec/errors.md`.
#[must_use]
pub fn error_to_json(err: &RnxError) -> String {
    serde_json::to_string(err).unwrap_or_else(|_| {
        r#"{"code":"INTERNAL_ERROR","numericCode":1699,"category":"config","message":"Failed to serialize error"}"#.to_owned()
    })
}

/// Parses wire error JSON produced by JS/C++ host handlers back into an [`RnxError`].
#[must_use]
pub fn parse_error_json(raw: &str) -> RnxError {
    if let Ok(parsed) = serde_json::from_str::<FfiErrorInput>(raw) {
        let code = match parsed.code.as_deref() {
            Some("PERMISSION_DENIED") => ErrorCode::PermissionDenied,
            Some("OPERATION_ABORTED") => ErrorCode::OperationAborted,
            Some("WASM_TIMEOUT") => ErrorCode::WasmTimeout,
            Some("ABI_CODEC_ERROR") => ErrorCode::AbiCodecError,
            Some("ABI_PAYLOAD_TOO_LARGE") => ErrorCode::AbiPayloadTooLarge,
            _ => ErrorCode::HostFunctionError,
        };
        let mut err = RnxError::new(code, parsed.message);
        if let Some(details) = parsed.details {
            for (k, v) in details {
                err = err.with_detail(k, v);
            }
        }
        return err;
    }
    RnxError::new(
        ErrorCode::HostFunctionError,
        if raw.is_empty() {
            "Host function failed without message"
        } else {
            raw
        },
    )
}

/// Parses a JSON [`FfiValidationOptions`] document into [`ValidationOptions`].
///
/// # Errors
///
/// Returns [`ErrorCode::ConfigInvalid`] on malformed JSON or invalid SemVer strings.
pub fn parse_validation_options(options_json: &str) -> Result<ValidationOptions, RnxError> {
    let parsed: FfiValidationOptions = serde_json::from_str(options_json).map_err(|err| {
        RnxError::new(
            ErrorCode::ConfigInvalid,
            format!("Invalid validation options JSON: {err}"),
        )
        .with_detail("field", "optionsJson")
        .with_detail("reason", err.to_string())
    })?;
    let app_version = Version::parse(&parsed.app_version).map_err(|err| {
        RnxError::new(
            ErrorCode::ConfigInvalid,
            format!("Invalid appVersion '{}': {err}", parsed.app_version),
        )
        .with_detail("field", "appVersion")
        .with_detail("reason", err.to_string())
    })?;
    let mut opts = ValidationOptions::new(app_version);
    if let Some(lib_ver) = parsed.library_version {
        let parsed_lib = Version::parse(&lib_ver).map_err(|err| {
            RnxError::new(
                ErrorCode::ConfigInvalid,
                format!("Invalid libraryVersion '{lib_ver}': {err}"),
            )
            .with_detail("field", "libraryVersion")
            .with_detail("reason", err.to_string())
        })?;
        opts = opts.with_library_version(parsed_lib);
    }
    if let Some(preset) = parsed.preset {
        opts = opts.with_preset(preset);
    }
    if let Some(limits) = parsed.limits {
        opts = opts.with_limits(limits);
    }
    if let Some(policy) = parsed.signature_policy {
        opts = opts.with_signature_policy(policy);
    }
    opts.validate()?;
    Ok(opts)
}

/// Parses a JSON [`FfiModuleCacheKey`] into a [`ModuleCacheKey`].
///
/// # Errors
///
/// Returns [`ErrorCode::ConfigInvalid`] if the JSON is invalid.
pub fn parse_cache_key(key_json: &str) -> Result<ModuleCacheKey, RnxError> {
    let parsed: FfiModuleCacheKey = serde_json::from_str(key_json).map_err(|err| {
        RnxError::new(
            ErrorCode::ConfigInvalid,
            format!("Invalid module cache key JSON: {err}"),
        )
        .with_detail("field", "keyJson")
        .with_detail("reason", err.to_string())
    })?;
    Ok(ModuleCacheKey::new(
        parsed.extension_id,
        parsed.function_name,
        parsed.sha256,
    ))
}

/// Normalizes a filesystem path or `file://` URI into a [`PathBuf`].
///
/// Preserves raw filesystem paths untouched while stripping `file://localhost/` or `file://`
/// and percent-decoding UTF-8 bytes for `file://` URIs.
///
/// # Errors
///
/// Returns [`ErrorCode::ConfigInvalid`] if the input is empty, contains NUL bytes, or has
/// malformed percent-encoding / invalid UTF-8 in a `file://` URI.
pub fn normalize_file_path(raw: &str) -> Result<PathBuf, RnxError> {
    if raw.is_empty() {
        return Err(
            RnxError::new(ErrorCode::ConfigInvalid, "File path must not be empty")
                .with_detail("field", "path")
                .with_detail("reason", "empty path"),
        );
    }
    if raw.contains('\0') {
        return Err(RnxError::new(
            ErrorCode::ConfigInvalid,
            "File path must not contain NUL bytes",
        )
        .with_detail("field", "path")
        .with_detail("reason", "contains NUL byte"));
    }

    let path_str = if let Some(rest) = raw.strip_prefix("file://") {
        let stripped = if let Some(local) = rest.strip_prefix("localhost/") {
            format!("/{local}")
        } else if rest.starts_with('/') {
            rest.to_owned()
        } else {
            return Err(RnxError::new(
                ErrorCode::ConfigInvalid,
                format!("Unsupported file URI authority in '{raw}'"),
            )
            .with_detail("field", "path")
            .with_detail("reason", "expected file:/// or file://localhost/"));
        };
        let decoded = percent_decode(&stripped)?;
        if decoded.contains('\0') {
            return Err(RnxError::new(
                ErrorCode::ConfigInvalid,
                "Decoded file URI must not contain NUL bytes",
            )
            .with_detail("field", "path")
            .with_detail("reason", "decoded NUL byte"));
        }
        decoded
    } else {
        raw.to_owned()
    };

    Ok(PathBuf::from(path_str))
}

fn percent_decode(input: &str) -> Result<String, RnxError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0usize;
    while idx < bytes.len() {
        if bytes[idx] == b'%' {
            if idx + 2 >= bytes.len() {
                return Err(RnxError::new(
                    ErrorCode::ConfigInvalid,
                    format!("Truncated percent-encoding in file URI '{input}'"),
                )
                .with_detail("field", "path")
                .with_detail("reason", "truncated percent-encoding"));
            }
            let hi = hex_nibble(bytes[idx + 1]).ok_or_else(|| {
                RnxError::new(
                    ErrorCode::ConfigInvalid,
                    format!("Invalid percent-encoding in file URI '{input}'"),
                )
                .with_detail("field", "path")
                .with_detail("reason", "invalid hex digit")
            })?;
            let lo = hex_nibble(bytes[idx + 2]).ok_or_else(|| {
                RnxError::new(
                    ErrorCode::ConfigInvalid,
                    format!("Invalid percent-encoding in file URI '{input}'"),
                )
                .with_detail("field", "path")
                .with_detail("reason", "invalid hex digit")
            })?;
            out.push((hi << 4) | lo);
            idx += 3;
        } else {
            out.push(bytes[idx]);
            idx += 1;
        }
    }
    String::from_utf8(out).map_err(|err| {
        RnxError::new(
            ErrorCode::ConfigInvalid,
            format!("File URI decoded to invalid UTF-8: {err}"),
        )
        .with_detail("field", "path")
        .with_detail("reason", "invalid UTF-8")
    })
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
