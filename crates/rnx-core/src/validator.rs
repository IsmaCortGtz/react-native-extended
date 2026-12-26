//! End-to-end streaming package validator combining ZIP checks, manifest rules, SHA-256
//! integrity verification, host callbacks with immediate abort, and atomic extraction.

use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Seek, Write};
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;

use crate::callbacks::{
    AbortHandle, EntryEvent, NoopCallbacks, ProgressEvent, SuspiciousCode, SuspiciousWarning,
    ValidationCallbacks, WarningSeverity,
};
use crate::config::ValidationOptions;
use crate::error::{ErrorCode, RnxError};
use crate::extract::ExtractionSink;
#[cfg(not(target_arch = "wasm32"))]
use crate::extract::TempDirSink;
use crate::manifest::{MANIFEST_ENTRY_PATH, Manifest, SIGNATURE_ENTRY_PATH};
pub use crate::signature::SignatureVerification;
use crate::signature::verify_manifest_signature;
use crate::zip::{StreamContext, ZipArchiveReader};

/// Summary returned after an extension package passes all validation and extraction checks.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidatedPackage {
    /// Parsed and validated extension manifest.
    pub manifest: Manifest,
    /// Manifest signature verification result.
    pub signature: SignatureVerification,
    /// Total decompressed bytes streamed across all package entries.
    pub total_uncompressed_bytes: u64,
    /// Total number of extracted files (`manifest.json`, optional `manifest.sig`, assets, functions).
    pub processed_entries: usize,
}

struct DeclaredFile<'a> {
    expected_size: u64,
    expected_sha256: &'a str,
}

/// Validates a `.zip` package stream and extracts verified files into `sink` without callbacks.
///
/// Any error unconditionally triggers [`ExtractionSink::cleanup`] before returning.
///
/// # Errors
///
/// Returns an [`RnxError`] covering configuration, archive structure, manifest schema, SemVer
/// compatibility, orphan/missing files, SHA-256 mismatch, or sink I/O failures.
pub fn validate_and_extract<R, S>(
    reader: R,
    sink: &mut S,
    options: &ValidationOptions,
) -> Result<ValidatedPackage, RnxError>
where
    R: Read + Seek,
    S: ExtractionSink,
{
    let mut callbacks = NoopCallbacks;
    let abort = AbortHandle::new();
    validate_and_extract_with_callbacks(reader, sink, options, &mut callbacks, &abort)
}

/// Validates a `.zip` package stream with host callbacks and cooperative cancellation.
///
/// Any error or abort unconditionally triggers [`ExtractionSink::cleanup`] before returning.
///
/// # Errors
///
/// Returns an [`RnxError`] on validation failure, I/O error, or [`ErrorCode::OperationAborted`].
pub fn validate_and_extract_with_callbacks<R, S, C>(
    reader: R,
    sink: &mut S,
    options: &ValidationOptions,
    callbacks: &mut C,
    abort: &AbortHandle,
) -> Result<ValidatedPackage, RnxError>
where
    R: Read + Seek,
    S: ExtractionSink,
    C: ValidationCallbacks,
{
    let result = validate_and_extract_inner(reader, sink, options, callbacks, abort);
    if result.is_err() {
        sink.cleanup();
    }
    result
}

/// Validates a `.zip` package stream into a unique temp directory under `staging_root` and
/// atomically renames it to `dest_dir` only after every check succeeds.
///
/// # Errors
///
/// Returns an [`RnxError`] if validation, extraction, or atomic promotion fails. Partial files
/// under `staging_root` are always deleted on failure.
#[cfg(not(target_arch = "wasm32"))]
pub fn validate_and_extract_to_dir<R: Read + Seek>(
    reader: R,
    staging_root: &Path,
    dest_dir: &Path,
    options: &ValidationOptions,
) -> Result<ValidatedPackage, RnxError> {
    let mut callbacks = NoopCallbacks;
    let abort = AbortHandle::new();
    validate_and_extract_to_dir_with_callbacks(
        reader,
        staging_root,
        dest_dir,
        options,
        &mut callbacks,
        &abort,
    )
}

