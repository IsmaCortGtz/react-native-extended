//! Manifest data models, schema checks, path normalization, and SemVer compatibility checks.

use std::collections::{BTreeMap, HashSet};

use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{ErrorCode, RnxError};

/// Supported manifest schema version.
pub const SUPPORTED_MANIFEST_VERSION: u64 = 1;
/// Reserved archive path for the extension manifest.
pub const MANIFEST_ENTRY_PATH: &str = "manifest.json";
/// Reserved archive path for the optional Ed25519 manifest signature.
pub const SIGNATURE_ENTRY_PATH: &str = "manifest.sig";

/// ABI v1 payload codec (`docs/spec/abi.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Codec {
    /// Zero-serialization raw binary bytes.
    Raw,
    /// Structured binary MessagePack payload.
    Msgpack,
    /// Universal UTF-8 JSON payload.
    #[default]
    Json,
}

/// Static asset entry declared in `manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssetEntry {
    /// Normalized relative POSIX archive path.
    pub path: String,
    /// Lowercase hexadecimal SHA-256 digest (64 characters).
    pub sha256: String,
    /// Exact uncompressed byte size.
    pub size: u64,
    /// Optional MIME type hint.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
}

/// Isolated WASM function entry declared in `manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FunctionEntry {
    /// Unique function name within the extension.
    pub name: String,
    /// Normalized relative POSIX archive path ending in `.wasm`.
    pub path: String,
    /// Lowercase hexadecimal SHA-256 digest (64 characters).
    pub sha256: String,
    /// Exact uncompressed byte size (at least 8 bytes for the WASM header).
    pub size: u64,
    /// Default codec when `input_codec` or `output_codec` is omitted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codec: Option<Codec>,
    /// Optional override codec for request payloads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_codec: Option<Codec>,
    /// Optional override codec for response payloads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_codec: Option<Codec>,
    /// Optional per-function permission subset. `None` inherits root permissions; `Some([])`
    /// grants zero permissions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permissions: Option<Vec<String>>,
    /// Hint indicating the module invokes async host functions.
    #[serde(default)]
    pub uses_async_host_calls: bool,
    /// Optional short human-readable description.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl FunctionEntry {
    /// Returns the effective request payload codec.
    #[must_use]
    pub fn effective_input_codec(&self) -> Codec {
        self.input_codec.or(self.codec).unwrap_or(Codec::Json)
    }

    /// Returns the effective response payload codec.
    #[must_use]
    pub fn effective_output_codec(&self) -> Codec {
        self.output_codec.or(self.codec).unwrap_or(Codec::Json)
    }

    /// Returns the effective permission slice for this function given root `permissions`.
    #[must_use]
    pub fn effective_permissions<'a>(&'a self, root_permissions: &'a [String]) -> &'a [String] {
        self.permissions.as_deref().unwrap_or(root_permissions)
    }
}

/// Extension manifest matching `docs/spec/manifest.schema.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    /// Schema version (must equal `1`).
    pub manifest_version: u64,
    /// Globally unique extension identifier.
    pub id: String,
    /// Human-readable display name.
    pub name: String,
    /// Strict SemVer 2.0.0 version string.
    pub version: String,
    /// Author or organization publishing the extension.
    pub author: String,
    /// SemVer requirement for `react-native-extended`.
    pub required_library_version: String,
    /// SemVer requirement for the host app.
    pub required_app_version: String,
    /// Optional extension description.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Optional homepage URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    /// Optional source repository URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    /// Optional license identifier or name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    /// Optional searchable keywords.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keywords: Option<Vec<String>>,
    /// Optional icon asset path (must reference an entry in `assets`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Top-level capability declarations.
    #[serde(default)]
    pub permissions: Vec<String>,
    /// Declared static asset files.
    #[serde(default)]
    pub assets: Vec<AssetEntry>,
    /// Declared isolated WASM functions.
    #[serde(default)]
    pub functions: Vec<FunctionEntry>,
    /// Optional app-defined metadata object.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<BTreeMap<String, Value>>,
}

