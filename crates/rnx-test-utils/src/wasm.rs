//! Minimal deterministic ABI v1 WebAssembly fixtures and envelope helpers.

/// Current Host-to-WASM ABI version (`docs/spec/abi.md`).
pub const ABI_VERSION: u32 = 1;
/// Fixed header size in bytes for every ABI v1 envelope.
pub const ENVELOPE_HEADER_LEN: usize = 8;
/// Envelope kind for requests (Host -> Guest or Guest -> Host).
pub const KIND_REQUEST: u8 = 0x00;
/// Envelope kind for successful responses.
pub const KIND_RESPONSE_OK: u8 = 0x01;
/// Envelope kind for error responses.
pub const KIND_RESPONSE_ERROR: u8 = 0x02;
/// Codec ID for zero-serialization binary payloads (`raw`).
pub const CODEC_RAW: u8 = 0x00;
/// Codec ID for MessagePack binary payloads (`msgpack`).
pub const CODEC_MSGPACK: u8 = 0x01;
/// Codec ID for UTF-8 JSON payloads (`json`).
pub const CODEC_JSON: u8 = 0x02;

/// Encodes an ABI v1 8-byte little-endian envelope header followed by `payload`.
///
/// # Panics
///
/// Panics if `payload.len()` does not fit in `u32`.
#[must_use]
pub fn encode_envelope(kind: u8, codec: u8, payload: &[u8]) -> Vec<u8> {
    let payload_len = u32::try_from(payload.len()).expect("envelope payload exceeds u32");
    let mut buf = Vec::with_capacity(ENVELOPE_HEADER_LEN + payload.len());
    buf.push(u8::try_from(ABI_VERSION).expect("ABI_VERSION fits in u8"));
    buf.push(kind);
    buf.push(codec);
    buf.push(0x00); // reserved flags
    buf.extend_from_slice(&payload_len.to_le_bytes());
    buf.extend_from_slice(payload);
    buf
}

/// Returns a deterministic ABI v1 `.wasm` module that always replies with an empty `raw` OK envelope.
///
/// # Panics
///
/// Panics if the embedded WAT source fails to assemble.
#[must_use]
pub fn minimal_noop_wasm() -> Vec<u8> {
    const NOOP_WAT: &str = r#"
(module
  (memory (export "memory") 1 4)
  (global $bump (mut i32) (i32.const 1024))

  (func (export "rnx_abi_version") (result i32)
    (i32.const 1)
  )

  (func $rnx_alloc (export "rnx_alloc") (param $size i32) (result i32)
    (local $ptr i32)
    (local $aligned i32)
    (local $end i32)
    (local $cur_pages i32)
    (local $mem_bytes i32)
    (local $needed_pages i32)
    (if (i32.or (i32.eqz (local.get $size)) (i32.gt_u (local.get $size) (i32.const 262144)))
      (then (return (i32.const 0)))
    )
    (local.set $aligned (i32.and (i32.add (local.get $size) (i32.const 7)) (i32.const -8)))
    (local.set $ptr (global.get $bump))
    (local.set $end (i32.add (local.get $ptr) (local.get $aligned)))
    (if (i32.or (i32.lt_u (local.get $end) (local.get $ptr)) (i32.gt_u (local.get $end) (i32.const 262144)))
      (then (return (i32.const 0)))
    )
    (local.set $cur_pages (memory.size))
    (local.set $mem_bytes (i32.shl (local.get $cur_pages) (i32.const 16)))
    (if (i32.gt_u (local.get $end) (local.get $mem_bytes))
      (then
        (local.set $needed_pages
          (i32.sub
            (i32.shr_u (i32.add (local.get $end) (i32.const 65535)) (i32.const 16))
            (local.get $cur_pages)
          )
        )
        (if (i32.eq (memory.grow (local.get $needed_pages)) (i32.const -1))
          (then (return (i32.const 0)))
        )
      )
    )
    (global.set $bump (local.get $end))
    (local.get $ptr)
  )

  (func (export "rnx_dealloc") (param $ptr i32) (param $size i32)
    ;; Bump allocator does not reclaim memory within an ephemeral invocation.
  )

  (func (export "rnx_invoke") (param $req_ptr i32) (param $req_len i32) (result i64)
    (local $res_ptr i32)
    (local.set $res_ptr (call $rnx_alloc (i32.const 8)))
    (if (i32.eqz (local.get $res_ptr))
      (then (return (i64.const 0)))
    )
    ;; Header: version=1, kind=1 (Response OK), codec=0 (raw), flags=0, payload_len=0
    (i32.store8 (local.get $res_ptr) (i32.const 1))
    (i32.store8 (i32.add (local.get $res_ptr) (i32.const 1)) (i32.const 1))
    (i32.store8 (i32.add (local.get $res_ptr) (i32.const 2)) (i32.const 0))
    (i32.store8 (i32.add (local.get $res_ptr) (i32.const 3)) (i32.const 0))
    (i32.store (i32.add (local.get $res_ptr) (i32.const 4)) (i32.const 0))
    (i64.or
      (i64.shl (i64.extend_i32_u (local.get $res_ptr)) (i64.const 32))
      (i64.const 8)
    )
  )
)
"#;
    wat::parse_str(NOOP_WAT).expect("valid minimal_noop_wasm WAT")
}

