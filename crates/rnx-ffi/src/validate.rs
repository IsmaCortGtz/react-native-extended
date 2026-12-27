//! Streaming disk validation and SHA-256 verification helpers.

use std::fs::File;
use std::io::{Cursor, Read, Seek};

use rnx_core::callbacks::{
    AbortHandle, EntryEvent, ProgressEvent, SuspiciousWarning, ValidationCallbacks,
};
use rnx_core::error::{ErrorCode, RnxError};
use rnx_core::manifest::Manifest;
use rnx_core::signature::SignatureVerification;
use rnx_core::validator::validate_and_extract_to_dir_with_callbacks;
use sha2::{Digest, Sha256};

use crate::types::{FfiValidationSummary, normalize_file_path, parse_validation_options};

const HASH_CHUNK_LEN: usize = 16 * 1024;

struct CallbackForwarder<F> {
    on_event: F,
}

impl<F: FnMut(&str) -> bool> ValidationCallbacks for CallbackForwarder<F> {
    fn on_manifest(
        &mut self,
        manifest: &Manifest,
        signature: &SignatureVerification,
        abort: &AbortHandle,
    ) {
        let payload = serde_json::json!({
            "type": "manifest",
            "manifest": manifest,
            "signature": signature,
        });
        if let Ok(json) = serde_json::to_string(&payload)
            && !(self.on_event)(&json)
        {
            abort.abort();
        }
    }

    fn on_entry(&mut self, entry: &EntryEvent, abort: &AbortHandle) {
        let payload = serde_json::json!({
            "type": "entry",
            "entry": entry,
        });
        if let Ok(json) = serde_json::to_string(&payload)
            && !(self.on_event)(&json)
        {
            abort.abort();
        }
    }

    fn on_progress(&mut self, progress: &ProgressEvent, abort: &AbortHandle) {
        let payload = serde_json::json!({
            "type": "progress",
            "progress": progress,
        });
        if let Ok(json) = serde_json::to_string(&payload)
            && !(self.on_event)(&json)
        {
            abort.abort();
        }
    }

    fn on_suspicious(&mut self, warning: &SuspiciousWarning, abort: &AbortHandle) {
        let payload = serde_json::json!({
            "type": "suspicious",
            "warning": warning,
        });
        if let Ok(json) = serde_json::to_string(&payload)
            && !(self.on_event)(&json)
        {
            abort.abort();
        }
    }
}

/// Streams a `.zip` package directly from `zip_path` (filesystem path or `file://` URI),
/// validates all security/integrity/signature rules, and atomically commits to `dest_dir`.
///
/// Returning `false` from `on_event` triggers immediate cooperative cancellation via `abort`
/// and removes all partial files under `staging_root`.
///
/// # Errors
///
/// Returns an [`RnxError`] on invalid paths/options, validation failure, abort, or I/O error.
pub fn validate_and_extract_file_sync<F>(
    zip_path: &str,
    staging_root: &str,
    dest_dir: &str,
    options_json: &str,
    abort: &AbortHandle,
    on_event: F,
) -> Result<String, RnxError>
where
    F: FnMut(&str) -> bool,
{
    let zip_fs_path = normalize_file_path(zip_path)?;
    let file = File::open(&zip_fs_path).map_err(|err| {
        RnxError::new(
            ErrorCode::StorageIoError,
            format!(
                "Failed to open extension archive '{}': {err}",
                zip_fs_path.display()
            ),
        )
        .with_detail("path", zip_fs_path.display().to_string())
        .with_detail("reason", err.to_string())
    })?;

    validate_and_extract_reader_sync(file, staging_root, dest_dir, options_json, abort, on_event)
}

/// Validates all security/integrity/signature rules for an in-memory `.zip` byte slice and
/// atomically commits the extracted entries to `dest_dir` via `staging_root`.
///
/// Returning `false` from `on_event` triggers immediate cooperative cancellation via `abort`
/// and removes all partial files under `staging_root`.
///
/// # Errors
///
/// Returns an [`RnxError`] on invalid paths/options, validation failure, abort, or I/O error.
pub fn validate_and_extract_bytes_sync<F>(
    zip_bytes: &[u8],
    staging_root: &str,
    dest_dir: &str,
    options_json: &str,
    abort: &AbortHandle,
    on_event: F,
) -> Result<String, RnxError>
where
    F: FnMut(&str) -> bool,
{
    let cursor = Cursor::new(zip_bytes);
    validate_and_extract_reader_sync(
        cursor,
        staging_root,
        dest_dir,
        options_json,
        abort,
        on_event,
    )
}