impl Manifest {
    /// Parses UTF-8 JSON bytes and enforces all schema and cross-field rules from
    /// `docs/spec/manifest.schema.json` and `docs/spec/README.md`.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorCode::ManifestInvalidJson`], [`ErrorCode::ManifestSchemaViolation`],
    /// [`ErrorCode::ManifestUnsupportedVersion`], or [`ErrorCode::ManifestInvalidPermission`].
    pub fn parse_and_validate(raw_bytes: &[u8]) -> Result<Self, RnxError> {
        let text = std::str::from_utf8(raw_bytes).map_err(|err| {
            RnxError::new(
                ErrorCode::ManifestInvalidJson,
                format!("manifest.json is not valid UTF-8: {err}"),
            )
            .with_detail("reason", "invalid UTF-8")
        })?;
        let value: Value = serde_json::from_str(text).map_err(|err| {
            RnxError::new(
                ErrorCode::ManifestInvalidJson,
                format!("manifest.json is not valid JSON: {err}"),
            )
            .with_detail("reason", err.to_string())
        })?;
        let obj = value
            .as_object()
            .ok_or_else(|| schema_error("root", "manifest.json must be a JSON object"))?;

        match obj.get("manifestVersion") {
            Some(Value::Number(num)) => match num.as_u64() {
                Some(SUPPORTED_MANIFEST_VERSION) => {}
                Some(other) => {
                    return Err(RnxError::new(
                        ErrorCode::ManifestUnsupportedVersion,
                        format!("Unsupported manifestVersion {other}; expected 1"),
                    )
                    .with_detail("version", other));
                }
                None => {
                    if let Some(signed) = num.as_i64() {
                        return Err(RnxError::new(
                            ErrorCode::ManifestUnsupportedVersion,
                            format!("Unsupported manifestVersion {signed}; expected 1"),
                        )
                        .with_detail("version", signed));
                    }
                    return Err(schema_error(
                        "manifestVersion",
                        "manifestVersion must be integer 1",
                    ));
                }
            },
            _ => {
                return Err(schema_error(
                    "manifestVersion",
                    "missing or non-integer manifestVersion",
                ));
            }
        }

        let manifest: Self = serde_json::from_value(value).map_err(|err| {
            schema_error("manifest", &format!("failed schema deserialization: {err}"))
        })?;
        manifest.validate_semantics()?;
        Ok(manifest)
    }

    /// Checks `requiredLibraryVersion` and `requiredAppVersion` against the running versions.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorCode::ManifestIncompatibleLibraryVersion`] or
    /// [`ErrorCode::ManifestIncompatibleAppVersion`] if requirements are not satisfied, or
    /// [`ErrorCode::ManifestSchemaViolation`] if a requirement string is invalid SemVer.
    pub fn check_compatibility(
        &self,
        library_version: &Version,
        app_version: &Version,
    ) -> Result<(), RnxError> {
        let lib_req = parse_semver_req("requiredLibraryVersion", &self.required_library_version)?;
        if !lib_req.matches(library_version) {
            return Err(RnxError::new(
                ErrorCode::ManifestIncompatibleLibraryVersion,
                format!(
                    "Extension requires library version '{lib_req}', current is '{library_version}'"
                ),
            )
            .with_detail("required", self.required_library_version.as_str())
            .with_detail("actual", library_version.to_string()));
        }

        let app_req = parse_semver_req("requiredAppVersion", &self.required_app_version)?;
        if !app_req.matches(app_version) {
            return Err(RnxError::new(
                ErrorCode::ManifestIncompatibleAppVersion,
                format!("Extension requires app version '{app_req}', current is '{app_version}'"),
            )
            .with_detail("required", self.required_app_version.as_str())
            .with_detail("actual", app_version.to_string()));
        }

        Ok(())
    }

