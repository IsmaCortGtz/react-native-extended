//! Comprehensive integration test suite for the `wasmi` runtime (`0001/P2.6`).

use std::io::Cursor;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use rnx_core::callbacks::AbortHandle;
use rnx_core::config::{RuntimeLimits, SignaturePolicy, ValidationOptions};
use rnx_core::error::ErrorCode;
use rnx_core::extract::MemorySink;
use rnx_core::manifest::Codec;
use rnx_core::runtime::abi::{decode_json, decode_msgpack, encode_json, encode_msgpack};
use rnx_core::runtime::cache::ModuleCacheKey;
use rnx_core::runtime::executor::{
    HostCallRequest, HostCallResult, InvocationRequest, InvocationStep, WasmRuntime,
};
use rnx_core::runtime::permissions::{FnPermissionChecker, HostFunctionRegistry, HostFunctionSpec};
use rnx_core::validator::validate_and_extract;
use rnx_test_utils::extension_builder::ExtensionFixtureBuilder;
use rnx_test_utils::signing::TestKeyPair;
use rnx_test_utils::wasm::{
    bad_abi_version_wasm, echo_wasm_with_max_pages, guest_error_wasm, host_call_chain_wasm,
    infinite_loop_wasm, minimal_echo_wasm, oom_memory_grow_wasm, stateful_counter_wasm,
    trap_unreachable_wasm,
};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

fn build_chain_runtime() -> WasmRuntime {
    let mut registry = HostFunctionRegistry::new();
    registry
        .register(
            HostFunctionSpec::new("kv.get")
                .with_permission("kv.read")
                .async_call(true),
        )
        .register(
            HostFunctionSpec::new("kv.transform")
                .with_permission("kv.write")
                .async_call(true),
        );
    WasmRuntime::with_registry(registry)
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PayloadDoc {
    tag: String,
    count: u32,
    #[serde(with = "raw_bytes")]
    blob: Vec<u8>,
}

mod raw_bytes {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], ser: S) -> Result<S::Ok, S::Error> {
        ser.serialize_bytes(bytes)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(de: D) -> Result<Vec<u8>, D::Error> {
        Vec::<u8>::deserialize(de)
    }
}

#[test]
fn isolates_state_across_repeated_invocations_of_cached_module() {
    let runtime = WasmRuntime::new();
    let compiled = runtime
        .compile_and_cache(
            ModuleCacheKey::new("com.example.iso", "counter", "c1"),
            &stateful_counter_wasm(),
        )
        .expect("compile counter");

    for _ in 0..5 {
        let out = runtime
            .invoke_sync(
                &compiled,
                InvocationRequest::new("com.example.iso", Codec::Raw, Vec::new()),
                |_| panic!("unexpected host call"),
            )
            .expect("invoke counter");
        assert_eq!(out.payload.len(), 8);
        let global_val = u32::from_le_bytes(out.payload[0..4].try_into().unwrap());
        let memory_val = u32::from_le_bytes(out.payload[4..8].try_into().unwrap());
        assert_eq!(global_val, 1);
        assert_eq!(memory_val, 1);
    }
}

#[test]
fn terminates_infinite_loops_via_fuel_timeout_and_cross_thread_abort() {
    let runtime = WasmRuntime::new();
    let compiled = runtime
        .compile_and_cache(
            ModuleCacheKey::new("com.example.loop", "spin", "l1"),
            &infinite_loop_wasm(),
        )
        .expect("compile spin");

    let fuel_err = runtime
        .invoke_sync(
            &compiled,
            InvocationRequest::new("com.example.loop", Codec::Raw, Vec::new()).with_limits(
                RuntimeLimits {
                    fuel_limit: 25_000,
                    timeout_ms: 5_000,
                    ..Default::default()
                },
            ),
            |_| panic!("unexpected host call"),
        )
        .unwrap_err();
    assert_eq!(fuel_err.code(), ErrorCode::WasmOutOfFuel);

    let timeout_err = runtime
        .invoke_sync(
            &compiled,
            InvocationRequest::new("com.example.loop", Codec::Raw, Vec::new()).with_limits(
                RuntimeLimits {
                    fuel_limit: u64::MAX / 2,
                    timeout_ms: 20,
                    ..Default::default()
                },
            ),
            |_| panic!("unexpected host call"),
        )
        .unwrap_err();
    assert_eq!(timeout_err.code(), ErrorCode::WasmTimeout);

    let abort = AbortHandle::new();
    let abort_sender = abort.clone();
    let handle = thread::spawn(move || {
        thread::sleep(Duration::from_millis(15));
        abort_sender.abort();
    });
    let abort_err = runtime
        .invoke_sync(
            &compiled,
            InvocationRequest::new("com.example.loop", Codec::Raw, Vec::new())
                .with_limits(RuntimeLimits {
                    fuel_limit: u64::MAX / 2,
                    timeout_ms: 5_000,
                    ..Default::default()
                })
                .with_abort(abort),
            |_| panic!("unexpected host call"),
        )
        .unwrap_err();
    handle.join().expect("abort thread joined");
    assert_eq!(abort_err.code(), ErrorCode::OperationAborted);
}