fn validate_and_extract_reader_sync<R, F>(
    reader: R,
    staging_root: &str,
    dest_dir: &str,
    options_json: &str,
    abort: &AbortHandle,
    on_event: F,
) -> Result<String, RnxError>
where
    R: Read + Seek,
    F: FnMut(&str) -> bool,
{
    let staging_fs_path = normalize_file_path(staging_root)?;
    let dest_fs_path = normalize_file_path(dest_dir)?;
    let options = parse_validation_options(options_json)?;

    let mut callbacks = CallbackForwarder { on_event };
    let validated = validate_and_extract_to_dir_with_callbacks(
        reader,
        &staging_fs_path,
        &dest_fs_path,
        &options,
        &mut callbacks,
        abort,
    )?;

    let summary = FfiValidationSummary {
        manifest: validated.manifest,
        signature: validated.signature,
        total_uncompressed_bytes: validated.total_uncompressed_bytes,
        processed_entries: validated.processed_entries,
    };
    serde_json::to_string(&summary).map_err(|err| {
        RnxError::new(
            ErrorCode::InternalError,
            format!("Failed to serialize validation summary: {err}"),
        )
        .with_detail("reason", err.to_string())
    })
}

/// Streams a file from disk in 16 KiB chunks and verifies its lowercase hex SHA-256 digest and
/// optional exact byte length (`expected_size >= 0`).
///
/// # Errors
///
/// Returns [`ErrorCode::StorageCorrupted`] if the file is missing, unreadable, or disagrees
/// with the expected size or SHA-256 digest.
pub fn verify_file_sha256(
    file_path: &str,
    expected_sha256: &str,
    expected_size: Option<u64>,
) -> Result<(), RnxError> {
    let fs_path = normalize_file_path(file_path)?;
    let mut file = File::open(&fs_path).map_err(|err| {
        RnxError::new(
            ErrorCode::StorageCorrupted,
            format!(
                "Stored file '{}' is missing or unreadable: {err}",
                fs_path.display()
            ),
        )
        .with_detail("path", fs_path.display().to_string())
        .with_detail("reason", err.to_string())
    })?;

    let mut hasher = Sha256::new();
    let mut buf = [0u8; HASH_CHUNK_LEN];
    let mut total: u64 = 0;

    loop {
        let read = file.read(&mut buf).map_err(|err| {
            RnxError::new(
                ErrorCode::StorageCorrupted,
                format!("Failed reading stored file '{}': {err}", fs_path.display()),
            )
            .with_detail("path", fs_path.display().to_string())
            .with_detail("reason", err.to_string())
        })?;
        if read == 0 {
            break;
        }
        total = total.saturating_add(read as u64);
        hasher.update(&buf[..read]);
    }

    if let Some(expected_len) = expected_size
        && total != expected_len
    {
        return Err(RnxError::new(
            ErrorCode::StorageCorrupted,
            format!(
                "File '{}' size mismatch: expected {expected_len}, actual {total}",
                fs_path.display()
            ),
        )
        .with_detail("path", fs_path.display().to_string())
        .with_detail("expected", expected_len)
        .with_detail("actual", total));
    }

    let actual_hex = bytes_to_hex_lower(&hasher.finalize());
    let expected_lower = expected_sha256.to_ascii_lowercase();
    if actual_hex != expected_lower {
        return Err(RnxError::new(
            ErrorCode::StorageCorrupted,
            format!(
                "File '{}' SHA-256 mismatch: expected {expected_lower}, actual {actual_hex}",
                fs_path.display()
            ),
        )
        .with_detail("path", fs_path.display().to_string())
        .with_detail("expected", expected_lower)
        .with_detail("actual", actual_hex));
    }

    Ok(())
}

/// Formats a byte slice as lowercase hexadecimal.
#[must_use]
pub fn bytes_to_hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}