/// Validates a `.zip` package stream into a unique temp directory with host callbacks and
/// cooperative abort, atomically renaming to `dest_dir` only after every check succeeds.
///
/// # Errors
///
/// Returns an [`RnxError`] on validation failure, [`ErrorCode::OperationAborted`], or I/O error.
#[cfg(not(target_arch = "wasm32"))]
pub fn validate_and_extract_to_dir_with_callbacks<R, C>(
    reader: R,
    staging_root: &Path,
    dest_dir: &Path,
    options: &ValidationOptions,
    callbacks: &mut C,
    abort: &AbortHandle,
) -> Result<ValidatedPackage, RnxError>
where
    R: Read + Seek,
    C: ValidationCallbacks,
{
    let mut sink = TempDirSink::new(staging_root)?;
    let validated =
        validate_and_extract_with_callbacks(reader, &mut sink, options, callbacks, abort)?;
    sink.commit_to(dest_dir)?;
    Ok(validated)
}

fn validate_and_extract_inner<R, S, C>(
    reader: R,
    sink: &mut S,
    options: &ValidationOptions,
    callbacks: &mut C,
    abort: &AbortHandle,
) -> Result<ValidatedPackage, RnxError>
where
    R: Read + Seek,
    S: ExtractionSink,
    C: ValidationCallbacks,
{
    check_abort(abort, "pre-validation")?;
    options.validate()?;
    let mut archive = ZipArchiveReader::open(reader, &options.limits)?;
    check_abort(abort, "archive-open")?;

    let entry_count = archive.entries().len();
    if options.limits.max_entries >= 5
        && entry_count.saturating_mul(5) >= options.limits.max_entries.saturating_mul(4)
    {
        callbacks.on_suspicious(
            &SuspiciousWarning {
                code: SuspiciousCode::ManyEntries,
                severity: WarningSeverity::Medium,
                path: None,
                detail: format!(
                    "Archive entry count {entry_count} is at least 80% of maxEntries ({})",
                    options.limits.max_entries
                ),
            },
            abort,
        );
        check_abort(abort, "archive-open")?;
    }

    let manifest_entry = archive
        .find_entry(MANIFEST_ENTRY_PATH)
        .cloned()
        .ok_or_else(|| {
            RnxError::new(
                ErrorCode::ManifestMissing,
                "manifest.json not found in archive",
            )
        })?;

    let mut total_uncompressed = 0u64;
    let mut manifest_bytes = Vec::new();
    archive.stream_entry(
        &manifest_entry,
        StreamContext {
            max_entry_bytes: options.limits.max_manifest_size,
            max_entry_error: ErrorCode::ZipManifestSizeLimitExceeded,
            limits: &options.limits,
        },
        &mut total_uncompressed,
        &mut manifest_bytes,
        |_, _| check_abort(abort, "manifest-stream"),
    )?;

    let manifest = Manifest::parse_and_validate(&manifest_bytes)?;
    manifest.check_compatibility(&options.library_version, &options.app_version)?;

    let sig_entry = archive.find_entry(SIGNATURE_ENTRY_PATH).cloned();
    let sig_bytes = if let Some(entry) = &sig_entry {
        let mut buf = Vec::new();
        archive.stream_entry(
            entry,
            StreamContext {
                max_entry_bytes: options.limits.max_signature_size,
                max_entry_error: ErrorCode::ZipManifestSizeLimitExceeded,
                limits: &options.limits,
            },
            &mut total_uncompressed,
            &mut buf,
            |_, _| check_abort(abort, "signature-stream"),
        )?;
        Some(buf)
    } else {
        None
    };

    let mut declared_files = BTreeMap::new();
    for asset in &manifest.assets {
        declared_files.insert(
            asset.path.as_str(),
            DeclaredFile {
                expected_size: asset.size,
                expected_sha256: asset.sha256.as_str(),
            },
        );
    }
    for func in &manifest.functions {
        declared_files.insert(
            func.path.as_str(),
            DeclaredFile {
                expected_size: func.size,
                expected_sha256: func.sha256.as_str(),
            },
        );
    }

    let mut archive_files = HashSet::new();
    for entry in archive.entries() {
        if entry.is_dir {
            continue;
        }
        let path = entry.path.as_str();
        if path == MANIFEST_ENTRY_PATH || path == SIGNATURE_ENTRY_PATH {
            continue;
        }
        if !declared_files.contains_key(path) {
            return Err(RnxError::new(
                ErrorCode::IntegrityOrphanFile,
                format!("Archive contains undeclared orphan file '{path}'"),
            )
            .with_detail("path", path));
        }
        archive_files.insert(path);
    }

    for &declared_path in declared_files.keys() {
        if !archive_files.contains(declared_path) {
            return Err(RnxError::new(
                ErrorCode::IntegrityMissingFile,
                format!("Declared file '{declared_path}' is missing from archive"),
            )
            .with_detail("path", declared_path));
        }
    }

    let signature = verify_manifest_signature(
        &manifest_bytes,
        sig_bytes.as_deref(),
        &options.signature_policy,
        &manifest.id,
    )?;
    if matches!(signature, SignatureVerification::Unverified) {
        callbacks.on_suspicious(
            &SuspiciousWarning {
                code: SuspiciousCode::UnsignedPackage,
                severity: WarningSeverity::Low,
                path: None,
                detail: format!(
                    "Extension '{}' is not cryptographically signed",
                    manifest.id
                ),
            },
            abort,
        );
        check_abort(abort, "on-suspicious")?;
    }
    callbacks.on_manifest(&manifest, &signature, abort);
    check_abort(abort, "on-manifest")?;

    let total_package_entries = 1 + usize::from(sig_bytes.is_some()) + declared_files.len();
    write_buffered_entry(sink, MANIFEST_ENTRY_PATH, &manifest_bytes)?;
    let mut processed_entries = 1usize;

    if let Some(sig) = &sig_bytes {
        write_buffered_entry(sink, SIGNATURE_ENTRY_PATH, sig)?;
        processed_entries += 1;
    }

    let mut warned_large_archive = false;
    let total_declared = declared_files.len();
    for (idx, (&path, expected)) in declared_files.iter().enumerate() {
        if has_hidden_segment(path) {
            callbacks.on_suspicious(
                &SuspiciousWarning {
                    code: SuspiciousCode::HiddenFilePath,
                    severity: WarningSeverity::Low,
                    path: Some(path.to_owned()),
                    detail: format!("Entry '{path}' contains a dot-prefixed path segment"),
                },
                abort,
            );
            check_abort(abort, "on-suspicious")?;
        }

        let entry = archive.find_entry(path).cloned().ok_or_else(|| {
            RnxError::new(
                ErrorCode::IntegrityMissingFile,
                format!("Declared file '{path}' is missing from archive"),
            )
            .with_detail("path", path)
        })?;

        callbacks.on_entry(
            &EntryEvent {
                path: path.to_owned(),
                declared_size: expected.expected_size,
                compressed_size: entry.compressed_size,
                entry_index: idx + 1,
                total_entries: total_declared,
            },
            abort,
        );
        check_abort(abort, "on-entry")?;

        let mut writer = sink.create_entry(path)?;
        let mut warned_ratio = false;
        let max_ratio = options.limits.max_compression_ratio;
        let min_ratio_bytes = options.limits.min_bytes_for_ratio_check;
        let max_total = options.limits.max_total_uncompressed_size;
        let compressed_denom = entry.compressed_size.max(1) as f64;

        let stats = archive.stream_entry(
            &entry,
            StreamContext {
                max_entry_bytes: options.limits.max_file_size,
                max_entry_error: ErrorCode::ZipEntrySizeLimitExceeded,
                limits: &options.limits,
            },
            &mut total_uncompressed,
            &mut writer,
            |entry_bytes, total_bytes| {
                if !warned_ratio && entry_bytes >= min_ratio_bytes {
                    let ratio = (entry_bytes as f64) / compressed_denom;
                    if ratio >= max_ratio * 0.5 {
                        warned_ratio = true;
                        callbacks.on_suspicious(
                            &SuspiciousWarning {
                                code: SuspiciousCode::HighCompressionRatio,
                                severity: WarningSeverity::Medium,
                                path: Some(path.to_owned()),
                                detail: format!(
                                    "Entry '{path}' compression ratio {ratio:.2} reached 50% of limit ({max_ratio:.2})"
                                ),
                            },
                            abort,
                        );
                        check_abort(abort, "on-suspicious")?;
                    }
                }
                if !warned_large_archive
                    && total_bytes.saturating_mul(5) >= max_total.saturating_mul(4)
                {
                    warned_large_archive = true;
                    callbacks.on_suspicious(
                        &SuspiciousWarning {
                            code: SuspiciousCode::LargeArchiveUsage,
                            severity: WarningSeverity::Medium,
                            path: Some(path.to_owned()),
                            detail: format!(
                                "Total decompressed size {total_bytes} reached 80% of limit ({max_total})"
                            ),
                        },
                        abort,
                    );
                    check_abort(abort, "on-suspicious")?;
                }
                callbacks.on_progress(
                    &ProgressEvent {
                        processed_entries,
                        total_entries: total_package_entries,
                        total_bytes,
                        current_entry: Some(path.to_owned()),
                        current_entry_bytes: entry_bytes,
                    },
                    abort,
                );
                check_abort(abort, "on-progress")
            },
        )?;

        if stats.uncompressed_bytes != expected.expected_size {
            return Err(RnxError::new(
                ErrorCode::IntegrityHashMismatch,
                format!(
                    "Size mismatch for '{path}': expected {}, actual {}",
                    expected.expected_size, stats.uncompressed_bytes
                ),
            )
            .with_detail("path", path)
            .with_detail("expected", expected.expected_size)
            .with_detail("actual", stats.uncompressed_bytes));
        }
        if stats.sha256_hex != expected.expected_sha256 {
            return Err(RnxError::new(
                ErrorCode::IntegrityHashMismatch,
                format!("SHA-256 mismatch for '{path}'"),
            )
            .with_detail("path", path)
            .with_detail("expected", expected.expected_sha256)
            .with_detail("actual", stats.sha256_hex));
        }

        sink.finish_entry(path, writer)?;
        processed_entries += 1;
        callbacks.on_progress(
            &ProgressEvent {
                processed_entries,
                total_entries: total_package_entries,
                total_bytes: total_uncompressed,
                current_entry: Some(path.to_owned()),
                current_entry_bytes: stats.uncompressed_bytes,
            },
            abort,
        );
        check_abort(abort, "on-progress")?;
    }

    Ok(ValidatedPackage {
        manifest,
        signature,
        total_uncompressed_bytes: total_uncompressed,
        processed_entries,
    })
}