#[test]
fn enforces_oom_memory_grow_initial_limit_and_declared_max_requirement() {
    let runtime = WasmRuntime::new();
    let compiled = runtime
        .compile_and_cache(
            ModuleCacheKey::new("com.example.mem", "oom", "m1"),
            &oom_memory_grow_wasm(),
        )
        .expect("compile oom");

    let oom_err = runtime
        .invoke_sync(
            &compiled,
            InvocationRequest::new("com.example.mem", Codec::Raw, Vec::new()).with_limits(
                RuntimeLimits {
                    max_memory_pages: 64,
                    ..Default::default()
                },
            ),
            |_| panic!("unexpected host call"),
        )
        .unwrap_err();
    assert_eq!(oom_err.code(), ErrorCode::WasmMemoryLimitExceeded);

    let missing_max_err = runtime
        .invoke_sync(
            &compiled,
            InvocationRequest::new("com.example.mem", Codec::Raw, Vec::new())
                .with_limits(RuntimeLimits::default())
                .require_declared_max(true),
            |_| panic!("unexpected host call"),
        )
        .unwrap_err();
    assert_eq!(missing_max_err.code(), ErrorCode::WasmMemoryLimitExceeded);

    let big_init_wat = r#"
        (module
          (memory (export "memory") 8 16)
          (func (export "rnx_alloc") (param i32) (result i32) (i32.const 0))
          (func (export "rnx_dealloc") (param i32 i32))
          (func (export "rnx_invoke") (param i32 i32) (result i64) (i64.const 0))
        )
    "#;
    let big_init = wat::parse_str(big_init_wat).unwrap();
    let big_compiled = runtime
        .compile_and_cache(
            ModuleCacheKey::new("com.example.mem", "big", "m2"),
            &big_init,
        )
        .expect("compile big_init");
    let init_err = runtime
        .invoke_sync(
            &big_compiled,
            InvocationRequest::new("com.example.mem", Codec::Raw, Vec::new()).with_limits(
                RuntimeLimits {
                    max_memory_pages: 4,
                    ..Default::default()
                },
            ),
            |_| panic!("unexpected host call"),
        )
        .unwrap_err();
    assert_eq!(init_err.code(), ErrorCode::WasmMemoryLimitExceeded);
}

#[test]
fn surfaces_traps_guest_errors_and_unsupported_abi_version() {
    let runtime = WasmRuntime::new();

    let trap_mod = runtime
        .compile_and_cache(
            ModuleCacheKey::new("com.example.err", "trap", "e1"),
            &trap_unreachable_wasm(),
        )
        .expect("compile trap");
    assert_eq!(
        runtime
            .invoke_sync(
                &trap_mod,
                InvocationRequest::new("com.example.err", Codec::Raw, Vec::new()),
                |_| panic!("unexpected"),
            )
            .unwrap_err()
            .code(),
        ErrorCode::WasmTrap
    );

    let guest_err_mod = runtime
        .compile_and_cache(
            ModuleCacheKey::new("com.example.err", "guest", "e2"),
            &guest_error_wasm(),
        )
        .expect("compile guest error");
    let guest_err = runtime
        .invoke_sync(
            &guest_err_mod,
            InvocationRequest::new("com.example.err", Codec::Raw, Vec::new()),
            |_| panic!("unexpected"),
        )
        .unwrap_err();
    assert_eq!(guest_err.code(), ErrorCode::WasmGuestError);
    assert_eq!(guest_err.details()["guestCode"], "GUEST_BOOM");

    let bad_abi_mod = runtime
        .compile_and_cache(
            ModuleCacheKey::new("com.example.err", "abi", "e3"),
            &bad_abi_version_wasm(),
        )
        .expect("compile bad abi");
    assert_eq!(
        runtime
            .invoke_sync(
                &bad_abi_mod,
                InvocationRequest::new("com.example.err", Codec::Raw, Vec::new()),
                |_| panic!("unexpected"),
            )
            .unwrap_err()
            .code(),
        ErrorCode::AbiUnsupportedVersion
    );
}