/// Returns a deterministic ABI v1 `.wasm` module that validates request envelopes and echoes
/// `(codec, payload)` back as a `Response OK` envelope.
///
/// # Panics
///
/// Panics if the embedded WAT source fails to assemble.
#[must_use]
pub fn minimal_echo_wasm() -> Vec<u8> {
    const ECHO_WAT: &str = r#"
(module
  (memory (export "memory") 1 16)
  (global $bump (mut i32) (i32.const 1024))
  (data (i32.const 64) "invalid envelope")

  (func (export "rnx_abi_version") (result i32)
    (i32.const 1)
  )

  (func $rnx_alloc (export "rnx_alloc") (param $size i32) (result i32)
    (local $ptr i32)
    (local $aligned i32)
    (local $end i32)
    (local $cur_pages i32)
    (local $mem_bytes i32)
    (local $needed_pages i32)
    (if (i32.or (i32.eqz (local.get $size)) (i32.gt_u (local.get $size) (i32.const 1048576)))
      (then (return (i32.const 0)))
    )
    (local.set $aligned (i32.and (i32.add (local.get $size) (i32.const 7)) (i32.const -8)))
    (local.set $ptr (global.get $bump))
    (local.set $end (i32.add (local.get $ptr) (local.get $aligned)))
    (if (i32.or (i32.lt_u (local.get $end) (local.get $ptr)) (i32.gt_u (local.get $end) (i32.const 1048576)))
      (then (return (i32.const 0)))
    )
    (local.set $cur_pages (memory.size))
    (local.set $mem_bytes (i32.shl (local.get $cur_pages) (i32.const 16)))
    (if (i32.gt_u (local.get $end) (local.get $mem_bytes))
      (then
        (local.set $needed_pages
          (i32.sub
            (i32.shr_u (i32.add (local.get $end) (i32.const 65535)) (i32.const 16))
            (local.get $cur_pages)
          )
        )
        (if (i32.eq (memory.grow (local.get $needed_pages)) (i32.const -1))
          (then (return (i32.const 0)))
        )
      )
    )
    (global.set $bump (local.get $end))
    (local.get $ptr)
  )

  (func (export "rnx_dealloc") (param $ptr i32) (param $size i32)
    ;; Bump allocator does not reclaim memory within an ephemeral invocation.
  )

  (func $make_error (result i64)
    (local $res_ptr i32)
    (local.set $res_ptr (call $rnx_alloc (i32.const 24)))
    (if (i32.eqz (local.get $res_ptr))
      (then (return (i64.const 0)))
    )
    ;; Header: version=1, kind=2 (Response Error), codec=0 (raw), flags=0, payload_len=16
    (i32.store8 (local.get $res_ptr) (i32.const 1))
    (i32.store8 (i32.add (local.get $res_ptr) (i32.const 1)) (i32.const 2))
    (i32.store8 (i32.add (local.get $res_ptr) (i32.const 2)) (i32.const 0))
    (i32.store8 (i32.add (local.get $res_ptr) (i32.const 3)) (i32.const 0))
    (i32.store (i32.add (local.get $res_ptr) (i32.const 4)) (i32.const 16))
    ;; Copy 16-byte static message "invalid envelope" from offset 64
    (i64.store (i32.add (local.get $res_ptr) (i32.const 8)) (i64.load (i32.const 64)))
    (i64.store (i32.add (local.get $res_ptr) (i32.const 16)) (i64.load (i32.const 72)))
    (i64.or
      (i64.shl (i64.extend_i32_u (local.get $res_ptr)) (i64.const 32))
      (i64.const 24)
    )
  )

  (func (export "rnx_invoke") (param $req_ptr i32) (param $req_len i32) (result i64)
    (local $end i32)
    (local $mem_bytes i32)
    (local $version i32)
    (local $kind i32)
    (local $codec i32)
    (local $flags i32)
    (local $payload_len i32)
    (local $res_ptr i32)
    (local $i i32)

    ;; Reject buffers shorter than the 8-byte header
    (if (i32.lt_u (local.get $req_len) (i32.const 8))
      (then (return (call $make_error)))
    )
    ;; Bounds check [req_ptr .. req_ptr + req_len]
    (local.set $end (i32.add (local.get $req_ptr) (local.get $req_len)))
    (local.set $mem_bytes (i32.shl (memory.size) (i32.const 16)))
    (if (i32.or (i32.lt_u (local.get $end) (local.get $req_ptr)) (i32.gt_u (local.get $end) (local.get $mem_bytes)))
      (then (return (call $make_error)))
    )

    ;; Read and validate header fields
    (local.set $version (i32.load8_u (local.get $req_ptr)))
    (local.set $kind (i32.load8_u (i32.add (local.get $req_ptr) (i32.const 1))))
    (local.set $codec (i32.load8_u (i32.add (local.get $req_ptr) (i32.const 2))))
    (local.set $flags (i32.load8_u (i32.add (local.get $req_ptr) (i32.const 3))))
    (local.set $payload_len (i32.load (i32.add (local.get $req_ptr) (i32.const 4))))

    (if (i32.ne (local.get $version) (i32.const 1))
      (then (return (call $make_error)))
    )
    (if (i32.ne (local.get $kind) (i32.const 0))
      (then (return (call $make_error)))
    )
    (if (i32.gt_u (local.get $codec) (i32.const 2))
      (then (return (call $make_error)))
    )
    (if (i32.ne (local.get $flags) (i32.const 0))
      (then (return (call $make_error)))
    )
    (if (i32.ne (local.get $payload_len) (i32.sub (local.get $req_len) (i32.const 8)))
      (then (return (call $make_error)))
    )

    ;; Allocate and write echoed Response OK envelope
    (local.set $res_ptr (call $rnx_alloc (local.get $req_len)))
    (if (i32.eqz (local.get $res_ptr))
      (then (return (i64.const 0)))
    )
    (i32.store8 (local.get $res_ptr) (i32.const 1))
    (i32.store8 (i32.add (local.get $res_ptr) (i32.const 1)) (i32.const 1))
    (i32.store8 (i32.add (local.get $res_ptr) (i32.const 2)) (local.get $codec))
    (i32.store8 (i32.add (local.get $res_ptr) (i32.const 3)) (i32.const 0))
    (i32.store (i32.add (local.get $res_ptr) (i32.const 4)) (local.get $payload_len))

    (local.set $i (i32.const 0))
    (block $done
      (loop $copy
        (br_if $done (i32.ge_u (local.get $i) (local.get $payload_len)))
        (i32.store8
          (i32.add (i32.add (local.get $res_ptr) (i32.const 8)) (local.get $i))
          (i32.load8_u (i32.add (i32.add (local.get $req_ptr) (i32.const 8)) (local.get $i)))
        )
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $copy)
      )
    )

    (i64.or
      (i64.shl (i64.extend_i32_u (local.get $res_ptr)) (i64.const 32))
      (i64.extend_i32_u (local.get $req_len))
    )
  )
)
"#;
    wat::parse_str(ECHO_WAT).expect("valid minimal_echo_wasm WAT")
}