    fn validate_semantics(&self) -> Result<(), RnxError> {
        if !is_valid_id(&self.id) {
            return Err(schema_error(
                "id",
                "must be 3..=128 chars matching ^[a-z0-9]+([._-][a-z0-9]+)*$",
            ));
        }
        validate_bounded_non_empty("name", &self.name, 128)?;
        validate_bounded_non_empty("author", &self.author, 128)?;
        if self.version.len() < 5
            || self.version.len() > 128
            || Version::parse(&self.version).is_err()
        {
            return Err(schema_error(
                "version",
                "must be a strict SemVer 2.0.0 version string",
            ));
        }
        let _ = parse_semver_req("requiredLibraryVersion", &self.required_library_version)?;
        let _ = parse_semver_req("requiredAppVersion", &self.required_app_version)?;

        if let Some(description) = &self.description
            && description.len() > 1024
        {
            return Err(schema_error(
                "description",
                "exceeds maximum length of 1024",
            ));
        }
        if let Some(homepage) = &self.homepage {
            validate_uri("homepage", homepage, 512)?;
        }
        if let Some(repository) = &self.repository {
            validate_uri("repository", repository, 512)?;
        }
        if let Some(license) = &self.license
            && license.len() > 64
        {
            return Err(schema_error("license", "exceeds maximum length of 64"));
        }
        if let Some(keywords) = &self.keywords {
            if keywords.len() > 16 {
                return Err(schema_error("keywords", "must contain at most 16 items"));
            }
            let mut seen_kw = HashSet::with_capacity(keywords.len());
            for kw in keywords {
                validate_bounded_non_empty("keywords", kw, 32)?;
                if !seen_kw.insert(kw.as_str()) {
                    return Err(schema_error("keywords", "keywords must be unique"));
                }
            }
        }

        let mut root_perms = HashSet::with_capacity(self.permissions.len());
        for perm in &self.permissions {
            if !is_valid_permission(perm) {
                return Err(permission_error(
                    "*",
                    perm,
                    "invalid permission identifier format",
                ));
            }
            if !root_perms.insert(perm.as_str()) {
                return Err(schema_error("permissions", "permissions must be unique"));
            }
        }

        let mut seen_paths = HashSet::with_capacity(self.assets.len() + self.functions.len());
        let mut asset_paths = HashSet::with_capacity(self.assets.len());
        for asset in &self.assets {
            validate_declared_path("assets.path", &asset.path, false)?;
            if !is_valid_sha256_hex(&asset.sha256) {
                return Err(schema_error(
                    "assets.sha256",
                    "must be a 64-character lowercase hex SHA-256 digest",
                ));
            }
            if let Some(mime) = &asset.mime_type {
                validate_bounded_non_empty("assets.mimeType", mime, 128)?;
            }
            if !seen_paths.insert(asset.path.as_str()) {
                return Err(schema_error(
                    "assets.path",
                    &format!("duplicate declared path '{}'", asset.path),
                ));
            }
            asset_paths.insert(asset.path.as_str());
        }

        let mut fn_names = HashSet::with_capacity(self.functions.len());
        for func in &self.functions {
            if !is_valid_function_name(&func.name) {
                return Err(schema_error(
                    "functions.name",
                    &format!("invalid function name '{}'", func.name),
                ));
            }
            if !fn_names.insert(func.name.as_str()) {
                return Err(schema_error(
                    "functions.name",
                    &format!("duplicate function name '{}'", func.name),
                ));
            }
            validate_declared_path("functions.path", &func.path, true)?;
            if !is_valid_sha256_hex(&func.sha256) {
                return Err(schema_error(
                    "functions.sha256",
                    "must be a 64-character lowercase hex SHA-256 digest",
                ));
            }
            if func.size < 8 {
                return Err(schema_error(
                    "functions.size",
                    "must be at least 8 bytes for a valid WASM module",
                ));
            }
            if let Some(desc) = &func.description
                && desc.len() > 256
            {
                return Err(schema_error(
                    "functions.description",
                    "exceeds maximum length of 256",
                ));
            }
            if !seen_paths.insert(func.path.as_str()) {
                return Err(schema_error(
                    "functions.path",
                    &format!("duplicate declared path '{}'", func.path),
                ));
            }
            if let Some(fn_perms) = &func.permissions {
                let mut seen_fn_perms = HashSet::with_capacity(fn_perms.len());
                for perm in fn_perms {
                    if !is_valid_permission(perm) {
                        return Err(permission_error(
                            &func.name,
                            perm,
                            "invalid permission identifier format",
                        ));
                    }
                    if !seen_fn_perms.insert(perm.as_str()) {
                        return Err(schema_error(
                            "functions.permissions",
                            "function permissions must be unique",
                        ));
                    }
                    if !root_perms.contains(perm.as_str()) {
                        return Err(permission_error(
                            &func.name,
                            perm,
                            "function permission must be declared in root permissions",
                        ));
                    }
                }
            }
        }

        if let Some(icon) = &self.icon {
            validate_declared_path("icon", icon, false)?;
            if !asset_paths.contains(icon.as_str()) {
                return Err(schema_error(
                    "icon",
                    &format!("icon path '{icon}' must match an entry in assets"),
                ));
            }
        }

        Ok(())
    }
}

