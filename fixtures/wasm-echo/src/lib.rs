//! Minimal Rust-compilable ABI v1 WebAssembly echo fixture.
//!
//! Exports `rnx_abi_version` on all targets and the 32-bit linear-memory exports
//! (`rnx_alloc`, `rnx_dealloc`, `rnx_invoke`) on `wasm32` targets.

/// Implemented Host <-> WASM ABI version (`docs/spec/abi.md`).
pub const ABI_VERSION: u32 = 1;
/// Size in bytes of the fixed ABI v1 envelope header.
const ENVELOPE_HEADER_LEN: usize = 8;
const KIND_REQUEST: u8 = 0x00;
const KIND_RESPONSE_OK: u8 = 0x01;
const KIND_RESPONSE_ERROR: u8 = 0x02;
const CODEC_RAW: u8 = 0x00;
const CODEC_JSON: u8 = 0x02;

/// Validates an ABI v1 request envelope and echoes `(codec, payload)` as a `Response OK` envelope.
///
/// Malformed inputs produce a `Response Error` envelope with codec `raw`.
#[must_use]
pub fn process_envelope(input: &[u8]) -> Vec<u8> {
    if input.len() < ENVELOPE_HEADER_LEN {
        return error_envelope("envelope shorter than 8-byte header");
    }

    let version = input[0];
    let kind = input[1];
    let codec = input[2];
    let flags = input[3];
    let payload_len = u32::from_le_bytes([input[4], input[5], input[6], input[7]]) as usize;

    if version != u8::try_from(ABI_VERSION).unwrap_or(1) {
        return error_envelope("unsupported ABI version");
    }
    if kind != KIND_REQUEST {
        return error_envelope("expected request envelope kind");
    }
    if codec > CODEC_JSON {
        return error_envelope("unknown payload codec");
    }
    if flags != 0 {
        return error_envelope("non-zero reserved envelope flags");
    }
    if payload_len != input.len() - ENVELOPE_HEADER_LEN {
        return error_envelope("envelope payload length mismatch");
    }

    let mut response = Vec::with_capacity(input.len());
    response.push(version);
    response.push(KIND_RESPONSE_OK);
    response.push(codec);
    response.push(0);
    response.extend_from_slice(&input[4..8]);
    response.extend_from_slice(&input[ENVELOPE_HEADER_LEN..]);
    response
}

fn error_envelope(message: &str) -> Vec<u8> {
    let bytes = message.as_bytes();
    let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    let mut out = Vec::with_capacity(ENVELOPE_HEADER_LEN + bytes.len());
    out.push(1);
    out.push(KIND_RESPONSE_ERROR);
    out.push(CODEC_RAW);
    out.push(0);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(bytes);
    out
}

/// Returns the ABI version supported by this fixture (`1`).
#[unsafe(no_mangle)]
pub extern "C" fn rnx_abi_version() -> u32 {
    ABI_VERSION
}

/// Allocates `size` 8-byte-aligned bytes in wasm32 linear memory, returning `0` on failure.
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn rnx_alloc(size: u32) -> u32 {
    if size == 0 {
        return 0;
    }
    let Ok(layout) = std::alloc::Layout::from_size_align(size as usize, 8) else {
        return 0;
    };
    // SAFETY: `size > 0` and `layout` is valid with power-of-two alignment 8.
    let ptr = unsafe { std::alloc::alloc(layout) };
    if ptr.is_null() {
        return 0;
    }
    ptr as u32
}

/// Frees a buffer previously allocated by [`rnx_alloc`]. No-op when `ptr == 0` or `size == 0`.
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn rnx_dealloc(ptr: u32, size: u32) {
    if ptr == 0 || size == 0 {
        return;
    }
    let Ok(layout) = std::alloc::Layout::from_size_align(size as usize, 8) else {
        return;
    };
    // SAFETY: Caller guarantees `(ptr, size)` came from `rnx_alloc` with the same layout.
    unsafe { std::alloc::dealloc(ptr as *mut u8, layout) };
}

/// Reads a request envelope from `[req_ptr .. req_ptr + req_len]`, runs [`process_envelope`],
/// allocates a response buffer, and returns packed `(res_ptr << 32) | res_len`.
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn rnx_invoke(req_ptr: u32, req_len: u32) -> u64 {
    let input = if req_ptr == 0 || req_len == 0 {
        &[][..]
    } else {
        // SAFETY: Host guarantees `[req_ptr .. req_ptr + req_len]` is valid initialized memory.
        unsafe { std::slice::from_raw_parts(req_ptr as *const u8, req_len as usize) }
    };

    let response = process_envelope(input);
    let Ok(res_len) = u32::try_from(response.len()) else {
        return 0;
    };
    let res_ptr = rnx_alloc(res_len);
    if res_ptr == 0 {
        return 0;
    }

    // SAFETY: `rnx_alloc(res_len)` returned a valid non-overlapping buffer of `res_len` bytes.
    unsafe {
        std::ptr::copy_nonoverlapping(response.as_ptr(), res_ptr as *mut u8, response.len());
    }
    (u64::from(res_ptr) << 32) | u64::from(res_len)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(version: u8, kind: u8, codec: u8, flags: u8, payload: &[u8]) -> Vec<u8> {
        let len = u32::try_from(payload.len()).expect("payload fits in u32");
        let mut out = Vec::with_capacity(ENVELOPE_HEADER_LEN + payload.len());
        out.push(version);
        out.push(kind);
        out.push(codec);
        out.push(flags);
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn echoes_all_three_codecs_and_empty_payload() {
        for (codec, payload) in [
            (0x00, &[0u8, 1, 2, 255][..]),
            (0x01, &[0x81, 0xa1, b'a', 0x01][..]),
            (0x02, br#"{"hello":"wasm"}"#),
            (0x00, &[][..]),
        ] {
            let req = encode(1, KIND_REQUEST, codec, 0, payload);
            let res = process_envelope(&req);
            assert_eq!(res[0], 1);
            assert_eq!(res[1], KIND_RESPONSE_OK);
            assert_eq!(res[2], codec);
            assert_eq!(res[3], 0);
            assert_eq!(
                u32::from_le_bytes([res[4], res[5], res[6], res[7]]) as usize,
                payload.len()
            );
            assert_eq!(&res[8..], payload);
        }
    }

    #[test]
    fn rejects_malformed_envelopes() {
        let bad_cases = [
            vec![1, 0, 0],
            encode(2, KIND_REQUEST, 0, 0, b"hi"),
            encode(1, KIND_RESPONSE_OK, 0, 0, b"hi"),
            encode(1, KIND_REQUEST, 9, 0, b"hi"),
            encode(1, KIND_REQUEST, 0, 1, b"hi"),
        ];
        for case in bad_cases {
            let res = process_envelope(&case);
            assert_eq!(res[1], KIND_RESPONSE_ERROR);
            assert_eq!(res[2], CODEC_RAW);
        }

        let mut bad_len = encode(1, KIND_REQUEST, 0, 0, b"hi");
        bad_len[4] = 99;
        let res = process_envelope(&bad_len);
        assert_eq!(res[1], KIND_RESPONSE_ERROR);
    }

    #[test]
    fn exports_abi_version_1() {
        assert_eq!(rnx_abi_version(), 1);
    }
}