/// Returns a deterministic ABI v1 echo `.wasm` module configured with `max_pages` (each 64 KiB).
///
/// # Panics
///
/// Panics if `max_pages == 0`, exceeds wasm32 bounds, or generated WAT fails to assemble.
#[must_use]
pub fn echo_wasm_with_max_pages(max_pages: u32) -> Vec<u8> {
    assert!((1..=65_536).contains(&max_pages), "invalid max_pages");
    let max_bytes = u64::from(max_pages) * 65_536;
    let wat = format!(
        r#"
(module
  (memory (export "memory") 1 {max_pages})
  (global $bump (mut i32) (i32.const 1024))
  (data (i32.const 64) "invalid envelope")

  (func (export "rnx_abi_version") (result i32)
    (i32.const 1)
  )

  (func $rnx_alloc (export "rnx_alloc") (param $size i32) (result i32)
    (local $ptr i32)
    (local $aligned i32)
    (local $end i32)
    (local $cur_pages i32)
    (local $mem_bytes i32)
    (local $needed_pages i32)
    (if (i32.or (i32.eqz (local.get $size)) (i32.gt_u (local.get $size) (i32.const {max_bytes})))
      (then (return (i32.const 0)))
    )
    (local.set $aligned (i32.and (i32.add (local.get $size) (i32.const 7)) (i32.const -8)))
    (local.set $ptr (global.get $bump))
    (local.set $end (i32.add (local.get $ptr) (local.get $aligned)))
    (if (i32.or (i32.lt_u (local.get $end) (local.get $ptr)) (i32.gt_u (local.get $end) (i32.const {max_bytes})))
      (then (return (i32.const 0)))
    )
    (local.set $cur_pages (memory.size))
    (local.set $mem_bytes (i32.shl (local.get $cur_pages) (i32.const 16)))
    (if (i32.gt_u (local.get $end) (local.get $mem_bytes))
      (then
        (local.set $needed_pages
          (i32.sub
            (i32.shr_u (i32.add (local.get $end) (i32.const 65535)) (i32.const 16))
            (local.get $cur_pages)
          )
        )
        (if (i32.eq (memory.grow (local.get $needed_pages)) (i32.const -1))
          (then (return (i32.const 0)))
        )
      )
    )
    (global.set $bump (local.get $end))
    (local.get $ptr)
  )

  (func (export "rnx_dealloc") (param $ptr i32) (param $size i32))

  (func $make_error (result i64)
    (local $res_ptr i32)
    (local.set $res_ptr (call $rnx_alloc (i32.const 24)))
    (if (i32.eqz (local.get $res_ptr))
      (then (return (i64.const 0)))
    )
    (i32.store8 (local.get $res_ptr) (i32.const 1))
    (i32.store8 (i32.add (local.get $res_ptr) (i32.const 1)) (i32.const 2))
    (i32.store8 (i32.add (local.get $res_ptr) (i32.const 2)) (i32.const 0))
    (i32.store8 (i32.add (local.get $res_ptr) (i32.const 3)) (i32.const 0))
    (i32.store (i32.add (local.get $res_ptr) (i32.const 4)) (i32.const 16))
    (i64.store (i32.add (local.get $res_ptr) (i32.const 8)) (i64.load (i32.const 64)))
    (i64.store (i32.add (local.get $res_ptr) (i32.const 16)) (i64.load (i32.const 72)))
    (i64.or
      (i64.shl (i64.extend_i32_u (local.get $res_ptr)) (i64.const 32))
      (i64.const 24)
    )
  )

  (func (export "rnx_invoke") (param $req_ptr i32) (param $req_len i32) (result i64)
    (local $end i32)
    (local $mem_bytes i32)
    (local $codec i32)
    (local $payload_len i32)
    (local $res_ptr i32)
    (if (i32.lt_u (local.get $req_len) (i32.const 8))
      (then (return (call $make_error)))
    )
    (local.set $end (i32.add (local.get $req_ptr) (local.get $req_len)))
    (local.set $mem_bytes (i32.shl (memory.size) (i32.const 16)))
    (if (i32.or (i32.lt_u (local.get $end) (local.get $req_ptr)) (i32.gt_u (local.get $end) (local.get $mem_bytes)))
      (then (return (call $make_error)))
    )
    (if (i32.ne (i32.load8_u (local.get $req_ptr)) (i32.const 1))
      (then (return (call $make_error)))
    )
    (if (i32.ne (i32.load8_u (i32.add (local.get $req_ptr) (i32.const 1))) (i32.const 0))
      (then (return (call $make_error)))
    )
    (local.set $codec (i32.load8_u (i32.add (local.get $req_ptr) (i32.const 2))))
    (if (i32.gt_u (local.get $codec) (i32.const 2))
      (then (return (call $make_error)))
    )
    (if (i32.ne (i32.load8_u (i32.add (local.get $req_ptr) (i32.const 3))) (i32.const 0))
      (then (return (call $make_error)))
    )
    (local.set $payload_len (i32.load (i32.add (local.get $req_ptr) (i32.const 4))))
    (if (i32.ne (local.get $payload_len) (i32.sub (local.get $req_len) (i32.const 8)))
      (then (return (call $make_error)))
    )
    (local.set $res_ptr (call $rnx_alloc (local.get $req_len)))
    (if (i32.eqz (local.get $res_ptr))
      (then (return (i64.const 0)))
    )
    (i32.store8 (local.get $res_ptr) (i32.const 1))
    (i32.store8 (i32.add (local.get $res_ptr) (i32.const 1)) (i32.const 1))
    (i32.store8 (i32.add (local.get $res_ptr) (i32.const 2)) (local.get $codec))
    (i32.store8 (i32.add (local.get $res_ptr) (i32.const 3)) (i32.const 0))
    (i32.store (i32.add (local.get $res_ptr) (i32.const 4)) (local.get $payload_len))
    (memory.copy
      (i32.add (local.get $res_ptr) (i32.const 8))
      (i32.add (local.get $req_ptr) (i32.const 8))
      (local.get $payload_len)
    )
    (i64.or
      (i64.shl (i64.extend_i32_u (local.get $res_ptr)) (i64.const 32))
      (i64.extend_i32_u (local.get $req_len))
    )
  )
)
"#
    );
    wat::parse_str(&wat).expect("valid echo_wasm_with_max_pages WAT")
}

