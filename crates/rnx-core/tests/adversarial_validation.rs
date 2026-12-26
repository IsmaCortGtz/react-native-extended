//! Exhaustive end-to-end adversarial validation suite for `rnx-core`.

use std::fs;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rnx_core::callbacks::{
    AbortHandle, EntryEvent, ProgressEvent, SuspiciousCode, SuspiciousWarning, ValidationCallbacks,
};
use rnx_core::config::{SignaturePolicy, ValidationLimits, ValidationOptions};
use rnx_core::error::ErrorCode;
use rnx_core::extract::MemorySink;
use rnx_core::manifest::{MANIFEST_ENTRY_PATH, SIGNATURE_ENTRY_PATH};
use rnx_core::signature::SignatureVerification;
use rnx_core::validator::{
    validate_and_extract, validate_and_extract_to_dir, validate_and_extract_to_dir_with_callbacks,
    validate_and_extract_with_callbacks,
};
use rnx_test_utils::extension_builder::ExtensionFixtureBuilder;
use rnx_test_utils::signing::{TestKeyPair, sha256_hex};
use rnx_test_utils::wasm::{minimal_echo_wasm, minimal_noop_wasm};
use rnx_test_utils::zip_builder::{CompressionMethod, ZipEntrySpec, ZipFixtureBuilder};
use semver::Version;
use serde_json::{Value, json};

static DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TestWorkspace {
    root: PathBuf,
    staging: PathBuf,
    dest: PathBuf,
}