/// Validates a normalized relative POSIX archive path against Zip Slip and control characters.
///
/// # Errors
///
/// Returns [`ErrorCode::ZipSlipPathRejected`] if the path is empty, absolute, contains `\`,
/// null bytes, ASCII control chars, a Windows drive prefix, empty segments, `.`, or `..`.
pub fn validate_archive_path(path: &str) -> Result<(), RnxError> {
    if path.is_empty()
        || path.starts_with('/')
        || path.ends_with('/')
        || path.contains('\\')
        || path.bytes().any(|b| b < 0x20 || b == 0x7f)
        || has_windows_drive_prefix(path)
    {
        return Err(zip_slip_error(path));
    }

    for segment in path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(zip_slip_error(path));
        }
    }

    Ok(())
}

fn has_windows_drive_prefix(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn zip_slip_error(path: &str) -> RnxError {
    RnxError::new(
        ErrorCode::ZipSlipPathRejected,
        format!("Rejected unsafe archive path '{path}'"),
    )
    .with_detail("path", path)
}

fn schema_error(field: &str, reason: &str) -> RnxError {
    RnxError::new(
        ErrorCode::ManifestSchemaViolation,
        format!("Manifest validation failed for '{field}': {reason}"),
    )
    .with_detail("field", field)
    .with_detail("reason", reason)
}

fn permission_error(function: &str, permission: &str, reason: &str) -> RnxError {
    RnxError::new(
        ErrorCode::ManifestInvalidPermission,
        format!("Invalid permission '{permission}' for function '{function}': {reason}"),
    )
    .with_detail("function", function)
    .with_detail("permission", permission)
}

fn parse_semver_req(field: &str, value: &str) -> Result<VersionReq, RnxError> {
    if value.is_empty() || value.len() > 128 {
        return Err(schema_error(field, "must be 1..=128 characters long"));
    }
    VersionReq::parse(value)
        .map_err(|err| schema_error(field, &format!("invalid SemVer req: {err}")))
}

fn validate_bounded_non_empty(field: &str, value: &str, max_len: usize) -> Result<(), RnxError> {
    if value.is_empty() || value.len() > max_len {
        return Err(schema_error(
            field,
            &format!("must be 1..={max_len} characters long"),
        ));
    }
    Ok(())
}

fn validate_uri(field: &str, value: &str, max_len: usize) -> Result<(), RnxError> {
    if value.is_empty() || value.len() > max_len || value.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return Err(schema_error(field, "must be a valid bounded URI"));
    }
    let Some((scheme, rest)) = value.split_once("://") else {
        return Err(schema_error(field, "must be a valid URI with scheme"));
    };
    if scheme.is_empty()
        || !scheme.as_bytes()[0].is_ascii_alphabetic()
        || !scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        || rest.is_empty()
    {
        return Err(schema_error(field, "must be a valid URI with scheme"));
    }
    Ok(())
}