/// Returns a deterministic ABI v1 module that increments a mutable global and a linear-memory
/// counter on every call, returning `[global_le4, memory_le4]` as a `raw` OK payload.
///
/// # Panics
///
/// Panics if the embedded WAT source fails to assemble.
#[must_use]
pub fn stateful_counter_wasm() -> Vec<u8> {
    const WAT: &str = r#"
(module
  (memory (export "memory") 1 4)
  (global $bump (mut i32) (i32.const 1024))
  (global $counter (mut i32) (i32.const 0))

  (func (export "rnx_abi_version") (result i32) (i32.const 1))

  (func $rnx_alloc (export "rnx_alloc") (param $size i32) (result i32)
    (local $ptr i32)
    (local $aligned i32)
    (if (i32.or (i32.eqz (local.get $size)) (i32.gt_u (local.get $size) (i32.const 65536)))
      (then (return (i32.const 0)))
    )
    (local.set $aligned (i32.and (i32.add (local.get $size) (i32.const 7)) (i32.const -8)))
    (local.set $ptr (global.get $bump))
    (if (i32.gt_u (i32.add (local.get $ptr) (local.get $aligned)) (i32.const 65536))
      (then (return (i32.const 0)))
    )
    (global.set $bump (i32.add (local.get $ptr) (local.get $aligned)))
    (local.get $ptr)
  )

  (func (export "rnx_dealloc") (param $ptr i32) (param $size i32))

  (func (export "rnx_invoke") (param $req_ptr i32) (param $req_len i32) (result i64)
    (local $g i32)
    (local $m i32)
    (local $res_ptr i32)
    (local.set $g (i32.add (global.get $counter) (i32.const 1)))
    (global.set $counter (local.get $g))
    (local.set $m (i32.add (i32.load (i32.const 128)) (i32.const 1)))
    (i32.store (i32.const 128) (local.get $m))
    (local.set $res_ptr (call $rnx_alloc (i32.const 16)))
    (i32.store8 (local.get $res_ptr) (i32.const 1))
    (i32.store8 (i32.add (local.get $res_ptr) (i32.const 1)) (i32.const 1))
    (i32.store8 (i32.add (local.get $res_ptr) (i32.const 2)) (i32.const 0))
    (i32.store8 (i32.add (local.get $res_ptr) (i32.const 3)) (i32.const 0))
    (i32.store (i32.add (local.get $res_ptr) (i32.const 4)) (i32.const 8))
    (i32.store (i32.add (local.get $res_ptr) (i32.const 8)) (local.get $g))
    (i32.store (i32.add (local.get $res_ptr) (i32.const 12)) (local.get $m))
    (i64.or
      (i64.shl (i64.extend_i32_u (local.get $res_ptr)) (i64.const 32))
      (i64.const 16)
    )
  )
)
"#;
    wat::parse_str(WAT).expect("valid stateful_counter_wasm WAT")
}