impl TestWorkspace {
    fn new(label: &str) -> Self {
        let seq = DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("rnx-core-adv-{label}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let staging = root.join("staging");
        let dest = root.join("installed");
        fs::create_dir_all(&staging).expect("create staging dir");
        Self {
            root,
            staging,
            dest,
        }
    }

    fn assert_clean_failure(&self) {
        assert!(
            !self.dest.exists(),
            "destination directory '{}' must not exist after failure",
            self.dest.display()
        );
        let leftovers = fs::read_dir(&self.staging)
            .expect("staging dir exists")
            .count();
        assert_eq!(
            leftovers,
            0,
            "staging directory '{}' must have zero leftover files",
            self.staging.display()
        );
    }
}

impl Drop for TestWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn default_opts() -> ValidationOptions {
    ValidationOptions::new(Version::parse("1.2.0").unwrap())
}

fn assert_rejected_both_sinks(
    label: &str,
    archive: &[u8],
    opts: &ValidationOptions,
    expected: ErrorCode,
) {
    let mut mem = MemorySink::new();
    let mem_err = validate_and_extract(Cursor::new(archive), &mut mem, opts)
        .expect_err("expected MemorySink rejection");
    assert_eq!(mem_err.code(), expected, "MemorySink mismatch for {label}");
    assert!(
        mem.entries().is_empty(),
        "MemorySink must be cleaned up for {label}"
    );

    let ws = TestWorkspace::new(label);
    let dir_err = validate_and_extract_to_dir(Cursor::new(archive), &ws.staging, &ws.dest, opts)
        .expect_err("expected TempDirSink rejection");
    assert_eq!(dir_err.code(), expected, "TempDirSink mismatch for {label}");
    ws.assert_clean_failure();
}

fn read_u16_le(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn read_u32_le(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

#[derive(Default)]
struct RecordingCallbacks {
    abort_on_manifest: bool,
    abort_on_entry: bool,
    abort_on_progress_at: Option<usize>,
    abort_on_suspicious: bool,
    progress_count: usize,
    warnings: Vec<SuspiciousCode>,
}

impl ValidationCallbacks for RecordingCallbacks {
    fn on_manifest(
        &mut self,
        _manifest: &rnx_core::manifest::Manifest,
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
        self.progress_count += 1;
        if self.abort_on_progress_at == Some(self.progress_count) {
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
fn accepts_valid_signed_and_unsigned_packages_with_dirs_and_mixed_codecs() {
    let kp = TestKeyPair::from_seed([11u8; 32]);
    let echo = minimal_echo_wasm();
    let noop = minimal_noop_wasm();

    let (zip_builder, _, _) = ExtensionFixtureBuilder::new("com.example.full", "1.0.0")
        .name("Full Extension")
        .author("Example Org")
        .permissions(["storage.read"])
        .icon("assets/icon.png")
        .add_asset("assets/icon.png", b"icon-data".to_vec(), Some("image/png"))
        .add_asset("assets/readme.txt", b"hello!".to_vec(), Some("text/plain"))
        .add_function_with_permissions(
            "echo",
            "wasm/echo.wasm",
            echo.clone(),
            Some("raw"),
            ["storage.read"],
        )
        .add_function_with_permissions(
            "noop",
            "wasm/noop.wasm",
            noop.clone(),
            Some("json"),
            Vec::<&str>::new(),
        )
        .add_extra_entry(ZipEntrySpec::stored("assets/", Vec::new()))
        .add_extra_entry(ZipEntrySpec::stored("wasm/", Vec::new()))
        .sign(&kp)
        .build_zip_builder();
    let archive = zip_builder.build();

    let opts = default_opts().with_signature_policy(SignaturePolicy::Pinned {
        trusted_public_keys: vec![kp.public_key_base64()],
    });
    let ws = TestWorkspace::new("happy-signed");
    let validated =
        validate_and_extract_to_dir(Cursor::new(&archive), &ws.staging, &ws.dest, &opts)
            .expect("signed package must validate");
    assert_eq!(validated.manifest.id, "com.example.full");
    assert_eq!(validated.processed_entries, 6);
    assert_eq!(
        validated.signature,
        SignatureVerification::Verified {
            public_key: kp.public_key_base64(),
            fingerprint: kp.fingerprint_hex(),
        }
    );
    assert_eq!(fs::read(ws.dest.join("wasm/echo.wasm")).unwrap(), echo);
    assert_eq!(fs::read(ws.dest.join("wasm/noop.wasm")).unwrap(), noop);
    assert_eq!(fs::read_dir(&ws.staging).unwrap().count(), 0);

    // Unsigned Stored package under None policy
    let unsigned = ExtensionFixtureBuilder::new("com.example.unsigned", "0.2.0")
        .compression(CompressionMethod::Stored)
        .add_asset("assets/data.bin", vec![1u8, 2, 3, 4], None)
        .build();
    let mut mem = MemorySink::new();
    let validated =
        validate_and_extract(Cursor::new(&unsigned.zip_bytes), &mut mem, &default_opts())
            .expect("unsigned package under None policy");
    assert_eq!(validated.signature, SignatureVerification::Skipped);
    assert_eq!(mem.entries()["assets/data.bin"], vec![1u8, 2, 3, 4]);
}

#[test]
fn rejects_zip_bomb_live_by_ratio_and_entry_size() {
    let payload = vec![0u8; 512 * 1024];
    let built = ExtensionFixtureBuilder::new("com.example.bomb", "1.0.0")
        .add_asset("assets/bomb.bin", payload, None)
        .build();

    let ratio_opts = default_opts().with_limits(ValidationLimits {
        max_compression_ratio: 10.0,
        min_bytes_for_ratio_check: 32 * 1024,
        ..Default::default()
    });
    assert_rejected_both_sinks(
        "bomb-ratio",
        &built.zip_bytes,
        &ratio_opts,
        ErrorCode::ZipCompressionRatioExceeded,
    );

    let size_opts = default_opts().with_limits(ValidationLimits {
        max_compression_ratio: 10_000.0,
        max_file_size: 256 * 1024,
        ..Default::default()
    });
    assert_rejected_both_sinks(
        "bomb-size",
        &built.zip_bytes,
        &size_opts,
        ErrorCode::ZipEntrySizeLimitExceeded,
    );
}

#[test]
fn rejects_spoofed_sizes_header_discrepancies_and_overlapping_spans() {
    let cases = [
        (
            "spoof-lfh-small",
            ZipEntrySpec::deflated("assets/a.txt", b"hello world!".repeat(10))
                .with_spoofed_lfh_uncompressed_size(1),
            ErrorCode::ZipHeaderDiscrepancy,
        ),
        (
            "spoof-lfh-large",
            ZipEntrySpec::deflated("assets/a.txt", b"hello world!")
                .with_spoofed_lfh_uncompressed_size(999_999),
            ErrorCode::ZipHeaderDiscrepancy,
        ),
        (
            "spoof-cd-small",
            ZipEntrySpec::deflated("assets/a.txt", b"hello world!")
                .with_spoofed_cd_uncompressed_size(1),
            ErrorCode::ZipHeaderDiscrepancy,
        ),
        (
            "spoof-cd-large",
            ZipEntrySpec::deflated("assets/a.txt", b"hello world!")
                .with_spoofed_cd_uncompressed_size(999_999),
            ErrorCode::ZipHeaderDiscrepancy,
        ),
        (
            "cd-path-mismatch",
            ZipEntrySpec::stored("assets/a.txt", b"abc").with_spoofed_cd_path("assets/b.txt"),
            ErrorCode::ZipHeaderDiscrepancy,
        ),
        (
            "cd-crc-mismatch",
            ZipEntrySpec::stored("assets/a.txt", b"abc").with_spoofed_cd_crc32(0xDEAD_BEEF),
            ErrorCode::ZipHeaderDiscrepancy,
        ),
        (
            "cd-method-mismatch",
            ZipEntrySpec::stored("assets/a.txt", b"abc").with_spoofed_cd_compression(8),
            ErrorCode::ZipHeaderDiscrepancy,
        ),
    ];

    let opts = default_opts();
    for (label, spec, expected) in cases {
        let mut b = ZipFixtureBuilder::new();
        b.add_entry(spec);
        assert_rejected_both_sinks(label, &b.build(), &opts, expected);
    }

    // Craft archive with a valid embedded LFH for b.txt inside a.txt's Stored payload so both
    // LFH/CD cross-checks pass and only span overlap detection stops it.
    let mut b_lfh = Vec::new();
    let b_name = b"b.txt";
    let b_data = b"hi";
    let b_crc = crc32fast::hash(b_data);
    b_lfh.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    b_lfh.extend_from_slice(&20u16.to_le_bytes());
    b_lfh.extend_from_slice(&0x0800u16.to_le_bytes());
    b_lfh.extend_from_slice(&0u16.to_le_bytes());
    b_lfh.extend_from_slice(&0u16.to_le_bytes());
    b_lfh.extend_from_slice(&0x0021u16.to_le_bytes());
    b_lfh.extend_from_slice(&b_crc.to_le_bytes());
    b_lfh.extend_from_slice(&(b_data.len() as u32).to_le_bytes());
    b_lfh.extend_from_slice(&(b_data.len() as u32).to_le_bytes());
    b_lfh.extend_from_slice(&(b_name.len() as u16).to_le_bytes());
    b_lfh.extend_from_slice(&0u16.to_le_bytes());
    b_lfh.extend_from_slice(b_name);
    b_lfh.extend_from_slice(b_data);

    let mut overlapping_builder = ZipFixtureBuilder::new();
    overlapping_builder
        .add_stored("a.txt", b_lfh.clone())
        .add_stored("b.txt", b_data.to_vec());
    let mut overlapping = overlapping_builder.build();

    let eocd_offset = overlapping.len() - 22;
    let cd_offset = read_u32_le(&overlapping, eocd_offset + 16) as usize;
    let first_name_len = read_u16_le(&overlapping, cd_offset + 28) as usize;
    let first_extra_len = read_u16_le(&overlapping, cd_offset + 30) as usize;
    let first_comment_len = read_u16_le(&overlapping, cd_offset + 32) as usize;
    let second_cd = cd_offset + 46 + first_name_len + first_extra_len + first_comment_len;
    let embedded_lfh_offset = (30 + b"a.txt".len()) as u32;
    overlapping[second_cd + 42..second_cd + 46].copy_from_slice(&embedded_lfh_offset.to_le_bytes());

    assert_rejected_both_sinks(
        "overlap-spans",
        &overlapping,
        &opts,
        ErrorCode::ZipInvalidArchive,
    );
}

#[test]
fn rejects_zip_slip_symlinks_duplicates_encrypted_and_bad_compression() {
    let opts = default_opts();

    for (idx, path) in [
        "../escape.txt",
        "/etc/passwd",
        "assets\\evil.txt",
        "assets/foo\0bar",
        "assets/../escape.txt",
    ]
    .into_iter()
    .enumerate()
    {
        let mut b = ZipFixtureBuilder::new();
        b.add_stored(path, b"evil");
        assert_rejected_both_sinks(
            &format!("zip-slip-{idx}"),
            &b.build(),
            &opts,
            ErrorCode::ZipSlipPathRejected,
        );
    }

    let mut symlink = ZipFixtureBuilder::new();
    symlink.add_entry(ZipEntrySpec::symlink("link.txt", "/etc/passwd"));
    assert_rejected_both_sinks(
        "symlink",
        &symlink.build(),
        &opts,
        ErrorCode::ZipSymlinkRejected,
    );

    let mut dup_exact = ZipFixtureBuilder::new();
    dup_exact
        .add_stored("assets/a.txt", b"1")
        .add_stored("assets/a.txt", b"2");
    assert_rejected_both_sinks(
        "dup-exact",
        &dup_exact.build(),
        &opts,
        ErrorCode::ZipDuplicateEntry,
    );

    let mut dup_case = ZipFixtureBuilder::new();
    dup_case
        .add_stored("assets/A.txt", b"1")
        .add_stored("assets/a.txt", b"2");
    assert_rejected_both_sinks(
        "dup-case",
        &dup_case.build(),
        &opts,
        ErrorCode::ZipDuplicateEntry,
    );

    let mut encrypted = ZipFixtureBuilder::new();
    encrypted.add_entry(ZipEntrySpec::stored("enc.txt", b"secret").with_encrypted_flag(true));
    assert_rejected_both_sinks(
        "encrypted",
        &encrypted.build(),
        &opts,
        ErrorCode::ZipEncryptedNotAllowed,
    );

    let mut bad_comp = ZipFixtureBuilder::new();
    bad_comp.add_entry(ZipEntrySpec::with_method(
        "bzip.txt",
        b"raw",
        CompressionMethod::Custom(12),
    ));
    assert_rejected_both_sinks(
        "bad-comp",
        &bad_comp.build(),
        &opts,
        ErrorCode::ZipUnsupportedCompression,
    );
}

#[test]
fn enforces_all_archive_and_manifest_limits() {
    let kp = TestKeyPair::from_seed([5u8; 32]);
    let built = ExtensionFixtureBuilder::new("com.example.limits", "1.0.0")
        .add_asset("assets/one.bin", vec![7u8; 2048], None)
        .add_asset("assets/two.bin", vec![8u8; 2048], None)
        .sign(&kp)
        .build();

    assert_rejected_both_sinks(
        "limit-zip-size",
        &built.zip_bytes,
        &default_opts().with_limits(ValidationLimits {
            max_zip_size: 128,
            ..Default::default()
        }),
        ErrorCode::ZipArchiveSizeLimitExceeded,
    );
    assert_rejected_both_sinks(
        "limit-entries",
        &built.zip_bytes,
        &default_opts().with_limits(ValidationLimits {
            max_entries: 2,
            ..Default::default()
        }),
        ErrorCode::ZipEntryCountLimitExceeded,
    );
    assert_rejected_both_sinks(
        "limit-total-size",
        &built.zip_bytes,
        &default_opts().with_limits(ValidationLimits {
            max_file_size: 4096,
            max_total_uncompressed_size: 4096,
            max_manifest_size: 2048,
            max_signature_size: 1024,
            ..Default::default()
        }),
        ErrorCode::ZipTotalSizeLimitExceeded,
    );
    assert_rejected_both_sinks(
        "limit-manifest-size",
        &built.zip_bytes,
        &default_opts().with_limits(ValidationLimits {
            max_manifest_size: 100,
            ..Default::default()
        }),
        ErrorCode::ZipManifestSizeLimitExceeded,
    );
    assert_rejected_both_sinks(
        "limit-sig-size",
        &built.zip_bytes,
        &default_opts().with_limits(ValidationLimits {
            max_signature_size: 128,
            ..Default::default()
        }),
        ErrorCode::ZipManifestSizeLimitExceeded,
    );

    let mut long_path = ZipFixtureBuilder::new();
    long_path.add_stored(format!("assets/{}.txt", "a".repeat(32)), b"x");
    assert_rejected_both_sinks(
        "limit-path",
        &long_path.build(),
        &default_opts().with_limits(ValidationLimits {
            max_path_length: 20,
            ..Default::default()
        }),
        ErrorCode::ZipPathLengthLimitExceeded,
    );
}

#[test]
fn rejects_missing_manifest_orphans_missing_files_hashes_semver_and_permissions() {
    let opts = default_opts();

    let mut no_manifest = ZipFixtureBuilder::new();
    no_manifest.add_stored("assets/a.txt", b"hi");
    assert_rejected_both_sinks(
        "missing-manifest",
        &no_manifest.build(),
        &opts,
        ErrorCode::ManifestMissing,
    );

    let orphan = ExtensionFixtureBuilder::new("com.example.orphan", "1.0.0")
        .add_extra_entry(ZipEntrySpec::stored("assets/sneaky.txt", b"nope"))
        .build();
    assert_rejected_both_sinks(
        "orphan-file",
        &orphan.zip_bytes,
        &opts,
        ErrorCode::IntegrityOrphanFile,
    );

    let ref_pkg = ExtensionFixtureBuilder::new("com.example.ref", "1.0.0")
        .add_asset("assets/a.txt", b"hello".to_vec(), None)
        .build();
    let mut missing_asset = ZipFixtureBuilder::new();
    missing_asset.add_deflated(MANIFEST_ENTRY_PATH, ref_pkg.manifest_bytes.clone());
    assert_rejected_both_sinks(
        "missing-asset",
        &missing_asset.build(),
        &opts,
        ErrorCode::IntegrityMissingFile,
    );

    let mut bad_hash = ZipFixtureBuilder::new();
    bad_hash
        .add_deflated(MANIFEST_ENTRY_PATH, ref_pkg.manifest_bytes.clone())
        .add_deflated("assets/a.txt", b"hell0".to_vec());
    assert_rejected_both_sinks(
        "bad-hash",
        &bad_hash.build(),
        &opts,
        ErrorCode::IntegrityHashMismatch,
    );

    let mut bad_size = ZipFixtureBuilder::new();
    bad_size
        .add_deflated(MANIFEST_ENTRY_PATH, ref_pkg.manifest_bytes)
        .add_deflated("assets/a.txt", b"hello world".to_vec());
    assert_rejected_both_sinks(
        "bad-size",
        &bad_size.build(),
        &opts,
        ErrorCode::IntegrityHashMismatch,
    );

    let bad_lib = ExtensionFixtureBuilder::new("com.example.badlib", "1.0.0")
        .required_library_version("^9.0.0")
        .build();
    assert_rejected_both_sinks(
        "bad-lib-semver",
        &bad_lib.zip_bytes,
        &opts,
        ErrorCode::ManifestIncompatibleLibraryVersion,
    );

    let bad_app = ExtensionFixtureBuilder::new("com.example.badapp", "1.0.0")
        .required_app_version(">=5.0.0")
        .build();
    assert_rejected_both_sinks(
        "bad-app-semver",
        &bad_app.zip_bytes,
        &opts,
        ErrorCode::ManifestIncompatibleAppVersion,
    );

    let bad_perm = ExtensionFixtureBuilder::new("com.example.badperm", "1.0.0")
        .permissions(["storage.read"])
        .add_function_with_permissions(
            "escape",
            "wasm/escape.wasm",
            minimal_noop_wasm(),
            Some("json"),
            ["network.fetch"],
        )
        .build();
    assert_rejected_both_sinks(
        "bad-perm",
        &bad_perm.zip_bytes,
        &opts,
        ErrorCode::ManifestInvalidPermission,
    );
}

#[test]
fn enforces_ed25519_policies_end_to_end() {
    let kp_a = TestKeyPair::from_seed([10u8; 32]);
    let kp_b = TestKeyPair::from_seed([20u8; 32]);

    let unsigned = ExtensionFixtureBuilder::new("com.example.sig", "1.0.0").build();
    let signed_a = ExtensionFixtureBuilder::new("com.example.sig", "1.0.0")
        .sign(&kp_a)
        .build();
    let signed_b = ExtensionFixtureBuilder::new("com.example.sig", "1.1.0")
        .sign(&kp_b)
        .build();

    // Optional unsigned emits UnsignedPackage warning
    let mut cbs = RecordingCallbacks::default();
    let mut mem = MemorySink::new();
    let validated = validate_and_extract_with_callbacks(
        Cursor::new(&unsigned.zip_bytes),
        &mut mem,
        &default_opts().with_signature_policy(SignaturePolicy::Optional),
        &mut cbs,
        &AbortHandle::new(),
    )
    .expect("optional unsigned");
    assert_eq!(validated.signature, SignatureVerification::Unverified);
    assert!(cbs.warnings.contains(&SuspiciousCode::UnsignedPackage));

    // Pinned trusted vs untrusted vs missing
    let pinned_a = default_opts().with_signature_policy(SignaturePolicy::Pinned {
        trusted_public_keys: vec![kp_a.public_key_base64()],
    });
    assert_rejected_both_sinks(
        "pinned-missing",
        &unsigned.zip_bytes,
        &pinned_a,
        ErrorCode::SignatureMissing,
    );
    assert_rejected_both_sinks(
        "pinned-untrusted",
        &signed_b.zip_bytes,
        &pinned_a,
        ErrorCode::SignatureKeyNotTrusted,
    );

    // TOFU first install + upgrade + rotated key + dropped signature
    let tofu_first = default_opts().with_signature_policy(SignaturePolicy::Tofu {
        pinned_fingerprint: None,
    });
    let mut mem = MemorySink::new();
    let v1 = validate_and_extract(Cursor::new(&signed_a.zip_bytes), &mut mem, &tofu_first)
        .expect("tofu first install");
    let fp = match v1.signature {
        SignatureVerification::Verified { fingerprint, .. } => fingerprint,
        other => panic!("expected verified signature, got {other:?}"),
    };

    let tofu_upgrade = default_opts().with_signature_policy(SignaturePolicy::Tofu {
        pinned_fingerprint: Some(fp),
    });
    let mut mem = MemorySink::new();
    assert!(
        validate_and_extract(Cursor::new(&signed_a.zip_bytes), &mut mem, &tofu_upgrade).is_ok()
    );
    assert_rejected_both_sinks(
        "tofu-rotated",
        &signed_b.zip_bytes,
        &tofu_upgrade,
        ErrorCode::SignatureKeyMismatch,
    );
    assert_rejected_both_sinks(
        "tofu-dropped",
        &unsigned.zip_bytes,
        &tofu_upgrade,
        ErrorCode::SignatureMissing,
    );

    // Tampered manifest with original signature
    let mut tampered_manifest = signed_a.manifest_bytes.clone();
    tampered_manifest.push(b' ');
    let mut tampered_zip = ZipFixtureBuilder::new();
    tampered_zip
        .add_deflated(MANIFEST_ENTRY_PATH, tampered_manifest)
        .add_deflated(
            SIGNATURE_ENTRY_PATH,
            signed_a.signature_bytes.clone().unwrap(),
        );
    assert_rejected_both_sinks(
        "sig-tampered",
        &tampered_zip.build(),
        &default_opts().with_signature_policy(SignaturePolicy::Optional),
        ErrorCode::SignatureInvalid,
    );

    // Sanity check hash helper matches spec expectations
    assert_eq!(sha256_hex(&signed_a.zip_bytes), signed_a.zip_sha256_hex);
}

#[test]
fn aborts_mid_stream_and_serializes_wire_error_json() {
    let built = ExtensionFixtureBuilder::new("com.example.stream", "1.0.0")
        .add_asset("assets/zeros.bin", vec![0u8; 128 * 1024], None)
        .build();

    let opts = default_opts().with_limits(ValidationLimits {
        max_compression_ratio: 10_000.0,
        min_bytes_for_ratio_check: 32 * 1024,
        ..Default::default()
    });
    let ws = TestWorkspace::new("abort-midstream");
    let mut cbs = RecordingCallbacks {
        abort_on_progress_at: Some(2),
        ..Default::default()
    };
    let err = validate_and_extract_to_dir_with_callbacks(
        Cursor::new(&built.zip_bytes),
        &ws.staging,
        &ws.dest,
        &opts,
        &mut cbs,
        &AbortHandle::new(),
    )
    .unwrap_err();
    assert_eq!(err.code(), ErrorCode::OperationAborted);
    assert_eq!(cbs.progress_count, 2);
    ws.assert_clean_failure();

    let wire: Value = serde_json::to_value(&err).expect("serialize wire error");
    assert_eq!(wire["code"], "OPERATION_ABORTED");
    assert_eq!(wire["numericCode"], 1401);
    assert_eq!(wire["category"], "lifecycle");
    assert_eq!(wire["details"]["stage"], json!("on-progress"));
    assert!(wire["message"].is_string());

    // Confirm HighCompressionRatio warning fires before limit trips
    let ratio_opts = default_opts().with_limits(ValidationLimits {
        max_compression_ratio: 500.0,
        min_bytes_for_ratio_check: 32 * 1024,
        ..Default::default()
    });
    let mut cbs = RecordingCallbacks {
        abort_on_suspicious: true,
        ..Default::default()
    };
    let mut mem = MemorySink::new();
    let err = validate_and_extract_with_callbacks(
        Cursor::new(&built.zip_bytes),
        &mut mem,
        &ratio_opts,
        &mut cbs,
        &AbortHandle::new(),
    )
    .unwrap_err();
    assert_eq!(err.code(), ErrorCode::OperationAborted);
    assert!(cbs.warnings.contains(&SuspiciousCode::HighCompressionRatio));
    assert!(mem.entries().is_empty());
}
