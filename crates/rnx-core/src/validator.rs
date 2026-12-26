//! End-to-end streaming package validator combining ZIP checks, manifest rules, SHA-256
//! integrity verification, and atomic extraction.

use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Seek, Write};
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;

use serde::Serialize;

use crate::config::ValidationOptions;
use crate::error::{ErrorCode, RnxError};
use crate::extract::ExtractionSink;
#[cfg(not(target_arch = "wasm32"))]
use crate::extract::TempDirSink;
use crate::manifest::{MANIFEST_ENTRY_PATH, Manifest, SIGNATURE_ENTRY_PATH};
use crate::zip::{StreamContext, ZipArchiveReader};

/// Outcome of manifest signature verification attached to a [`ValidatedPackage`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum SignatureVerification {
    /// Signature verification was skipped (`signaturePolicy: "none"`).
    Skipped,
}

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

/// Validates a `.zip` package stream and extracts verified files into `sink`.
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
    let result = validate_and_extract_inner(reader, sink, options);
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
    let mut sink = TempDirSink::new(staging_root)?;
    let validated = validate_and_extract(reader, &mut sink, options)?;
    sink.commit_to(dest_dir)?;
    Ok(validated)
}

fn validate_and_extract_inner<R, S>(
    reader: R,
    sink: &mut S,
    options: &ValidationOptions,
) -> Result<ValidatedPackage, RnxError>
where
    R: Read + Seek,
    S: ExtractionSink,
{
    options.validate()?;
    let mut archive = ZipArchiveReader::open(reader, &options.limits)?;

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
        |_, _| Ok(()),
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
            |_, _| Ok(()),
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

    write_buffered_entry(sink, MANIFEST_ENTRY_PATH, &manifest_bytes)?;
    let mut processed_entries = 1usize;

    if let Some(sig) = &sig_bytes {
        write_buffered_entry(sink, SIGNATURE_ENTRY_PATH, sig)?;
        processed_entries += 1;
    }

    for (&path, expected) in &declared_files {
        let entry = archive.find_entry(path).cloned().ok_or_else(|| {
            RnxError::new(
                ErrorCode::IntegrityMissingFile,
                format!("Declared file '{path}' is missing from archive"),
            )
            .with_detail("path", path)
        })?;
        let mut writer = sink.create_entry(path)?;
        let stats = archive.stream_entry(
            &entry,
            StreamContext {
                max_entry_bytes: options.limits.max_file_size,
                max_entry_error: ErrorCode::ZipEntrySizeLimitExceeded,
                limits: &options.limits,
            },
            &mut total_uncompressed,
            &mut writer,
            |_, _| Ok(()),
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
    }

    Ok(ValidatedPackage {
        manifest,
        signature: SignatureVerification::Skipped,
        total_uncompressed_bytes: total_uncompressed,
        processed_entries,
    })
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

        // Orphan file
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

        // Missing file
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

        // Tampered asset hash (valid ZIP CRC, wrong manifest SHA-256)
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
}