fn validate_declared_path(field: &str, path: &str, require_wasm: bool) -> Result<(), RnxError> {
    validate_archive_path(path).map_err(|_| {
        schema_error(
            field,
            &format!("'{path}' is not a valid relative POSIX path"),
        )
    })?;
    if path.len() > 256 || !is_valid_manifest_path(path) {
        return Err(schema_error(
            field,
            &format!("'{path}' does not match manifest relativePath pattern"),
        ));
    }
    if require_wasm && (path.len() < 6 || !path.ends_with(".wasm")) {
        return Err(schema_error(
            field,
            &format!("'{path}' must end in '.wasm'"),
        ));
    }
    if path == MANIFEST_ENTRY_PATH || path == SIGNATURE_ENTRY_PATH {
        return Err(schema_error(
            field,
            &format!("'{path}' is reserved and cannot be declared"),
        ));
    }
    Ok(())
}

fn is_valid_id(id: &str) -> bool {
    if id.len() < 3 || id.len() > 128 {
        return false;
    }
    let mut prev_sep = true;
    for byte in id.bytes() {
        if byte.is_ascii_lowercase() || byte.is_ascii_digit() {
            prev_sep = false;
        } else if matches!(byte, b'.' | b'_' | b'-') && !prev_sep {
            prev_sep = true;
        } else {
            return false;
        }
    }
    !prev_sep
}

fn is_valid_permission(perm: &str) -> bool {
    if perm.is_empty() || perm.len() > 128 {
        return false;
    }
    for segment in perm.split('.') {
        let bytes = segment.as_bytes();
        if bytes.is_empty() || !bytes[0].is_ascii_lowercase() {
            return false;
        }
        if !bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
        {
            return false;
        }
    }
    true
}