#[test]
fn round_trips_json_msgpack_and_2mib_raw_and_enforces_payload_limit() {
    let runtime = WasmRuntime::new();
    let echo = runtime
        .compile_and_cache(
            ModuleCacheKey::new("com.example.codec", "echo", "k1"),
            &echo_wasm_with_max_pages(128),
        )
        .expect("compile echo");

    let json_in = encode_json(&json!({ "msg": "hello", "values": [1, 2, 3] })).unwrap();
    let json_out = runtime
        .invoke_sync(
            &echo,
            InvocationRequest::new("com.example.codec", Codec::Json, json_in),
            |_| panic!("unexpected"),
        )
        .expect("json invoke");
    assert_eq!(json_out.codec, Codec::Json);
    assert_eq!(
        decode_json::<Value>(&json_out.payload).unwrap()["msg"],
        "hello"
    );

    let doc = PayloadDoc {
        tag: "frame".to_owned(),
        count: 7,
        blob: vec![0xDE, 0xAD, 0xBE, 0xEF],
    };
    let mp_out = runtime
        .invoke_sync(
            &echo,
            InvocationRequest::new(
                "com.example.codec",
                Codec::Msgpack,
                encode_msgpack(&doc).unwrap(),
            ),
            |_| panic!("unexpected"),
        )
        .expect("msgpack invoke");
    assert_eq!(mp_out.codec, Codec::Msgpack);
    assert_eq!(decode_msgpack::<PayloadDoc>(&mp_out.payload).unwrap(), doc);

    // 2 MiB raw binary buffer (no intermediate JSON/base64 serialization)
    let raw_in: Vec<u8> = (0..(2 * 1024 * 1024)).map(|i| (i % 253) as u8).collect();
    let raw_out = runtime
        .invoke_sync(
            &echo,
            InvocationRequest::new("com.example.codec", Codec::Raw, raw_in.clone()).with_limits(
                RuntimeLimits {
                    max_memory_pages: 128,
                    max_payload_bytes: 4 * 1024 * 1024,
                    ..Default::default()
                },
            ),
            |_| panic!("unexpected"),
        )
        .expect("2 MiB raw invoke");
    assert_eq!(raw_out.codec, Codec::Raw);
    assert_eq!(raw_out.payload, raw_in);

    let too_large = runtime
        .invoke_sync(
            &echo,
            InvocationRequest::new("com.example.codec", Codec::Raw, vec![0u8; 1025]).with_limits(
                RuntimeLimits {
                    max_payload_bytes: 1024,
                    ..Default::default()
                },
            ),
            |_| panic!("unexpected"),
        )
        .unwrap_err();
    assert_eq!(too_large.code(), ErrorCode::AbiPayloadTooLarge);
}

#[test]
fn enforces_static_dynamic_permissions_and_max_host_calls() {
    let mut runtime = build_chain_runtime();
    let compiled = runtime
        .compile_and_cache(
            ModuleCacheKey::new("com.example.perm", "chain", "p1"),
            &host_call_chain_wasm(),
        )
        .expect("compile chain");

    // Static linking rejects missing kv.write before execution
    let static_err = runtime
        .invoke_sync(
            &compiled,
            InvocationRequest::new("com.example.perm", Codec::Raw, b"k".to_vec())
                .with_permissions(["kv.read"]),
            |_| panic!("must not execute without static permission"),
        )
        .unwrap_err();
    assert_eq!(static_err.code(), ErrorCode::PermissionDenied);
    assert_eq!(static_err.details()["permission"], "kv.write");

    // max_host_calls cap halts runaway host-call chains
    let cap_err = runtime
        .invoke_sync(
            &compiled,
            InvocationRequest::new("com.example.perm", Codec::Raw, b"k".to_vec())
                .with_permissions(["kv.read", "kv.write"])
                .with_max_host_calls(Some(1)),
            |_| HostCallResult::Ok {
                codec: Codec::Raw,
                payload: b"v".to_vec(),
            },
        )
        .unwrap_err();
    assert_eq!(cap_err.code(), ErrorCode::WasmTrap);

    // Dynamic permission checker blocks kv.transform without calling handler
    runtime.set_permission_checker(Arc::new(FnPermissionChecker::new(|req| {
        req.host_function != "kv.transform"
    })));
    let mut seen = Vec::new();
    let dyn_err = runtime
        .invoke_sync(
            &compiled,
            InvocationRequest::new("com.example.perm", Codec::Raw, b"k".to_vec())
                .with_permissions(["kv.read", "kv.write"]),
            |req| {
                seen.push(req.host_function.clone());
                HostCallResult::Ok {
                    codec: Codec::Raw,
                    payload: b"v".to_vec(),
                }
            },
        )
        .unwrap_err();
    assert_eq!(seen, vec!["kv.get"]);
    assert_eq!(dyn_err.code(), ErrorCode::WasmGuestError);
    assert_eq!(dyn_err.details()["guestCode"], "PERMISSION_DENIED");
}

