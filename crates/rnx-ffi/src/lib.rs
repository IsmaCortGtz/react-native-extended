//! C FFI layer exposing `rnx-core` to React Native New Architecture (iOS and Android).

pub mod ffi;
pub mod runtime;
pub mod storage;
pub mod types;
pub mod validate;

/// Returns the underlying `rnx-core` crate version.
#[must_use]
pub fn core_version() -> &'static str {
    rnx_core::CRATE_VERSION
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use rnx_core::callbacks::AbortHandle;
    use rnx_core::error::ErrorCode;
    use rnx_core::manifest::Codec;
    use rnx_test_utils::extension_builder::ExtensionFixtureBuilder;
    use rnx_test_utils::wasm::{host_call_chain_wasm, minimal_echo_wasm};

    use super::core_version;
    use super::runtime::RuntimeState;
    use super::types::normalize_file_path;
    use super::validate::{
        bytes_to_hex_lower, validate_and_extract_bytes_sync, validate_and_extract_file_sync,
        verify_file_sha256,
    };
    use sha2::{Digest, Sha256};

    fn unique_temp_dir(label: &str) -> PathBuf {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "rnx-ffi-test-{label}-{}-{id}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn matches_core_version() {
        assert_eq!(core_version(), rnx_core::CRATE_VERSION);
    }

    #[test]
    fn normalizes_file_uris_and_raw_paths() {
        assert_eq!(
            normalize_file_path("/tmp/ext.zip").expect("raw"),
            PathBuf::from("/tmp/ext.zip")
        );
        assert_eq!(
            normalize_file_path("file:///tmp/my%20ext.zip").expect("file:///"),
            PathBuf::from("/tmp/my ext.zip")
        );
        assert_eq!(
            normalize_file_path("file://localhost/var/data/pkg.zip").expect("localhost"),
            PathBuf::from("/var/data/pkg.zip")
        );
        assert_eq!(
            normalize_file_path("").unwrap_err().code(),
            ErrorCode::ConfigInvalid
        );
        assert_eq!(
            normalize_file_path("file:///tmp/%ZZ.zip")
                .unwrap_err()
                .code(),
            ErrorCode::ConfigInvalid
        );
    }

    #[test]
    fn streams_from_disk_and_cleans_up_on_mid_stream_abort() {
        let dir = unique_temp_dir("validate");
        let zip_path = dir.join("sample pkg.zip");
        let staging = dir.join("staging");
        let dest = dir.join("installed");
        let ext = ExtensionFixtureBuilder::new("com.example.ffi", "1.0.0")
            .add_asset("assets/hi.txt", b"hello world".to_vec(), Some("text/plain"))
            .add_function("echo", "wasm/echo.wasm", minimal_echo_wasm(), Some("raw"))
            .build();
        fs::write(&zip_path, &ext.zip_bytes).expect("write zip");

        let zip_uri = format!(
            "file://{}",
            zip_path.display().to_string().replace(' ', "%20")
        );
        let opts = r#"{"appVersion":"1.0.0"}"#;
        let events = Mutex::new(Vec::new());
        let summary_json = validate_and_extract_file_sync(
            &zip_uri,
            staging.to_str().unwrap(),
            dest.to_str().unwrap(),
            opts,
            &AbortHandle::new(),
            |json| {
                events.lock().unwrap().push(json.to_owned());
                true
            },
        )
        .expect("validate ok");
        assert!(summary_json.contains("\"com.example.ffi\""));
        assert!(!events.lock().unwrap().is_empty());
        assert_eq!(
            fs::read(dest.join("assets/hi.txt")).unwrap(),
            b"hello world"
        );

        let dest_abort = dir.join("aborted");
        let err = validate_and_extract_file_sync(
            &zip_uri,
            staging.to_str().unwrap(),
            dest_abort.to_str().unwrap(),
            opts,
            &AbortHandle::new(),
            |json| !json.contains("\"type\":\"entry\""),
        )
        .unwrap_err();
        assert_eq!(err.code(), ErrorCode::OperationAborted);
        assert!(!dest_abort.exists());
        assert_eq!(fs::read_dir(&staging).unwrap().count(), 0);

        // Byte-based validation happy path and mid-stream abort cleanup.
        let bytes_dest = dir.join("installed-bytes");
        let bytes_summary = validate_and_extract_bytes_sync(
            &ext.zip_bytes,
            staging.to_str().unwrap(),
            bytes_dest.to_str().unwrap(),
            opts,
            &AbortHandle::new(),
            |_| true,
        )
        .expect("validate bytes ok");
        assert!(bytes_summary.contains("\"com.example.ffi\""));
        assert_eq!(
            fs::read(bytes_dest.join("assets/hi.txt")).unwrap(),
            b"hello world"
        );

        let bytes_abort_dest = dir.join("aborted-bytes");
        let bytes_err = validate_and_extract_bytes_sync(
            &ext.zip_bytes,
            staging.to_str().unwrap(),
            bytes_abort_dest.to_str().unwrap(),
            opts,
            &AbortHandle::new(),
            |json| !json.contains("\"type\":\"entry\""),
        )
        .unwrap_err();
        assert_eq!(bytes_err.code(), ErrorCode::OperationAborted);
        assert!(!bytes_abort_dest.exists());
        assert_eq!(fs::read_dir(&staging).unwrap().count(), 0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn verifies_file_sha256_and_detects_tamper() {
        let dir = unique_temp_dir("sha");
        let file = dir.join("blob.bin");
        let data = b"verified-content-12345";
        fs::write(&file, data).expect("write");
        let digest = bytes_to_hex_lower(&Sha256::digest(data));

        verify_file_sha256(file.to_str().unwrap(), &digest, Some(data.len() as u64)).expect("ok");

        let err = verify_file_sha256(file.to_str().unwrap(), &digest, Some(999)).unwrap_err();
        assert_eq!(err.code(), ErrorCode::StorageCorrupted);

        fs::write(&file, b"tampered-content-12345").expect("tamper");
        let err = verify_file_sha256(file.to_str().unwrap(), &digest, None).unwrap_err();
        assert_eq!(err.code(), ErrorCode::StorageCorrupted);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn runs_chained_async_host_calls_timeout_and_abort_on_worker_thread() {
        let state = Arc::new(RuntimeState::new());
        state
            .register_host_function(
                r#"{"name":"kv.get","requiredPermission":"kv.read","defaultCodec":"raw","isAsync":true}"#,
            )
            .expect("register get");
        state
            .register_host_function(
                r#"{"name":"kv.transform","requiredPermission":"kv.write","defaultCodec":"raw","isAsync":true}"#,
            )
            .expect("register transform");

        let key =
            r#"{"extensionId":"com.example.chain","functionName":"chain","sha256":"deadbeef"}"#;
        let wasm = host_call_chain_wasm();
        let req = r#"{"extensionId":"com.example.chain","effectivePermissions":["kv.read","kv.write"],"codec":"raw","limits":{"maxMemoryPages":16,"maxTableElements":1024,"fuelLimit":1000000,"timeoutMs":2000,"maxPayloadBytes":1048576,"verifyOnLoad":"wasm-only"}}"#;

        let (host_tx, host_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let state_bg = Arc::clone(&state);
        state
            .invoke_bytes_on_thread(
                key.to_owned(),
                Some(wasm.clone()),
                req.to_owned(),
                b"seed".to_vec(),
                AbortHandle::new(),
                move |call_id, meta, payload| {
                    host_tx
                        .send((call_id, meta.to_owned(), payload.to_vec()))
                        .unwrap();
                },
                move |res| {
                    done_tx.send(res).unwrap();
                },
            )
            .expect("spawn");

        let (id1, meta1, p1) = host_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("call 1");
        assert!(meta1.contains("kv.get"));
        assert_eq!(p1, b"seed");
        assert!(state_bg.resolve_host_call(id1, Codec::Raw, b"step1".to_vec()));

        let (id2, meta2, p2) = host_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("call 2");
        assert!(meta2.contains("kv.transform"));
        assert_eq!(p2, b"step1");
        assert!(state_bg.resolve_host_call(id2, Codec::Raw, b"final-ok".to_vec()));

        let (out, meta) = done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("done")
            .expect("ok");
        assert_eq!(out.payload, b"final-ok");
        assert_eq!(out.host_calls, 2);
        assert!(meta.contains("\"hostCalls\":2"));

        // Timeout test when host call is never resolved.
        let timeout_req = r#"{"extensionId":"com.example.chain","effectivePermissions":["kv.read","kv.write"],"codec":"raw","limits":{"maxMemoryPages":16,"maxTableElements":1024,"fuelLimit":1000000,"timeoutMs":150,"maxPayloadBytes":1048576,"verifyOnLoad":"wasm-only"}}"#;
        let (done_tx2, done_rx2) = mpsc::channel();
        state
            .invoke_bytes_on_thread(
                key.to_owned(),
                Some(wasm.clone()),
                timeout_req.to_owned(),
                b"wait".to_vec(),
                AbortHandle::new(),
                |_id, _meta, _p| {},
                move |res| {
                    done_tx2.send(res).unwrap();
                },
            )
            .expect("spawn timeout");
        let timeout_err = done_rx2
            .recv_timeout(Duration::from_secs(2))
            .expect("timeout done")
            .unwrap_err();
        assert_eq!(timeout_err.code(), ErrorCode::WasmTimeout);

        // Abort while waiting on suspended host call.
        let abort = AbortHandle::new();
        let abort_trigger = abort.clone();
        let (host_tx3, host_rx3) = mpsc::channel();
        let (done_tx3, done_rx3) = mpsc::channel();
        state
            .invoke_bytes_on_thread(
                key.to_owned(),
                Some(wasm),
                req.to_owned(),
                b"abort-me".to_vec(),
                abort,
                move |id, _meta, _p| {
                    host_tx3.send(id).unwrap();
                },
                move |res| {
                    done_tx3.send(res).unwrap();
                },
            )
            .expect("spawn abort");
        let _ = host_rx3
            .recv_timeout(Duration::from_secs(2))
            .expect("call 3");
        thread::spawn(move || abort_trigger.abort()).join().unwrap();
        let abort_err = done_rx3
            .recv_timeout(Duration::from_secs(2))
            .expect("abort done")
            .unwrap_err();
        assert_eq!(abort_err.code(), ErrorCode::OperationAborted);
    }
}