fn has_hidden_segment(path: &str) -> bool {
    path.split('/').any(|seg| seg.starts_with('.'))
}

fn check_abort(abort: &AbortHandle, stage: &str) -> Result<(), RnxError> {
    if abort.is_aborted() {
        return Err(RnxError::new(
            ErrorCode::OperationAborted,
            format!("Validation aborted at stage '{stage}'"),
        )
        .with_detail("stage", stage));
    }
    Ok(())
}

fn write_buffered_entry<S: ExtractionSink>(
    sink: &mut S,
    path: &str,
    bytes: &[u8],
) -> Result<(), RnxError> {
    let mut writer = sink.create_entry(path)?;
    writer.write_all(bytes).map_err(|err| {
        RnxError::new(
            ErrorCode::StorageIoError,
            format!("Failed writing '{path}': {err}"),
        )
        .with_detail("reason", err.to_string())
    })?;
    sink.finish_entry(path, writer)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Cursor;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use rnx_test_utils::extension_builder::ExtensionFixtureBuilder;
    use rnx_test_utils::wasm::minimal_echo_wasm;
    use rnx_test_utils::zip_builder::ZipEntrySpec;
    use semver::Version;

    use crate::extract::MemorySink;

    use super::*;

    static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_root(label: &str) -> PathBuf {
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "rnx-core-val-test-{}-{}-{seq}",
            label,
            std::process::id()
        ))
    }

    fn default_options() -> ValidationOptions {
        ValidationOptions::new(Version::parse("1.0.0").unwrap())
    }

    #[derive(Default)]
    struct AbortProbe {
        abort_on_manifest: bool,
        abort_on_entry: bool,
        abort_on_progress: bool,
        abort_on_suspicious: bool,
        progress_calls: usize,
        warnings: Vec<SuspiciousCode>,
    }

    impl ValidationCallbacks for AbortProbe {
        fn on_manifest(
            &mut self,
            _manifest: &Manifest,
            _signature: &SignatureVerification,
            abort: &AbortHandle,
        ) {
            if self.abort_on_manifest {
                abort.abort();
            }
        }

        fn on_entry(&mut self, _entry: &EntryEvent, abort: &AbortHandle) {
            if self.abort_on_entry {
                abort.abort();
            }
        }

        fn on_progress(&mut self, _progress: &ProgressEvent, abort: &AbortHandle) {
            self.progress_calls += 1;
            if self.abort_on_progress && self.progress_calls == 1 {
                abort.abort();
            }
        }

        fn on_suspicious(&mut self, warning: &SuspiciousWarning, abort: &AbortHandle) {
            self.warnings.push(warning.code);
            if self.abort_on_suspicious {
                abort.abort();
            }
        }
    }

    #[test]
    fn extracts_valid_package_to_memory_and_temp_dir() {
        let wasm = minimal_echo_wasm();
        let built = ExtensionFixtureBuilder::new("com.example.ok", "1.0.0")
            .add_asset(
                "assets/hello.txt",
                b"hello world".to_vec(),
                Some("text/plain"),
            )
            .add_function("echo", "wasm/echo.wasm", wasm.clone(), Some("raw"))
            .build();

        let mut mem = MemorySink::new();
        let validated =
            validate_and_extract(Cursor::new(&built.zip_bytes), &mut mem, &default_options())
                .expect("valid extraction");
        assert_eq!(validated.manifest.id, "com.example.ok");
        assert_eq!(validated.processed_entries, 3);
        assert_eq!(mem.entries()["assets/hello.txt"], b"hello world");
        assert_eq!(mem.entries()["wasm/echo.wasm"], wasm);

        let root = temp_root("ok");
        let staging = root.join("staging");
        let dest = root.join("installed");
        let _ = fs::remove_dir_all(&root);
        let validated = validate_and_extract_to_dir(
            Cursor::new(&built.zip_bytes),
            &staging,
            &dest,
            &default_options(),
        )
        .expect("atomic dir extraction");
        assert_eq!(validated.processed_entries, 3);
        assert_eq!(
            fs::read(dest.join("assets/hello.txt")).unwrap(),
            b"hello world"
        );
        assert_eq!(fs::read_dir(&staging).unwrap().count(), 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_orphan_missing_and_tampered_files_with_zero_residue() {
        let root = temp_root("fail");
        let staging = root.join("staging");
        let dest = root.join("installed");
        let _ = fs::remove_dir_all(&root);

        let orphan = ExtensionFixtureBuilder::new("com.example.orphan", "1.0.0")
            .add_extra_entry(ZipEntrySpec::stored("extra.txt", b"sneaky"))
            .build();
        let err = validate_and_extract_to_dir(
            Cursor::new(&orphan.zip_bytes),
            &staging,
            &dest,
            &default_options(),
        )
        .unwrap_err();
        assert_eq!(err.code(), ErrorCode::IntegrityOrphanFile);
        assert!(!dest.exists());
        assert_eq!(fs::read_dir(&staging).unwrap().count(), 0);

        let built_ref = ExtensionFixtureBuilder::new("com.example.missing", "1.0.0")
            .add_asset("assets/a.txt", b"abc".to_vec(), None)
            .build();
        let mut only_manifest = rnx_test_utils::zip_builder::ZipFixtureBuilder::new();
        only_manifest.add_deflated(MANIFEST_ENTRY_PATH, built_ref.manifest_bytes.clone());
        let err = validate_and_extract_to_dir(
            Cursor::new(only_manifest.build()),
            &staging,
            &dest,
            &default_options(),
        )
        .unwrap_err();
        assert_eq!(err.code(), ErrorCode::IntegrityMissingFile);
        assert!(!dest.exists());
        assert_eq!(fs::read_dir(&staging).unwrap().count(), 0);

        let mut tampered_zip = rnx_test_utils::zip_builder::ZipFixtureBuilder::new();
        tampered_zip
            .add_deflated(MANIFEST_ENTRY_PATH, built_ref.manifest_bytes)
            .add_deflated("assets/a.txt", b"xyz".to_vec());
        let err = validate_and_extract_to_dir(
            Cursor::new(tampered_zip.build()),
            &staging,
            &dest,
            &default_options(),
        )
        .unwrap_err();
        assert_eq!(err.code(), ErrorCode::IntegrityHashMismatch);
        assert!(!dest.exists());
        assert_eq!(fs::read_dir(&staging).unwrap().count(), 0);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn aborts_immediately_from_every_callback_and_cleans_up() {
        let root = temp_root("abort");
        let staging = root.join("staging");
        let dest = root.join("installed");
        let _ = fs::remove_dir_all(&root);

        let built = ExtensionFixtureBuilder::new("com.example.abort", "1.0.0")
            .add_asset("assets/.hidden/large.bin", vec![42u8; 48 * 1024], None)
            .build();

        let pre_abort = AbortHandle::new();
        pre_abort.abort();
        let err = validate_and_extract_to_dir_with_callbacks(
            Cursor::new(&built.zip_bytes),
            &staging,
            &dest,
            &default_options(),
            &mut NoopCallbacks,
            &pre_abort,
        )
        .unwrap_err();
        assert_eq!(err.code(), ErrorCode::OperationAborted);
        assert!(!dest.exists());
        assert_eq!(fs::read_dir(&staging).unwrap().count(), 0);

        for probe_kind in ["manifest", "entry", "progress", "suspicious"] {
            let mut probe = AbortProbe {
                abort_on_manifest: probe_kind == "manifest",
                abort_on_entry: probe_kind == "entry",
                abort_on_progress: probe_kind == "progress",
                abort_on_suspicious: probe_kind == "suspicious",
                ..Default::default()
            };
            let abort = AbortHandle::new();
            let err = validate_and_extract_to_dir_with_callbacks(
                Cursor::new(&built.zip_bytes),
                &staging,
                &dest,
                &default_options(),
                &mut probe,
                &abort,
            )
            .unwrap_err();
            assert_eq!(err.code(), ErrorCode::OperationAborted, "case={probe_kind}");
            if probe_kind == "suspicious" {
                assert!(probe.warnings.contains(&SuspiciousCode::HiddenFilePath));
            }
            if probe_kind == "progress" {
                assert_eq!(probe.progress_calls, 1);
            }
            assert!(!dest.exists());
            assert_eq!(fs::read_dir(&staging).unwrap().count(), 0);
        }

        let _ = fs::remove_dir_all(&root);
    }
}