/// Returns a deterministic ABI v1 module whose `rnx_invoke` loops forever until stopped by fuel,
/// timeout, or abort.
///
/// # Panics
///
/// Panics if the embedded WAT source fails to assemble.
#[must_use]
pub fn infinite_loop_wasm() -> Vec<u8> {
    const WAT: &str = r#"
(module
  (memory (export "memory") 1 2)
  (func (export "rnx_abi_version") (result i32) (i32.const 1))
  (func (export "rnx_alloc") (param i32) (result i32) (i32.const 1024))
  (func (export "rnx_dealloc") (param i32 i32))
  (func (export "rnx_invoke") (param i32 i32) (result i64)
    (loop $spin
      (br $spin)
    )
    (i64.const 0)
  )
)
"#;
    wat::parse_str(WAT).expect("valid infinite_loop_wasm WAT")
}

/// Returns a deterministic ABI v1 module without a declared memory `max` whose `rnx_invoke`
/// tries to grow linear memory beyond typical host limits (`+1024` pages).
///
/// # Panics
///
/// Panics if the embedded WAT source fails to assemble.
#[must_use]
pub fn oom_memory_grow_wasm() -> Vec<u8> {
    const WAT: &str = r#"
(module
  (memory (export "memory") 1)
  (func (export "rnx_abi_version") (result i32) (i32.const 1))
  (func (export "rnx_alloc") (param i32) (result i32) (i32.const 1024))
  (func (export "rnx_dealloc") (param i32 i32))
  (func (export "rnx_invoke") (param i32 i32) (result i64)
    (drop (memory.grow (i32.const 1024)))
    (i64.const 0)
  )
)
"#;
    wat::parse_str(WAT).expect("valid oom_memory_grow_wasm WAT")
}