#[test]
fn executes_chained_async_host_calls_on_background_thread() {
    let runtime = build_chain_runtime();
    let compiled = runtime
        .compile_and_cache(
            ModuleCacheKey::new("com.example.async", "chain", "a1"),
            &host_call_chain_wasm(),
        )
        .expect("compile chain");

    let (req_tx, req_rx) = mpsc::channel::<HostCallRequest>();
    let (res_tx, res_rx) = mpsc::channel::<HostCallResult>();

    let worker = thread::spawn(move || -> Result<_, rnx_core::error::RnxError> {
        let mut step = runtime.start_invocation(
            &compiled,
            InvocationRequest::new("com.example.async", Codec::Raw, b"greeting".to_vec())
                .with_permissions(["kv.read", "kv.write"]),
        )?;
        loop {
            match step {
                InvocationStep::Finished(out) => return Ok(out),
                InvocationStep::HostCall {
                    request,
                    continuation,
                } => {
                    req_tx.send(request).expect("send host call");
                    let reply = res_rx.recv().expect("recv host reply");
                    step = continuation.resume(reply)?;
                }
            }
        }
    });

    // Simulate async host fulfilling kv.get
    let call1 = req_rx.recv().expect("first async call");
    assert_eq!(call1.host_function, "kv.get");
    assert_eq!(call1.payload, b"greeting");
    res_tx
        .send(HostCallResult::Ok {
            codec: Codec::Raw,
            payload: b"hola".to_vec(),
        })
        .expect("send reply 1");

    // Simulate async host fulfilling kv.transform
    let call2 = req_rx.recv().expect("second async call");
    assert_eq!(call2.host_function, "kv.transform");
    assert_eq!(call2.payload, b"hola");
    res_tx
        .send(HostCallResult::Ok {
            codec: Codec::Raw,
            payload: b"HOLA MUNDO".to_vec(),
        })
        .expect("send reply 2");

    let output = worker.join().expect("worker joined").expect("ok output");
    assert_eq!(output.payload, b"HOLA MUNDO");
    assert_eq!(output.host_calls, 2);
}

#[test]
fn validates_signed_zip_then_executes_extracted_wasm_modules() {
    let kp = TestKeyPair::from_seed([33u8; 32]);
    let built = ExtensionFixtureBuilder::new("com.example.pipeline", "1.0.0")
        .permissions(["kv.read", "kv.write"])
        .add_function_with_permissions(
            "echo",
            "wasm/echo.wasm",
            minimal_echo_wasm(),
            Some("json"),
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

    let mut sink = MemorySink::new();
    let val_opts = ValidationOptions::new(Version::parse("1.0.0").unwrap()).with_signature_policy(
        SignaturePolicy::Pinned {
            trusted_public_keys: vec![kp.public_key_base64()],
        },
    );
    let validated =
        validate_and_extract(Cursor::new(&built.zip_bytes), &mut sink, &val_opts).expect("valid");

    let runtime = build_chain_runtime();
    let entries = sink.into_entries();

    let echo_fn = &validated.manifest.functions[0];
    let echo_mod = runtime
        .compile_and_cache(
            ModuleCacheKey::new(&validated.manifest.id, &echo_fn.name, &echo_fn.sha256),
            &entries[&echo_fn.path],
        )
        .expect("compile echo");
    let echo_out = runtime
        .invoke_sync(
            &echo_mod,
            InvocationRequest::new(
                &validated.manifest.id,
                echo_fn.effective_input_codec(),
                br#"{"ok":true}"#.to_vec(),
            )
            .with_permissions(
                echo_fn
                    .effective_permissions(&validated.manifest.permissions)
                    .iter()
                    .cloned(),
            ),
            |_| panic!("echo must not invoke host"),
        )
        .expect("run echo");
    assert_eq!(echo_out.payload, br#"{"ok":true}"#);

    let chain_fn = &validated.manifest.functions[1];
    let chain_mod = runtime
        .compile_and_cache(
            ModuleCacheKey::new(&validated.manifest.id, &chain_fn.name, &chain_fn.sha256),
            &entries[&chain_fn.path],
        )
        .expect("compile chain");
    let chain_out = runtime
        .invoke_sync(
            &chain_mod,
            InvocationRequest::new(
                &validated.manifest.id,
                chain_fn.effective_input_codec(),
                b"seed".to_vec(),
            )
            .with_permissions(
                chain_fn
                    .effective_permissions(&validated.manifest.permissions)
                    .iter()
                    .cloned(),
            ),
            |req| match req.host_function.as_str() {
                "kv.get" => HostCallResult::Ok {
                    codec: Codec::Raw,
                    payload: b"step1".to_vec(),
                },
                "kv.transform" => HostCallResult::Ok {
                    codec: Codec::Raw,
                    payload: [req.payload.as_slice(), b"->step2"].concat(),
                },
                other => panic!("unexpected host fn {other}"),
            },
        )
        .expect("run chain");
    assert_eq!(chain_out.payload, b"step1->step2");
}