fn is_valid_sha256_hex(hex: &str) -> bool {
    hex.len() == 64
        && hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_valid_function_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    if !(bytes[0].is_ascii_alphabetic() || bytes[0] == b'_') {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// Matches `^(\.?[A-Za-z0-9_-][A-Za-z0-9._-]*)(/\.?[A-Za-z0-9_-][A-Za-z0-9._-]*)*$`.
fn is_valid_manifest_path(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    for segment in path.split('/') {
        let bytes = segment.as_bytes();
        if bytes.is_empty() {
            return false;
        }
        let start = usize::from(bytes[0] == b'.');
        if start >= bytes.len() {
            return false;
        }
        let first = bytes[start];
        if !(first.is_ascii_alphanumeric() || matches!(first, b'_' | b'-')) {
            return false;
        }
        if !bytes[start + 1..]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn sample_manifest() -> Value {
        json!({
            "manifestVersion": 1,
            "id": "com.example.demo",
            "name": "Demo",
            "version": "1.2.3",
            "author": "Example Org",
            "requiredLibraryVersion": "^0.1.0",
            "requiredAppVersion": ">=1.0.0, <2.0.0",
            "icon": "assets/icon.png",
            "permissions": ["storage.read", "network.fetch"],
            "assets": [{
                "path": "assets/icon.png",
                "sha256": "a".repeat(64),
                "size": 12
            }],
            "functions": [{
                "name": "echo",
                "path": "wasm/echo.wasm",
                "sha256": "b".repeat(64),
                "size": 16,
                "codec": "raw",
                "permissions": ["storage.read"]
            }]
        })
    }

    #[test]
    fn parses_valid_manifest_and_checks_semver_compatibility() {
        let bytes = serde_json::to_vec(&sample_manifest()).expect("serialize sample");
        let manifest = Manifest::parse_and_validate(&bytes).expect("valid manifest");
        assert_eq!(manifest.id, "com.example.demo");
        assert_eq!(manifest.functions[0].effective_input_codec(), Codec::Raw);
        assert_eq!(manifest.functions[0].effective_output_codec(), Codec::Raw);
        assert_eq!(
            manifest.functions[0].effective_permissions(&manifest.permissions),
            &["storage.read"]
        );

        let ok_lib = Version::parse("0.1.5").unwrap();
        let ok_app = Version::parse("1.4.0").unwrap();
        assert!(manifest.check_compatibility(&ok_lib, &ok_app).is_ok());

        let bad_lib = Version::parse("0.2.0").unwrap();
        assert_eq!(
            manifest
                .check_compatibility(&bad_lib, &ok_app)
                .unwrap_err()
                .code(),
            ErrorCode::ManifestIncompatibleLibraryVersion
        );

        let bad_app = Version::parse("2.0.0").unwrap();
        assert_eq!(
            manifest
                .check_compatibility(&ok_lib, &bad_app)
                .unwrap_err()
                .code(),
            ErrorCode::ManifestIncompatibleAppVersion
        );
    }

    #[test]
    fn rejects_invalid_json_unsupported_version_and_unknown_fields() {
        assert_eq!(
            Manifest::parse_and_validate(b"{not json")
                .unwrap_err()
                .code(),
            ErrorCode::ManifestInvalidJson
        );

        let mut v2 = sample_manifest();
        v2["manifestVersion"] = json!(2);
        assert_eq!(
            Manifest::parse_and_validate(&serde_json::to_vec(&v2).unwrap())
                .unwrap_err()
                .code(),
            ErrorCode::ManifestUnsupportedVersion
        );

        let mut unknown = sample_manifest();
        unknown["extraField"] = json!(true);
        assert_eq!(
            Manifest::parse_and_validate(&serde_json::to_vec(&unknown).unwrap())
                .unwrap_err()
                .code(),
            ErrorCode::ManifestSchemaViolation
        );
    }

    #[test]
    fn rejects_bad_semver_reserved_paths_duplicates_and_permission_escalation() {
        let mut bad_ver = sample_manifest();
        bad_ver["version"] = json!("1.2");
        assert_eq!(
            Manifest::parse_and_validate(&serde_json::to_vec(&bad_ver).unwrap())
                .unwrap_err()
                .code(),
            ErrorCode::ManifestSchemaViolation
        );

        let mut reserved = sample_manifest();
        reserved["assets"][0]["path"] = json!("manifest.sig");
        reserved["icon"] = json!("manifest.sig");
        assert_eq!(
            Manifest::parse_and_validate(&serde_json::to_vec(&reserved).unwrap())
                .unwrap_err()
                .code(),
            ErrorCode::ManifestSchemaViolation
        );

        let mut esc = sample_manifest();
        esc["functions"][0]["permissions"] = json!(["fs.write"]);
        assert_eq!(
            Manifest::parse_and_validate(&serde_json::to_vec(&esc).unwrap())
                .unwrap_err()
                .code(),
            ErrorCode::ManifestInvalidPermission
        );

        let mut bad_icon = sample_manifest();
        bad_icon["icon"] = json!("assets/missing.png");
        assert_eq!(
            Manifest::parse_and_validate(&serde_json::to_vec(&bad_icon).unwrap())
                .unwrap_err()
                .code(),
            ErrorCode::ManifestSchemaViolation
        );
    }

    #[test]
    fn archive_path_validator_blocks_zip_slip_vectors() {
        for ok in ["manifest.json", "assets/icon.png", ".hidden/a..b.txt"] {
            assert!(validate_archive_path(ok).is_ok(), "expected valid: {ok}");
        }
        for bad in [
            "",
            "/etc/passwd",
            "assets/",
            "../evil.txt",
            "assets/../evil.txt",
            "assets/./evil.txt",
            "assets//evil.txt",
            "assets\\evil.txt",
            "assets/foo\0bar",
            "C:/windows/system32",
        ] {
            assert_eq!(
                validate_archive_path(bad).unwrap_err().code(),
                ErrorCode::ZipSlipPathRejected,
                "expected rejection for: {bad:?}"
            );
        }
    }
}