/// Returns a deterministic ABI v1 module that chains two `"rnx_host"` imports:
/// `kv.get` followed by `kv.transform` (feeding the first response payload into the second call).
/// If `kv.get` returns a `Response Error` envelope, it is returned immediately.
///
/// # Panics
///
/// Panics if the embedded WAT source fails to assemble.
#[must_use]
pub fn host_call_chain_wasm() -> Vec<u8> {
    const WAT: &str = r#"
(module
  (import "rnx_host" "kv.get" (func $kv_get (param i32 i32) (result i64)))
  (import "rnx_host" "kv.transform" (func $kv_transform (param i32 i32) (result i64)))
  (memory (export "memory") 1 4)
  (global $bump (mut i32) (i32.const 1024))

  (func (export "rnx_abi_version") (result i32) (i32.const 1))

  (func $rnx_alloc (export "rnx_alloc") (param $size i32) (result i32)
    (local $ptr i32)
    (local $aligned i32)
    (local $end i32)
    (local $cur_pages i32)
    (local $mem_bytes i32)
    (local $needed_pages i32)
    (if (i32.or (i32.eqz (local.get $size)) (i32.gt_u (local.get $size) (i32.const 262144)))
      (then (return (i32.const 0)))
    )
    (local.set $aligned (i32.and (i32.add (local.get $size) (i32.const 7)) (i32.const -8)))
    (local.set $ptr (global.get $bump))
    (local.set $end (i32.add (local.get $ptr) (local.get $aligned)))
    (if (i32.or (i32.lt_u (local.get $end) (local.get $ptr)) (i32.gt_u (local.get $end) (i32.const 262144)))
      (then (return (i32.const 0)))
    )
    (local.set $cur_pages (memory.size))
    (local.set $mem_bytes (i32.shl (local.get $cur_pages) (i32.const 16)))
    (if (i32.gt_u (local.get $end) (local.get $mem_bytes))
      (then
        (local.set $needed_pages
          (i32.sub
            (i32.shr_u (i32.add (local.get $end) (i32.const 65535)) (i32.const 16))
            (local.get $cur_pages)
          )
        )
        (if (i32.eq (memory.grow (local.get $needed_pages)) (i32.const -1))
          (then (return (i32.const 0)))
        )
      )
    )
    (global.set $bump (local.get $end))
    (local.get $ptr)
  )

  (func (export "rnx_dealloc") (param $ptr i32) (param $size i32))

  (func (export "rnx_invoke") (param $req_ptr i32) (param $req_len i32) (result i64)
    (local $packed i64)
    (local $p1 i32)
    (local $l1 i32)
    (local.set $packed (call $kv_get (local.get $req_ptr) (local.get $req_len)))
    (local.set $p1 (i32.wrap_i64 (i64.shr_u (local.get $packed) (i64.const 32))))
    (local.set $l1 (i32.wrap_i64 (local.get $packed)))
    (if (i32.or (i32.eqz (local.get $p1)) (i32.lt_u (local.get $l1) (i32.const 8)))
      (then (return (local.get $packed)))
    )
    ;; Propagate error responses without calling kv.transform
    (if (i32.eq (i32.load8_u (i32.add (local.get $p1) (i32.const 1))) (i32.const 2))
      (then (return (local.get $packed)))
    )
    ;; Flip kind from Response OK (1) to Request (0) for the second host call
    (i32.store8 (i32.add (local.get $p1) (i32.const 1)) (i32.const 0))
    (call $kv_transform (local.get $p1) (local.get $l1))
  )
)
"#;
    wat::parse_str(WAT).expect("valid host_call_chain_wasm WAT")
}

