//! OS private sandbox storage, atomic slot install/upgrade, `verifyOnLoad`, and `file://`
//! asset exposure for iOS and Android (`ADR-007`).

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use rnx_core::callbacks::AbortHandle;
use rnx_core::config::{RuntimeLimits, VerifyOnLoad};
use rnx_core::error::{ErrorCode, RnxError};
use rnx_core::manifest::{Codec, FunctionEntry, Manifest, validate_archive_path};
use rnx_core::runtime::cache::ModuleCacheKey;
use rnx_core::runtime::executor::InvocationOutput;
use rnx_core::signature::SignatureVerification;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::runtime::RuntimeState;
use crate::types::normalize_file_path;
use crate::validate::{bytes_to_hex_lower, validate_and_extract_file_sync, verify_file_sha256};

const REGISTRY_FILE: &str = "registry.json";
const EXTENSIONS_DIR: &str = "extensions";
const STAGING_DIR: &str = "staging";

static REGISTRY_LOCK: Mutex<()> = Mutex::new(());
static SLOT_SEQ: AtomicU64 = AtomicU64::new(1);

/// Persisted metadata matching TypeScript `InstalledExtensionRecord`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledExtensionRecord {
    /// Extension identifier.
    pub id: String,
    /// Human-readable extension name.
    pub name: String,
    /// SemVer version string.
    pub version: String,
    /// Active immutable slot directory name under `extensions/<sanitized_id>/`.
    pub active_slot: String,
    /// Whether the extension is enabled for execution.
    pub enabled: bool,
    /// Full validated manifest.
    pub manifest: Manifest,
    /// Signature verification result from installation.
    pub signature: SignatureVerification,
    /// Pinned TOFU public key fingerprint, if any.
    pub tofu_fingerprint: Option<String>,
    /// ISO-8601 UTC timestamp when initially installed.
    pub installed_at: String,
    /// ISO-8601 UTC timestamp when last installed or updated.
    pub updated_at: String,
    /// Optional repository or URI source tag.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ValidationSummaryInput {
    manifest: Manifest,
    signature: SignatureVerification,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstalledInvokeRequest {
    #[serde(default)]
    codec: Option<Codec>,
    #[serde(default)]
    limits: RuntimeLimits,
    #[serde(default)]
    require_declared_memory_max: bool,
    max_host_calls: Option<u32>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ForwardedInvokeRequest {
    extension_id: String,
    effective_permissions: Vec<String>,
    codec: Codec,
    limits: RuntimeLimits,
    require_declared_memory_max: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_host_calls: Option<u32>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CacheKeyJson {
    extension_id: String,
    function_name: String,
    sha256: String,
}

/// Parses a `verifyOnLoad` policy string (`"wasm-only"`, `"all"`, `"none"`).
///
/// # Errors
///
/// Returns [`ErrorCode::ConfigInvalid`] for unrecognized values.
pub fn parse_verify_on_load(raw: &str) -> Result<VerifyOnLoad, RnxError> {
    match raw {
        "wasm-only" | "" => Ok(VerifyOnLoad::WasmOnly),
        "all" => Ok(VerifyOnLoad::All),
        "none" => Ok(VerifyOnLoad::None),
        other => Err(RnxError::new(
            ErrorCode::ConfigInvalid,
            format!("Invalid verifyOnLoad mode '{other}'"),
        )
        .with_detail("field", "verifyOnLoad")
        .with_detail("reason", "expected 'wasm-only', 'all', or 'none'")),
    }
}

/// Atomically validates, extracts into a new immutable slot, and commits `zip_path` into
/// `<sandbox_root>/registry.json`.
///
/// On failure, the staging/new slot directory is completely removed and any previously installed
/// active slot remains untouched.
///
/// # Errors
///
/// Returns any validation, cancellation, or storage [`RnxError`].
pub fn install_from_file<F>(
    sandbox_root: &str,
    zip_path: &str,
    options_json: &str,
    source: Option<&str>,
    abort: &AbortHandle,
    on_event: F,
) -> Result<String, RnxError>
where
    F: FnMut(&str) -> bool,
{
    let root = normalize_file_path(sandbox_root)?;
    let staging = root.join(STAGING_DIR);
    fs::create_dir_all(&staging).map_err(|err| io_error("create staging dir", &staging, &err))?;

    let temp_slot_name = next_slot_name("tmp");
    let temp_dest = staging.join(&temp_slot_name);
    let summary_json = validate_and_extract_file_sync(
        zip_path,
        &staging.to_string_lossy(),
        &temp_dest.to_string_lossy(),
        options_json,
        abort,
        on_event,
    )?;

    let summary: ValidationSummaryInput = serde_json::from_str(&summary_json).map_err(|err| {
        let _ = fs::remove_dir_all(&temp_dest);
        RnxError::new(
            ErrorCode::InternalError,
            format!("Failed to parse validation summary: {err}"),
        )
    })?;

    commit_extracted_slot(&root, None, &temp_dest, summary, source)
}

/// Promotes an already-extracted staging directory strictly inside `<sandbox_root>/staging`
/// into an immutable active extension slot and updates `registry.json` atomically.
///
/// On failure, `staged_dir` (or the partially promoted slot) is removed so nothing leaks.
///
/// # Errors
///
/// Returns [`ErrorCode::ConfigInvalid`] if `staged_dir` escapes `<sandbox_root>/staging` or any
/// storage/serialization [`RnxError`].
pub fn commit_staged(
    sandbox_root: &str,
    runtime: Option<&RuntimeState>,
    staged_dir: &str,
    summary_json: &str,
    source: Option<&str>,
) -> Result<String, RnxError> {
    let root = normalize_file_path(sandbox_root)?;
    let staged_input = normalize_file_path(staged_dir)?;
    let checked_staged = ensure_within_staging(&root, &staged_input)?;

    let summary: ValidationSummaryInput = serde_json::from_str(summary_json).map_err(|err| {
        let _ = fs::remove_dir_all(&checked_staged);
        RnxError::new(
            ErrorCode::ConfigInvalid,
            format!("Failed to parse staged validation summary: {err}"),
        )
        .with_detail("field", "summaryJson")
        .with_detail("reason", err.to_string())
    })?;

    if !checked_staged.is_dir() {
        return Err(RnxError::new(
            ErrorCode::StorageIoError,
            format!(
                "Staged directory '{}' does not exist",
                checked_staged.display()
            ),
        )
        .with_detail("path", checked_staged.display().to_string()));
    }

    commit_extracted_slot(&root, runtime, &checked_staged, summary, source)
}

/// Removes a staged directory strictly inside `<sandbox_root>/staging`.
/// Idempotent when `staged_dir` has already been removed or promoted.
///
/// # Errors
///
/// Returns [`ErrorCode::ConfigInvalid`] if `staged_dir` escapes `<sandbox_root>/staging` or
/// [`ErrorCode::StorageIoError`] if deletion fails.
pub fn cleanup_staged(sandbox_root: &str, staged_dir: &str) -> Result<(), RnxError> {
    let root = normalize_file_path(sandbox_root)?;
    let staged_input = normalize_file_path(staged_dir)?;
    let checked_staged = ensure_within_staging(&root, &staged_input)?;

    if checked_staged.exists() {
        fs::remove_dir_all(&checked_staged)
            .map_err(|err| io_error("cleanup staged dir", &checked_staged, &err))?;
    }
    Ok(())
}

fn ensure_within_staging(sandbox_root: &Path, staged_dir: &Path) -> Result<PathBuf, RnxError> {
    use std::path::Component;

    let staging_root = sandbox_root.join(STAGING_DIR);

    let reject = |reason: &str| {
        RnxError::new(
            ErrorCode::ConfigInvalid,
            format!(
                "Staged directory '{}' is outside sandbox staging root '{}': {reason}",
                staged_dir.display(),
                staging_root.display()
            ),
        )
        .with_detail("field", "stagedDir")
        .with_detail("reason", reason)
    };

    if staged_dir
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(reject("parent directory traversal is not allowed"));
    }

    if !staged_dir.starts_with(&staging_root) || staged_dir == staging_root {
        return Err(reject("must be a subdirectory of <sandboxRoot>/staging"));
    }

    if staged_dir.exists() {
        let canonical_staging = fs::canonicalize(&staging_root)
            .map_err(|err| io_error("canonicalize staging root", &staging_root, &err))?;
        let canonical_staged = fs::canonicalize(staged_dir)
            .map_err(|err| io_error("canonicalize staged dir", staged_dir, &err))?;
        if !canonical_staged.starts_with(&canonical_staging)
            || canonical_staged == canonical_staging
        {
            return Err(reject("canonical path escapes <sandboxRoot>/staging"));
        }
        return Ok(canonical_staged);
    }

    Ok(staged_dir.to_path_buf())
}

fn commit_extracted_slot(
    root: &Path,
    runtime: Option<&RuntimeState>,
    staged_dir: &Path,
    summary: ValidationSummaryInput,
    source: Option<&str>,
) -> Result<String, RnxError> {
    let ext_id = summary.manifest.id.clone();
    let ext_dir = extension_dir(root, &ext_id);
    if let Err(err) = fs::create_dir_all(&ext_dir) {
        let _ = fs::remove_dir_all(staged_dir);
        return Err(io_error("create extension dir", &ext_dir, &err));
    }

    let final_slot = next_slot_name(&summary.manifest.version);
    let final_dest = ext_dir.join(&final_slot);
    if let Err(err) = fs::rename(staged_dir, &final_dest) {
        let _ = fs::remove_dir_all(staged_dir);
        return Err(io_error("promote extension slot", &final_dest, &err));
    }

    let now = now_iso8601_utc();
    let (record, old_slot) = {
        let _guard = REGISTRY_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let mut registry = match load_registry(root) {
            Ok(map) => map,
            Err(err) => {
                let _ = fs::remove_dir_all(&final_dest);
                return Err(err);
            }
        };

        let existing = registry.get(&ext_id).cloned();
        let old_slot = existing.as_ref().map(|r| r.active_slot.clone());
        let installed_at = existing
            .as_ref()
            .map_or_else(|| now.clone(), |r| r.installed_at.clone());
        let enabled = existing.as_ref().is_none_or(|r| r.enabled);
        let tofu_fingerprint = match &summary.signature {
            SignatureVerification::Verified { fingerprint, .. } => Some(fingerprint.clone()),
            _ => existing.and_then(|r| r.tofu_fingerprint),
        };

        let record = InstalledExtensionRecord {
            id: ext_id.clone(),
            name: summary.manifest.name.clone(),
            version: summary.manifest.version.clone(),
            active_slot: final_slot,
            enabled,
            manifest: summary.manifest,
            signature: summary.signature,
            tofu_fingerprint,
            installed_at,
            updated_at: now,
            source: source.filter(|s| !s.is_empty()).map(str::to_owned),
        };

        registry.insert(ext_id.clone(), record.clone());
        if let Err(err) = save_registry(root, &registry) {
            let _ = fs::remove_dir_all(&final_dest);
            return Err(err);
        }
        (record, old_slot)
    };

    if let Some(prev_slot) = old_slot {
        if let Some(rt) = runtime {
            rt.invalidate_extension(&ext_id);
        }
        if prev_slot != record.active_slot {
            let _ = fs::remove_dir_all(ext_dir.join(prev_slot));
        }
    }

    serde_json::to_string(&record).map_err(|err| {
        RnxError::new(
            ErrorCode::InternalError,
            format!("Failed to serialize extension record: {err}"),
        )
    })
}

/// Lists all installed extension records as a JSON array.
///
/// # Errors
///
/// Returns [`ErrorCode::StorageIoError`] or [`ErrorCode::StorageCorrupted`] on registry errors.
pub fn list_extensions(sandbox_root: &str) -> Result<String, RnxError> {
    let root = normalize_file_path(sandbox_root)?;
    let _guard = REGISTRY_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let registry = load_registry(&root)?;
    let items: Vec<&InstalledExtensionRecord> = registry.values().collect();
    serde_json::to_string(&items).map_err(|err| {
        RnxError::new(
            ErrorCode::InternalError,
            format!("Failed to serialize extension list: {err}"),
        )
    })
}

/// Returns the JSON record for `extension_id`, or `"null"` if not installed.
///
/// # Errors
///
/// Returns registry I/O or corruption errors.
pub fn get_extension(sandbox_root: &str, extension_id: &str) -> Result<String, RnxError> {
    let root = normalize_file_path(sandbox_root)?;
    let _guard = REGISTRY_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let registry = load_registry(&root)?;
    serde_json::to_string(&registry.get(extension_id)).map_err(|err| {
        RnxError::new(
            ErrorCode::InternalError,
            format!("Failed to serialize extension record: {err}"),
        )
    })
}

/// Enables or disables an installed extension and persists `registry.json` atomically.
///
/// # Errors
///
/// Returns [`ErrorCode::ExtensionNotFound`] if the ID is absent or storage errors on failure.
pub fn set_extension_enabled(
    sandbox_root: &str,
    extension_id: &str,
    enabled: bool,
) -> Result<String, RnxError> {
    let root = normalize_file_path(sandbox_root)?;
    let _guard = REGISTRY_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut registry = load_registry(&root)?;
    let record = registry.get_mut(extension_id).ok_or_else(|| {
        RnxError::new(
            ErrorCode::ExtensionNotFound,
            format!("Extension '{extension_id}' is not installed"),
        )
        .with_detail("extensionId", extension_id)
    })?;
    record.enabled = enabled;
    record.updated_at = now_iso8601_utc();
    let cloned = record.clone();
    save_registry(&root, &registry)?;
    serde_json::to_string(&cloned).map_err(|err| {
        RnxError::new(
            ErrorCode::InternalError,
            format!("Failed to serialize extension record: {err}"),
        )
    })
}

/// Verifies stored extension files on disk according to `verify_on_load`.
///
/// # Errors
///
/// Returns [`ErrorCode::ExtensionNotFound`] or [`ErrorCode::StorageCorrupted`] on mismatch or
/// missing file.
pub fn verify_extension(
    sandbox_root: &str,
    extension_id: &str,
    verify_on_load: VerifyOnLoad,
) -> Result<(), RnxError> {
    let (root, record) = load_record(&normalize_file_path(sandbox_root)?, extension_id)?;
    if verify_on_load == VerifyOnLoad::None {
        return Ok(());
    }
    let slot_dir = extension_dir(&root, &record.id).join(&record.active_slot);
    for func in &record.manifest.functions {
        verify_slot_file(&record.id, &slot_dir, &func.path, &func.sha256, func.size)?;
    }
    if verify_on_load == VerifyOnLoad::All {
        for asset in &record.manifest.assets {
            verify_slot_file(
                &record.id,
                &slot_dir,
                &asset.path,
                &asset.sha256,
                asset.size,
            )?;
        }
    }
    Ok(())
}

/// Resolves a declared asset path to a percent-encoded `file://` URI, enforcing `verifyOnLoad`
/// when set to [`VerifyOnLoad::All`].
///
/// # Errors
///
/// Returns [`ErrorCode::ExtensionNotFound`], [`ErrorCode::AssetNotFound`], or
/// [`ErrorCode::StorageCorrupted`].
pub fn get_asset_uri(
    sandbox_root: &str,
    extension_id: &str,
    rel_path: &str,
    verify_on_load: VerifyOnLoad,
) -> Result<String, RnxError> {
    validate_archive_path(rel_path)?;
    let (root, record) = load_record(&normalize_file_path(sandbox_root)?, extension_id)?;
    let asset = record
        .manifest
        .assets
        .iter()
        .find(|entry| entry.path == rel_path)
        .ok_or_else(|| {
            RnxError::new(
                ErrorCode::AssetNotFound,
                format!("Asset '{rel_path}' not found in extension '{extension_id}'"),
            )
            .with_detail("extensionId", extension_id)
            .with_detail("path", rel_path)
        })?;
    let slot_dir = extension_dir(&root, &record.id).join(&record.active_slot);
    let full_path = slot_dir.join(&asset.path);
    if !full_path.is_file() {
        return Err(RnxError::new(
            ErrorCode::StorageCorrupted,
            format!("Asset file '{}' is missing from sandbox", asset.path),
        )
        .with_detail("extensionId", extension_id)
        .with_detail("path", asset.path.as_str()));
    }
    if verify_on_load == VerifyOnLoad::All {
        verify_slot_file(
            &record.id,
            &slot_dir,
            &asset.path,
            &asset.sha256,
            asset.size,
        )?;
    }
    Ok(path_to_file_uri(&full_path))
}

/// Reads an asset (`"asset"`) or function module (`"wasm"`) from the extension's active slot,
/// enforcing `verifyOnLoad` rules.
///
/// # Errors
///
/// Returns [`ErrorCode::ExtensionNotFound`], [`ErrorCode::AssetNotFound`],
/// [`ErrorCode::FunctionNotFound`], [`ErrorCode::StorageCorrupted`], or
/// [`ErrorCode::StorageIoError`].
pub fn read_extension_file(
    sandbox_root: &str,
    extension_id: &str,
    rel_path: &str,
    kind: &str,
    verify_on_load: VerifyOnLoad,
) -> Result<Vec<u8>, RnxError> {
    validate_archive_path(rel_path)?;
    let (root, record) = load_record(&normalize_file_path(sandbox_root)?, extension_id)?;
    let (expected_sha, expected_size, must_verify) = match kind {
        "asset" => {
            let asset = record
                .manifest
                .assets
                .iter()
                .find(|entry| entry.path == rel_path)
                .ok_or_else(|| {
                    RnxError::new(
                        ErrorCode::AssetNotFound,
                        format!("Asset '{rel_path}' not found in extension '{extension_id}'"),
                    )
                    .with_detail("extensionId", extension_id)
                    .with_detail("path", rel_path)
                })?;
            (
                asset.sha256.as_str(),
                asset.size,
                verify_on_load == VerifyOnLoad::All,
            )
        }
        "wasm" => {
            let func = record
                .manifest
                .functions
                .iter()
                .find(|entry| entry.path == rel_path)
                .ok_or_else(|| {
                    RnxError::new(
                        ErrorCode::FunctionNotFound,
                        format!("WASM module '{rel_path}' not found in extension '{extension_id}'"),
                    )
                    .with_detail("extensionId", extension_id)
                    .with_detail("path", rel_path)
                })?;
            (
                func.sha256.as_str(),
                func.size,
                matches!(verify_on_load, VerifyOnLoad::WasmOnly | VerifyOnLoad::All),
            )
        }
        other => {
            return Err(RnxError::new(
                ErrorCode::ConfigInvalid,
                format!("Invalid file kind '{other}' (expected 'asset' or 'wasm')"),
            )
            .with_detail("field", "kind"));
        }
    };

    let full_path = extension_dir(&root, &record.id)
        .join(&record.active_slot)
        .join(rel_path);
    let bytes = fs::read(&full_path).map_err(|err| {
        RnxError::new(
            ErrorCode::StorageCorrupted,
            format!("Stored file '{rel_path}' could not be read: {err}"),
        )
        .with_detail("extensionId", extension_id)
        .with_detail("path", rel_path)
        .with_detail("reason", err.to_string())
    })?;

    if must_verify {
        verify_bytes_integrity(extension_id, rel_path, &bytes, expected_sha, expected_size)?;
    }
    Ok(bytes)
}

/// Removes an installed extension from `registry.json`, evicts its compiled modules from
/// `runtime`, and deletes its sandbox directory.
///
/// # Errors
///
/// Returns [`ErrorCode::ExtensionNotFound`] or storage errors on failure.
pub fn uninstall_extension(
    sandbox_root: &str,
    runtime: Option<&RuntimeState>,
    extension_id: &str,
) -> Result<(), RnxError> {
    let root = normalize_file_path(sandbox_root)?;
    {
        let _guard = REGISTRY_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let mut registry = load_registry(&root)?;
        if registry.remove(extension_id).is_none() {
            return Err(RnxError::new(
                ErrorCode::ExtensionNotFound,
                format!("Extension '{extension_id}' is not installed"),
            )
            .with_detail("extensionId", extension_id));
        }
        save_registry(&root, &registry)?;
    }
    if let Some(rt) = runtime {
        rt.invalidate_extension(extension_id);
    }
    let dir = extension_dir(&root, extension_id);
    if dir.exists() {
        let _ = fs::remove_dir_all(&dir);
    }
    Ok(())
}

/// Invokes an installed extension function on a dedicated Rust worker thread.
///
/// Always checks `verifyOnLoad` integrity on disk **before** serving a cached compiled module
/// when `limits.verify_on_load` is `WasmOnly` or `All`, invalidating the cache on tampering.
///
/// # Errors
///
/// Returns [`ErrorCode::InternalError`] if spawning the worker thread fails.
#[allow(clippy::too_many_arguments)]
pub fn invoke_installed_on_thread<H, C>(
    runtime: &Arc<RuntimeState>,
    sandbox_root: String,
    extension_id: String,
    function_name: String,
    request_json: String,
    payload: Vec<u8>,
    abort: AbortHandle,
    on_host_call: H,
    on_complete: C,
) -> Result<(), RnxError>
where
    H: Fn(u64, &str, &[u8]) + Send + 'static,
    C: FnOnce(Result<(InvocationOutput, String), RnxError>) + Send + 'static,
{
    let prepared = prepare_installed_invocation(
        runtime,
        &sandbox_root,
        &extension_id,
        &function_name,
        &request_json,
    );
    match prepared {
        Ok((key_json, wasm_bytes, forwarded_request_json)) => runtime.invoke_bytes_on_thread(
            key_json,
            wasm_bytes,
            forwarded_request_json,
            payload,
            abort,
            on_host_call,
            on_complete,
        ),
        Err(err) => thread::Builder::new()
            .name("rnx-wasm-err".to_owned())
            .spawn(move || on_complete(Err(err)))
            .map(|_| ())
            .map_err(|spawn_err| {
                RnxError::new(
                    ErrorCode::InternalError,
                    format!("Failed to spawn error delivery thread: {spawn_err}"),
                )
            }),
    }
}

fn prepare_installed_invocation(
    runtime: &RuntimeState,
    sandbox_root: &str,
    extension_id: &str,
    function_name: &str,
    request_json: &str,
) -> Result<(String, Option<Vec<u8>>, String), RnxError> {
    let parsed: InstalledInvokeRequest = serde_json::from_str(request_json).map_err(|err| {
        RnxError::new(
            ErrorCode::ConfigInvalid,
            format!("Invalid installed invocation request JSON: {err}"),
        )
        .with_detail("field", "requestJson")
        .with_detail("reason", err.to_string())
    })?;
    parsed.limits.validate()?;

    let (root, record) = load_record(&normalize_file_path(sandbox_root)?, extension_id)?;
    if !record.enabled {
        return Err(RnxError::new(
            ErrorCode::ExtensionDisabled,
            format!("Extension '{extension_id}' is disabled"),
        )
        .with_detail("extensionId", extension_id));
    }
    let func: &FunctionEntry = record
        .manifest
        .functions
        .iter()
        .find(|entry| entry.name == function_name)
        .ok_or_else(|| {
            RnxError::new(
                ErrorCode::FunctionNotFound,
                format!("Function '{function_name}' not found in extension '{extension_id}'"),
            )
            .with_detail("extensionId", extension_id)
            .with_detail("function", function_name)
        })?;

    let slot_dir = extension_dir(&root, &record.id).join(&record.active_slot);
    let cache_key = ModuleCacheKey::new(&record.id, &func.name, &func.sha256);

    // Always verify disk integrity BEFORE reusing a warm compiled module cache entry.
    let must_verify = matches!(
        parsed.limits.verify_on_load,
        VerifyOnLoad::WasmOnly | VerifyOnLoad::All
    );
    if must_verify
        && let Err(err) =
            verify_slot_file(&record.id, &slot_dir, &func.path, &func.sha256, func.size)
    {
        runtime.invalidate_extension(&record.id);
        return Err(err);
    }

    let wasm_bytes = if runtime.has_cached_module(&cache_key) {
        None
    } else {
        let full_path = slot_dir.join(&func.path);
        let bytes = fs::read(&full_path).map_err(|err| {
            RnxError::new(
                ErrorCode::StorageCorrupted,
                format!(
                    "Stored WASM module '{}' could not be read: {err}",
                    func.path
                ),
            )
            .with_detail("extensionId", extension_id)
            .with_detail("path", func.path.as_str())
            .with_detail("reason", err.to_string())
        })?;
        Some(bytes)
    };

    let effective_permissions = func
        .permissions
        .clone()
        .unwrap_or_else(|| record.manifest.permissions.clone());
    let codec = parsed
        .codec
        .or(func.input_codec)
        .or(func.codec)
        .unwrap_or(Codec::Json);

    let key_json = serde_json::to_string(&CacheKeyJson {
        extension_id: record.id.clone(),
        function_name: func.name.clone(),
        sha256: func.sha256.clone(),
    })
    .map_err(|err| {
        RnxError::new(
            ErrorCode::InternalError,
            format!("Failed to serialize module cache key: {err}"),
        )
    })?;
    let forwarded_request_json = serde_json::to_string(&ForwardedInvokeRequest {
        extension_id: record.id,
        effective_permissions,
        codec,
        limits: parsed.limits,
        require_declared_memory_max: parsed.require_declared_memory_max,
        max_host_calls: parsed.max_host_calls,
    })
    .map_err(|err| {
        RnxError::new(
            ErrorCode::InternalError,
            format!("Failed to serialize forwarded invocation request: {err}"),
        )
    })?;

    Ok((key_json, wasm_bytes, forwarded_request_json))
}

fn load_record(
    root: &Path,
    extension_id: &str,
) -> Result<(PathBuf, InstalledExtensionRecord), RnxError> {
    let _guard = REGISTRY_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let registry = load_registry(root)?;
    let record = registry.get(extension_id).cloned().ok_or_else(|| {
        RnxError::new(
            ErrorCode::ExtensionNotFound,
            format!("Extension '{extension_id}' is not installed"),
        )
        .with_detail("extensionId", extension_id)
    })?;
    Ok((root.to_path_buf(), record))
}

fn load_registry(root: &Path) -> Result<BTreeMap<String, InstalledExtensionRecord>, RnxError> {
    let path = root.join(REGISTRY_FILE);
    if !path.exists() {
        return Ok(BTreeMap::new());
    }
    let content =
        fs::read_to_string(&path).map_err(|err| io_error("read registry", &path, &err))?;
    serde_json::from_str(&content).map_err(|err| {
        RnxError::new(
            ErrorCode::StorageCorrupted,
            format!("Registry '{}' is corrupted: {err}", path.display()),
        )
        .with_detail("path", path.display().to_string())
        .with_detail("reason", err.to_string())
    })
}

fn save_registry(
    root: &Path,
    registry: &BTreeMap<String, InstalledExtensionRecord>,
) -> Result<(), RnxError> {
    fs::create_dir_all(root).map_err(|err| io_error("create sandbox root", root, &err))?;
    let json = serde_json::to_string_pretty(registry).map_err(|err| {
        RnxError::new(
            ErrorCode::InternalError,
            format!("Failed to serialize registry: {err}"),
        )
    })?;
    let tmp_path = root.join(format!(
        ".registry.tmp-{}-{}",
        std::process::id(),
        SLOT_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let final_path = root.join(REGISTRY_FILE);

    let mut file =
        File::create(&tmp_path).map_err(|err| io_error("create temp registry", &tmp_path, &err))?;
    file.write_all(json.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|err| {
            let _ = fs::remove_file(&tmp_path);
            io_error("write temp registry", &tmp_path, &err)
        })?;
    drop(file);

    fs::rename(&tmp_path, &final_path).map_err(|err| {
        let _ = fs::remove_file(&tmp_path);
        io_error("commit registry", &final_path, &err)
    })
}

fn verify_slot_file(
    extension_id: &str,
    slot_dir: &Path,
    rel_path: &str,
    expected_sha256: &str,
    expected_size: u64,
) -> Result<(), RnxError> {
    let full_path = slot_dir.join(rel_path);
    verify_file_sha256(
        &full_path.to_string_lossy(),
        expected_sha256,
        Some(expected_size),
    )
    .map_err(|err| {
        let mut enriched = RnxError::new(
            ErrorCode::StorageCorrupted,
            format!(
                "Extension '{extension_id}' failed integrity check for '{rel_path}': {}",
                err.message()
            ),
        )
        .with_detail("extensionId", extension_id)
        .with_detail("path", rel_path);
        for (k, v) in err.details() {
            if k != "path" {
                enriched = enriched.with_detail(k.clone(), v.clone());
            }
        }
        enriched
    })
}

fn verify_bytes_integrity(
    extension_id: &str,
    rel_path: &str,
    bytes: &[u8],
    expected_sha256: &str,
    expected_size: u64,
) -> Result<(), RnxError> {
    let actual_size = bytes.len() as u64;
    if actual_size != expected_size {
        return Err(RnxError::new(
            ErrorCode::StorageCorrupted,
            format!(
                "Extension '{extension_id}' file '{rel_path}' size mismatch: expected {expected_size}, actual {actual_size}"
            ),
        )
        .with_detail("extensionId", extension_id)
        .with_detail("path", rel_path)
        .with_detail("expected", expected_size)
        .with_detail("actual", actual_size));
    }
    let actual_sha = bytes_to_hex_lower(&Sha256::digest(bytes));
    let expected_lower = expected_sha256.to_ascii_lowercase();
    if actual_sha != expected_lower {
        return Err(RnxError::new(
            ErrorCode::StorageCorrupted,
            format!(
                "Extension '{extension_id}' file '{rel_path}' SHA-256 mismatch: expected {expected_lower}, actual {actual_sha}"
            ),
        )
        .with_detail("extensionId", extension_id)
        .with_detail("path", rel_path)
        .with_detail("expected", expected_lower)
        .with_detail("actual", actual_sha));
    }
    Ok(())
}

fn extension_dir(root: &Path, extension_id: &str) -> PathBuf {
    let safe: String = extension_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let hash = bytes_to_hex_lower(&Sha256::digest(extension_id.as_bytes()));
    root.join(EXTENSIONS_DIR)
        .join(format!("{safe}-{}", &hash[..8]))
}

fn next_slot_name(prefix: &str) -> String {
    let safe: String = prefix
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let seq = SLOT_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("{safe}-{seq}-{nanos}")
}

fn path_to_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let mut out = String::with_capacity(raw.len() + 16);
    out.push_str("file://");
    if !raw.starts_with('/') {
        out.push('/');
    }
    for byte in raw.bytes() {
        let safe = byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~');
        if safe {
            out.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut out, "%{byte:02X}");
        }
    }
    out
}

fn io_error(op: &str, path: &Path, err: &std::io::Error) -> RnxError {
    RnxError::new(
        ErrorCode::StorageIoError,
        format!("Failed to {op} '{}': {err}", path.display()),
    )
    .with_detail("path", path.display().to_string())
    .with_detail("reason", err.to_string())
}

/// Formats the current wall-clock time as UTC ISO-8601 (`YYYY-MM-DDTHH:MM:SSZ`).
fn now_iso8601_utc() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = (secs / 86_400) as i64;
    let sod = secs % 86_400;
    let hour = sod / 3_600;
    let minute = (sod % 3_600) / 60;
    let second = sod % 60;

    // Howard Hinnant's civil-from-days algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use rnx_test_utils::extension_builder::ExtensionFixtureBuilder;
    use rnx_test_utils::signing::TestKeyPair;
    use rnx_test_utils::wasm::{host_call_chain_wasm, minimal_echo_wasm};

    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "rnx-storage-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp");
        dir
    }

    #[test]
    fn installs_reads_verifies_upgrades_and_uninstalls_in_sandbox() {
        let dir = temp_dir("lifecycle");
        let sandbox = dir.join("sandbox");
        let kp = TestKeyPair::from_seed([42u8; 32]);

        let v1 = ExtensionFixtureBuilder::new("com.example.box", "1.0.0")
            .name("Box v1")
            .permissions(["kv.read", "kv.write"])
            .add_asset("assets/hello.txt", b"hello-v1".to_vec(), Some("text/plain"))
            .add_function_with_permissions(
                "echo",
                "wasm/echo.wasm",
                minimal_echo_wasm(),
                Some("raw"),
                Vec::<&str>::new(),
            )
            .add_function_with_permissions(
                "chain",
                "wasm/chain.wasm",
                host_call_chain_wasm(),
                Some("raw"),
                ["kv.read", "kv.write"],
            )
            .sign(&kp)
            .build();
        let v1_path = dir.join("v1.zip");
        fs::write(&v1_path, &v1.zip_bytes).expect("write v1");

        let opts = format!(
            r#"{{"appVersion":"1.0.0","signaturePolicy":{{"policy":"pinned","trustedPublicKeys":["{}"]}}}}"#,
            kp.public_key_base64()
        );
        let rec_json = install_from_file(
            sandbox.to_str().unwrap(),
            &format!("file://{}", v1_path.display()),
            &opts,
            Some("local://v1"),
            &AbortHandle::new(),
            |_| true,
        )
        .expect("install v1");
        let rec1: InstalledExtensionRecord = serde_json::from_str(&rec_json).expect("parse rec");
        assert_eq!(rec1.version, "1.0.0");
        assert_eq!(
            rec1.tofu_fingerprint.as_deref(),
            Some(kp.fingerprint_hex().as_str())
        );

        let uri = get_asset_uri(
            sandbox.to_str().unwrap(),
            "com.example.box",
            "assets/hello.txt",
            VerifyOnLoad::All,
        )
        .expect("asset uri");
        assert!(uri.starts_with("file://"));

        let asset_bytes = read_extension_file(
            sandbox.to_str().unwrap(),
            "com.example.box",
            "assets/hello.txt",
            "asset",
            VerifyOnLoad::All,
        )
        .expect("read asset");
        assert_eq!(asset_bytes, b"hello-v1");

        // Warm runtime cache via installed invocation with chained async host calls.
        let rt = Arc::new(RuntimeState::new());
        rt.register_host_function(
            r#"{"name":"kv.get","requiredPermission":"kv.read","defaultCodec":"raw","isAsync":true}"#,
        )
        .expect("reg get");
        rt.register_host_function(
            r#"{"name":"kv.transform","requiredPermission":"kv.write","defaultCodec":"raw","isAsync":true}"#,
        )
        .expect("reg transform");
        let req_json = r#"{"codec":"raw","limits":{"maxMemoryPages":16,"maxTableElements":1024,"fuelLimit":1000000,"timeoutMs":2000,"maxPayloadBytes":1048576,"verifyOnLoad":"wasm-only"}}"#;
        let (htx, hrx) = mpsc::channel();
        let (dtx, drx) = mpsc::channel();
        invoke_installed_on_thread(
            &rt,
            sandbox.to_string_lossy().into_owned(),
            "com.example.box".to_owned(),
            "chain".to_owned(),
            req_json.to_owned(),
            b"in".to_vec(),
            AbortHandle::new(),
            move |id, _m, _p| htx.send(id).unwrap(),
            move |res| dtx.send(res).unwrap(),
        )
        .expect("invoke");
        let c1 = hrx.recv_timeout(Duration::from_secs(2)).expect("c1");
        assert!(rt.resolve_host_call(c1, Codec::Raw, b"m1".to_vec()));
        let c2 = hrx.recv_timeout(Duration::from_secs(2)).expect("c2");
        assert!(rt.resolve_host_call(c2, Codec::Raw, b"ok!".to_vec()));
        let (out, _) = drx.recv_timeout(Duration::from_secs(2)).unwrap().unwrap();
        assert_eq!(out.payload, b"ok!");

        // Tamper asset: wasm-only still passes, verifyOnLoad=all rejects with STORAGE_CORRUPTED.
        let slot_dir = extension_dir(&sandbox, "com.example.box").join(&rec1.active_slot);
        fs::write(slot_dir.join("assets/hello.txt"), b"evil").expect("tamper asset");
        verify_extension(
            sandbox.to_str().unwrap(),
            "com.example.box",
            VerifyOnLoad::WasmOnly,
        )
        .expect("wasm-only ignores asset tamper");
        assert_eq!(
            verify_extension(
                sandbox.to_str().unwrap(),
                "com.example.box",
                VerifyOnLoad::All
            )
            .unwrap_err()
            .code(),
            ErrorCode::StorageCorrupted
        );

        // Tamper .wasm with warm cache: invoke_installed must reject with STORAGE_CORRUPTED.
        let mut bad_wasm = host_call_chain_wasm();
        bad_wasm[0] ^= 0xFF;
        fs::write(slot_dir.join("wasm/chain.wasm"), bad_wasm).expect("tamper wasm");
        let (dtx2, drx2) = mpsc::channel();
        invoke_installed_on_thread(
            &rt,
            sandbox.to_string_lossy().into_owned(),
            "com.example.box".to_owned(),
            "chain".to_owned(),
            req_json.to_owned(),
            b"in".to_vec(),
            AbortHandle::new(),
            |_, _, _| {},
            move |res| dtx2.send(res).unwrap(),
        )
        .expect("invoke tampered");
        let tamper_err = drx2
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap_err();
        assert_eq!(tamper_err.code(), ErrorCode::StorageCorrupted);

        // verifyOnLoad=none bypasses disk hash check.
        verify_extension(
            sandbox.to_str().unwrap(),
            "com.example.box",
            VerifyOnLoad::None,
        )
        .expect("none skips checks");

        // Atomic upgrade replaces slot and preserves installedAt.
        let v2 = ExtensionFixtureBuilder::new("com.example.box", "2.0.0")
            .name("Box v2")
            .add_asset("assets/hello.txt", b"hello-v2".to_vec(), Some("text/plain"))
            .sign(&kp)
            .build();
        let v2_path = dir.join("v2.zip");
        fs::write(&v2_path, &v2.zip_bytes).expect("write v2");
        let rec2_json = install_from_file(
            sandbox.to_str().unwrap(),
            v2_path.to_str().unwrap(),
            &opts,
            Some("local://v2"),
            &AbortHandle::new(),
            |_| true,
        )
        .expect("upgrade v2");
        let rec2: InstalledExtensionRecord = serde_json::from_str(&rec2_json).expect("parse v2");
        assert_eq!(rec2.version, "2.0.0");
        assert_eq!(rec2.installed_at, rec1.installed_at);
        assert_ne!(rec2.active_slot, rec1.active_slot);
        assert!(!slot_dir.exists());

        // Disable rejects invocation, uninstall removes record & files.
        set_extension_enabled(sandbox.to_str().unwrap(), "com.example.box", false)
            .expect("disable");
        let listed = list_extensions(sandbox.to_str().unwrap()).expect("list");
        assert!(listed.contains("\"enabled\":false"));
        uninstall_extension(sandbox.to_str().unwrap(), Some(&rt), "com.example.box")
            .expect("uninstall");
        assert_eq!(
            get_extension(sandbox.to_str().unwrap(), "com.example.box").unwrap(),
            "null"
        );
        assert!(!extension_dir(&sandbox, "com.example.box").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn commits_and_cleans_up_staged_dirs_with_path_guard() {
        let dir = temp_dir("staged");
        let sandbox = dir.join("sandbox");
        let staging = sandbox.join(STAGING_DIR);
        fs::create_dir_all(&staging).expect("create staging");

        let v1 = ExtensionFixtureBuilder::new("com.example.staged", "1.0.0")
            .name("Staged v1")
            .add_asset("assets/hi.txt", b"staged-v1".to_vec(), Some("text/plain"))
            .build();

        // Stage v1 from bytes and commit without re-extracting.
        let staged_v1 = staging.join("stage-1");
        let summary_v1 = crate::validate::validate_and_extract_bytes_sync(
            &v1.zip_bytes,
            staging.to_str().unwrap(),
            staged_v1.to_str().unwrap(),
            r#"{"appVersion":"1.0.0"}"#,
            &AbortHandle::new(),
            |_| true,
        )
        .expect("stage v1");
        assert!(staged_v1.is_dir());

        let rt = RuntimeState::new();
        let rec1_json = commit_staged(
            sandbox.to_str().unwrap(),
            Some(&rt),
            staged_v1.to_str().unwrap(),
            &summary_v1,
            Some("bytes://v1"),
        )
        .expect("commit v1");
        let rec1: InstalledExtensionRecord = serde_json::from_str(&rec1_json).expect("rec1");
        assert_eq!(rec1.version, "1.0.0");
        assert!(!staged_v1.exists());
        assert_eq!(
            read_extension_file(
                sandbox.to_str().unwrap(),
                "com.example.staged",
                "assets/hi.txt",
                "asset",
                VerifyOnLoad::All,
            )
            .unwrap(),
            b"staged-v1"
        );

        // Upgrade v2 via commit_staged replaces old slot cleanly.
        let old_slot_dir = extension_dir(&sandbox, "com.example.staged").join(&rec1.active_slot);
        let v2 = ExtensionFixtureBuilder::new("com.example.staged", "2.0.0")
            .name("Staged v2")
            .add_asset("assets/hi.txt", b"staged-v2".to_vec(), Some("text/plain"))
            .build();
        let staged_v2 = staging.join("stage-2");
        let summary_v2 = crate::validate::validate_and_extract_bytes_sync(
            &v2.zip_bytes,
            staging.to_str().unwrap(),
            staged_v2.to_str().unwrap(),
            r#"{"appVersion":"1.0.0"}"#,
            &AbortHandle::new(),
            |_| true,
        )
        .expect("stage v2");
        let rec2_json = commit_staged(
            sandbox.to_str().unwrap(),
            Some(&rt),
            staged_v2.to_str().unwrap(),
            &summary_v2,
            Some("bytes://v2"),
        )
        .expect("commit v2");
        let rec2: InstalledExtensionRecord = serde_json::from_str(&rec2_json).expect("rec2");
        assert_eq!(rec2.version, "2.0.0");
        assert!(!staged_v2.exists());
        assert!(!old_slot_dir.exists());

        // Cleanup removes an existing staged dir and is idempotent when already gone.
        let staged_drop = staging.join("stage-drop");
        fs::create_dir_all(&staged_drop).expect("create drop dir");
        fs::write(staged_drop.join("tmp.bin"), b"junk").expect("write junk");
        cleanup_staged(sandbox.to_str().unwrap(), staged_drop.to_str().unwrap()).expect("cleanup");
        assert!(!staged_drop.exists());
        cleanup_staged(sandbox.to_str().unwrap(), staged_drop.to_str().unwrap())
            .expect("cleanup idempotent");

        // Rejects paths escaping <sandbox>/staging or staging root itself.
        let outside = dir.join("outside");
        fs::create_dir_all(&outside).expect("outside");
        assert_eq!(
            cleanup_staged(sandbox.to_str().unwrap(), outside.to_str().unwrap())
                .unwrap_err()
                .code(),
            ErrorCode::ConfigInvalid
        );
        assert_eq!(
            cleanup_staged(sandbox.to_str().unwrap(), staging.to_str().unwrap())
                .unwrap_err()
                .code(),
            ErrorCode::ConfigInvalid
        );
        let traversal = staging.join("../outside");
        assert_eq!(
            cleanup_staged(sandbox.to_str().unwrap(), traversal.to_str().unwrap())
                .unwrap_err()
                .code(),
            ErrorCode::ConfigInvalid
        );
        assert!(outside.exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
