//! Exports deterministic ZIP and `.wasm` fixture corpora for Node/browser parity tests.

use std::env;
use std::fs;
use std::path::Path;

use rnx_test_utils::extension_builder::ExtensionFixtureBuilder;
use rnx_test_utils::signing::TestKeyPair;
use rnx_test_utils::wasm::{
    bad_abi_version_wasm, echo_wasm_with_max_pages, guest_error_wasm, host_call_chain_wasm,
    infinite_loop_wasm, minimal_echo_wasm, minimal_noop_wasm, oom_memory_grow_wasm,
    stateful_counter_wasm, trap_unreachable_wasm,
};
use rnx_test_utils::zip_builder::{CompressionMethod, ZipEntrySpec, ZipFixtureBuilder};
use serde_json::json;

fn write(dir: &Path, name: &str, bytes: &[u8]) {
    let path = dir.join(name);
    fs::write(&path, bytes)
        .unwrap_or_else(|err| panic!("failed writing {}: {err}", path.display()));
}

fn main() {
    let out_arg = env::args()
        .nth(1)
        .expect("usage: export_corpus <output_dir>");
    let out = Path::new(&out_arg);
    fs::create_dir_all(out).expect("create corpus output dir");

    let kp_a = TestKeyPair::from_seed([10u8; 32]);
    let kp_b = TestKeyPair::from_seed([20u8; 32]);

    // WASM fixtures
    let echo = minimal_echo_wasm();
    let echo_large = echo_wasm_with_max_pages(128);
    let noop = minimal_noop_wasm();
    let counter = stateful_counter_wasm();
    let inf_loop = infinite_loop_wasm();
    let oom = oom_memory_grow_wasm();
    let chain = host_call_chain_wasm();
    let trap = trap_unreachable_wasm();
    let guest_err = guest_error_wasm();
    let bad_abi = bad_abi_version_wasm();

    write(out, "echo.wasm", &echo);
    write(out, "echo_large.wasm", &echo_large);
    write(out, "noop.wasm", &noop);
    write(out, "counter.wasm", &counter);
    write(out, "infinite_loop.wasm", &inf_loop);
    write(out, "oom_grow.wasm", &oom);
    write(out, "host_chain.wasm", &chain);
    write(out, "trap.wasm", &trap);
    write(out, "guest_error.wasm", &guest_err);
    write(out, "bad_abi.wasm", &bad_abi);

    // Valid extension packages (v1 unsigned, v1 signed A, v2 signed A, v2 signed B)
    let valid_unsigned = ExtensionFixtureBuilder::new("com.example.demo", "1.0.0")
        .name("Demo Unsigned")
        .add_asset("assets/hello.txt", b"hello-v1".to_vec(), Some("text/plain"))
        .add_function("echo", "wasm/echo.wasm", echo.clone(), Some("json"))
        .build();
    write(out, "valid_unsigned.zip", &valid_unsigned.zip_bytes);

    let valid_v1_a = ExtensionFixtureBuilder::new("com.example.demo", "1.0.0")
        .name("Demo v1")
        .permissions(["kv.read", "kv.write"])
        .add_asset("assets/hello.txt", b"hello-v1".to_vec(), Some("text/plain"))
        .add_function_with_permissions(
            "echo",
            "wasm/echo.wasm",
            echo.clone(),
            Some("json"),
            Vec::<&str>::new(),
        )
        .add_function_with_permissions(
            "chain",
            "wasm/chain.wasm",
            chain.clone(),
            Some("raw"),
            ["kv.read", "kv.write"],
        )
        .sign(&kp_a)
        .build();
    write(out, "valid_v1_signed_a.zip", &valid_v1_a.zip_bytes);

    let valid_v2_a = ExtensionFixtureBuilder::new("com.example.demo", "2.0.0")
        .name("Demo v2")
        .add_asset("assets/hello.txt", b"hello-v2".to_vec(), Some("text/plain"))
        .add_function("echo", "wasm/echo.wasm", echo, Some("json"))
        .sign(&kp_a)
        .build();
    write(out, "valid_v2_signed_a.zip", &valid_v2_a.zip_bytes);

    let valid_v2_b = ExtensionFixtureBuilder::new("com.example.demo", "2.0.0")
        .name("Demo v2 Untrusted")
        .add_asset("assets/hello.txt", b"hello-b".to_vec(), Some("text/plain"))
        .sign(&kp_b)
        .build();
    write(out, "valid_v2_signed_b.zip", &valid_v2_b.zip_bytes);

    // Malicious / invalid ZIP corpus
    let zip_bomb = ExtensionFixtureBuilder::new("com.example.bomb", "1.0.0")
        .add_asset("assets/bomb.bin", vec![0u8; 512 * 1024], None)
        .build();
    write(out, "zip_bomb.zip", &zip_bomb.zip_bytes);

    let mut spoof_lfh = ZipFixtureBuilder::new();
    spoof_lfh.add_entry(
        ZipEntrySpec::deflated("assets/a.txt", b"hello world!".repeat(10))
            .with_spoofed_lfh_uncompressed_size(1),
    );
    write(out, "spoof_lfh.zip", &spoof_lfh.build());

    let mut spoof_cd = ZipFixtureBuilder::new();
    spoof_cd.add_entry(
        ZipEntrySpec::deflated("assets/a.txt", b"hello world!")
            .with_spoofed_cd_uncompressed_size(999_999),
    );
    write(out, "spoof_cd.zip", &spoof_cd.build());

    let mut cd_crc = ZipFixtureBuilder::new();
    cd_crc
        .add_entry(ZipEntrySpec::stored("assets/a.txt", b"abc").with_spoofed_cd_crc32(0xDEAD_BEEF));
    write(out, "cd_crc_mismatch.zip", &cd_crc.build());

    let mut slip = ZipFixtureBuilder::new();
    slip.add_stored("../escape.txt", b"evil");
    write(out, "zip_slip.zip", &slip.build());

    let mut slip_abs = ZipFixtureBuilder::new();
    slip_abs.add_stored("/etc/passwd", b"evil");
    write(out, "zip_slip_abs.zip", &slip_abs.build());

    let mut symlink = ZipFixtureBuilder::new();
    symlink.add_entry(ZipEntrySpec::symlink("link.txt", "/etc/passwd"));
    write(out, "symlink.zip", &symlink.build());

    let mut dup_exact = ZipFixtureBuilder::new();
    dup_exact
        .add_stored("assets/a.txt", b"1")
        .add_stored("assets/a.txt", b"2");
    write(out, "dup_exact.zip", &dup_exact.build());

    let mut dup_case = ZipFixtureBuilder::new();
    dup_case
        .add_stored("assets/A.txt", b"1")
        .add_stored("assets/a.txt", b"2");
    write(out, "dup_case.zip", &dup_case.build());

    let mut encrypted = ZipFixtureBuilder::new();
    encrypted.add_entry(ZipEntrySpec::stored("enc.txt", b"secret").with_encrypted_flag(true));
    write(out, "encrypted.zip", &encrypted.build());

    let mut bad_comp = ZipFixtureBuilder::new();
    bad_comp.add_entry(ZipEntrySpec::with_method(
        "bz.txt",
        b"raw",
        CompressionMethod::Custom(12),
    ));
    write(out, "bad_compression.zip", &bad_comp.build());

    let orphan = ExtensionFixtureBuilder::new("com.example.orphan", "1.0.0")
        .add_extra_entry(ZipEntrySpec::stored("extra.txt", b"nope"))
        .build();
    write(out, "orphan.zip", &orphan.zip_bytes);

    let ref_pkg = ExtensionFixtureBuilder::new("com.example.ref", "1.0.0")
        .add_asset("assets/a.txt", b"hello".to_vec(), None)
        .build();
    let mut missing = ZipFixtureBuilder::new();
    missing.add_deflated("manifest.json", ref_pkg.manifest_bytes.clone());
    write(out, "missing_file.zip", &missing.build());

    let mut tampered_hash = ZipFixtureBuilder::new();
    tampered_hash
        .add_deflated("manifest.json", ref_pkg.manifest_bytes)
        .add_deflated("assets/a.txt", b"hell0".to_vec());
    write(out, "tampered_hash.zip", &tampered_hash.build());

    let bad_semver = ExtensionFixtureBuilder::new("com.example.badver", "1.0.0")
        .required_app_version(">=9.0.0")
        .build();
    write(out, "bad_semver.zip", &bad_semver.zip_bytes);

    let sig_ref = ExtensionFixtureBuilder::new("com.example.sig", "1.0.0")
        .sign(&kp_a)
        .build();
    let mut tampered_manifest = sig_ref.manifest_bytes.clone();
    tampered_manifest.push(b' ');
    let mut bad_sig = ZipFixtureBuilder::new();
    bad_sig
        .add_deflated("manifest.json", tampered_manifest)
        .add_deflated(
            "manifest.sig",
            sig_ref.signature_bytes.clone().expect("sig bytes"),
        );
    write(out, "tampered_sig.zip", &bad_sig.build());

    let meta = json!({
        "keyA": {
            "publicKey": kp_a.public_key_base64(),
            "fingerprint": kp_a.fingerprint_hex(),
        },
        "keyB": {
            "publicKey": kp_b.public_key_base64(),
            "fingerprint": kp_b.fingerprint_hex(),
        },
    });
    write(
        out,
        "meta.json",
        serde_json::to_string_pretty(&meta).unwrap().as_bytes(),
    );
}