/// Returns a deterministic ABI v1 module that traps via `unreachable`.
///
/// # Panics
///
/// Panics if the embedded WAT source fails to assemble.
#[must_use]
pub fn trap_unreachable_wasm() -> Vec<u8> {
    const WAT: &str = r#"
(module
  (memory (export "memory") 1 2)
  (func (export "rnx_abi_version") (result i32) (i32.const 1))
  (func (export "rnx_alloc") (param i32) (result i32) (i32.const 1024))
  (func (export "rnx_dealloc") (param i32 i32))
  (func (export "rnx_invoke") (param i32 i32) (result i64)
    (unreachable)
  )
)
"#;
    wat::parse_str(WAT).expect("valid trap_unreachable_wasm WAT")
}

/// Returns a deterministic ABI v1 module returning a JSON `Response Error` envelope.
///
/// # Panics
///
/// Panics if the embedded WAT source fails to assemble.
#[must_use]
pub fn guest_error_wasm() -> Vec<u8> {
    const WAT: &str = r#"
(module
  (memory (export "memory") 1 2)
  (data (i32.const 64) "{\"code\":\"GUEST_BOOM\",\"message\":\"guest failed\"}")
  (func (export "rnx_abi_version") (result i32) (i32.const 1))
  (func (export "rnx_alloc") (param i32) (result i32) (i32.const 1024))
  (func (export "rnx_dealloc") (param i32 i32))
  (func (export "rnx_invoke") (param i32 i32) (result i64)
    ;; Header: version=1, kind=2 (Response Error), codec=2 (json), flags=0, payload_len=46
    (i32.store8 (i32.const 2048) (i32.const 1))
    (i32.store8 (i32.const 2049) (i32.const 2))
    (i32.store8 (i32.const 2050) (i32.const 2))
    (i32.store8 (i32.const 2051) (i32.const 0))
    (i32.store (i32.const 2052) (i32.const 46))
    (memory.copy (i32.const 2056) (i32.const 64) (i32.const 46))
    (i64.or (i64.shl (i64.const 2048) (i64.const 32)) (i64.const 54))
  )
)
"#;
    wat::parse_str(WAT).expect("valid guest_error_wasm WAT")
}

/// Returns a deterministic module exporting unsupported `rnx_abi_version() == 99`.
///
/// # Panics
///
/// Panics if the embedded WAT source fails to assemble.
#[must_use]
pub fn bad_abi_version_wasm() -> Vec<u8> {
    const WAT: &str = r#"
(module
  (memory (export "memory") 1 2)
  (func (export "rnx_abi_version") (result i32) (i32.const 99))
  (func (export "rnx_alloc") (param i32) (result i32) (i32.const 1024))
  (func (export "rnx_dealloc") (param i32 i32))
  (func (export "rnx_invoke") (param i32 i32) (result i64) (i64.const 0))
)
"#;
    wat::parse_str(WAT).expect("valid bad_abi_version_wasm WAT")
}
