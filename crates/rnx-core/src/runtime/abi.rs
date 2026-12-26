//! Linear-memory ABI v1 framing, direct guest memory transfers, and `raw`/`msgpack`/`json` codecs
//! (`docs/spec/abi.md`, `ADR-004`).

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use wasmi::{Instance, Memory, Store, TypedFunc, TypedResumableCall, WasmParams, WasmResults};

use crate::error::{ErrorCode, RnxError};
use crate::manifest::Codec;
use crate::runtime::limits::{ExecutionDeadline, FuelBudget, check_payload_size};

/// Current Host <-> WASM ABI version (`docs/spec/abi.md`).
pub const ABI_VERSION: u32 = 1;
/// Fixed 8-byte little-endian envelope header length.
pub const ENVELOPE_HEADER_LEN: usize = 8;

/// Envelope message direction/outcome tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum EnvelopeKind {
    /// Request from Host -> Guest or Guest -> Host (`0x00`).
    Request = 0x00,
    /// Successful response (`0x01`).
    ResponseOk = 0x01,
    /// Error response (`0x02`).
    ResponseError = 0x02,
}

impl EnvelopeKind {
    fn from_byte(byte: u8) -> Result<Self, RnxError> {
        match byte {
            0x00 => Ok(Self::Request),
            0x01 => Ok(Self::ResponseOk),
            0x02 => Ok(Self::ResponseError),
            other => Err(malformed_envelope(format!(
                "unknown envelope kind {other:#04x}"
            ))),
        }
    }
}

/// Decoded ABI v1 envelope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Envelope {
    /// Message kind (`Request`, `ResponseOk`, or `ResponseError`).
    pub kind: EnvelopeKind,
    /// Payload encoding codec (`raw`, `msgpack`, or `json`).
    pub codec: Codec,
    /// Raw payload bytes.
    pub payload: Vec<u8>,
}

/// Packs `(ptr, len)` into the canonical ABI v1 `u64` return representation.
#[must_use]
pub const fn pack_ptr_len(ptr: u32, len: u32) -> u64 {
    ((ptr as u64) << 32) | (len as u64)
}

/// Unpacks `(ptr, len)` from the canonical ABI v1 `u64` return representation.
#[must_use]
pub const fn unpack_ptr_len(packed: u64) -> (u32, u32) {
    ((packed >> 32) as u32, (packed & 0xFFFF_FFFF) as u32)
}

/// Encodes a codec value to its ABI v1 wire byte (`0x00`, `0x01`, `0x02`).
#[must_use]
pub const fn codec_to_byte(codec: Codec) -> u8 {
    match codec {
        Codec::Raw => 0x00,
        Codec::Msgpack => 0x01,
        Codec::Json => 0x02,
    }
}

/// Decodes an ABI v1 wire codec byte into [`Codec`].
///
/// # Errors
///
/// Returns [`ErrorCode::AbiMalformedEnvelope`] for unknown codec bytes.
pub fn codec_from_byte(byte: u8) -> Result<Codec, RnxError> {
    match byte {
        0x00 => Ok(Codec::Raw),
        0x01 => Ok(Codec::Msgpack),
        0x02 => Ok(Codec::Json),
        other => Err(malformed_envelope(format!(
            "unknown envelope codec {other:#04x}"
        ))),
    }
}

/// Encodes an 8-byte little-endian ABI v1 header into `out`.
///
/// # Errors
///
/// Returns [`ErrorCode::AbiPayloadTooLarge`] if `payload_len` exceeds `u32::MAX`.
pub fn write_header(
    kind: EnvelopeKind,
    codec: Codec,
    payload_len: usize,
) -> Result<[u8; 8], RnxError> {
    let len_u32 = u32::try_from(payload_len).map_err(|_| {
        RnxError::new(
            ErrorCode::AbiPayloadTooLarge,
            format!("Payload length {payload_len} exceeds 32-bit ABI limit"),
        )
        .with_detail("limit", u32::MAX)
        .with_detail("actual", payload_len as u64)
    })?;
    let mut header = [0u8; ENVELOPE_HEADER_LEN];
    header[0] = ABI_VERSION as u8;
    header[1] = kind as u8;
    header[2] = codec_to_byte(codec);
    header[3] = 0x00;
    header[4..8].copy_from_slice(&len_u32.to_le_bytes());
    Ok(header)
}

/// Parses and validates an 8-byte ABI v1 envelope header against `total_len` and
/// `max_payload_bytes`.
///
/// # Errors
///
/// Returns [`ErrorCode::AbiMalformedEnvelope`] on header/length errors or
/// [`ErrorCode::AbiPayloadTooLarge`] when `payload_len > max_payload_bytes`.
pub fn parse_header(
    header: &[u8],
    total_len: usize,
    max_payload_bytes: u64,
) -> Result<(EnvelopeKind, Codec, usize), RnxError> {
    if total_len < ENVELOPE_HEADER_LEN || header.len() < ENVELOPE_HEADER_LEN {
        return Err(malformed_envelope("envelope shorter than 8-byte header"));
    }
    if header[0] != ABI_VERSION as u8 {
        return Err(malformed_envelope(format!(
            "unsupported envelope version {:#04x}",
            header[0]
        )));
    }
    let kind = EnvelopeKind::from_byte(header[1])?;
    let codec = codec_from_byte(header[2])?;
    if header[3] != 0x00 {
        return Err(malformed_envelope(format!(
            "non-zero reserved envelope flags {:#04x}",
            header[3]
        )));
    }
    let payload_len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if ENVELOPE_HEADER_LEN.saturating_add(payload_len) != total_len {
        return Err(malformed_envelope(format!(
            "envelope payload length mismatch: header={payload_len}, total={total_len}"
        )));
    }
    check_payload_size(payload_len, max_payload_bytes)?;
    Ok((kind, codec, payload_len))
}

/// Encodes an ABI v1 envelope into a contiguous `Vec<u8>`.
///
/// # Errors
///
/// Returns [`ErrorCode::AbiPayloadTooLarge`] if `payload` exceeds `max_payload_bytes` or `u32::MAX`.
pub fn encode_envelope(
    kind: EnvelopeKind,
    codec: Codec,
    payload: &[u8],
    max_payload_bytes: u64,
) -> Result<Vec<u8>, RnxError> {
    check_payload_size(payload.len(), max_payload_bytes)?;
    let header = write_header(kind, codec, payload.len())?;
    let mut out = Vec::with_capacity(ENVELOPE_HEADER_LEN + payload.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(payload);
    Ok(out)
}

/// Decodes and validates an ABI v1 envelope from a byte slice.
///
/// # Errors
///
/// Returns [`ErrorCode::AbiMalformedEnvelope`] or [`ErrorCode::AbiPayloadTooLarge`].
pub fn decode_envelope(bytes: &[u8], max_payload_bytes: u64) -> Result<Envelope, RnxError> {
    let (kind, codec, payload_len) = parse_header(bytes, bytes.len(), max_payload_bytes)?;
    let payload = bytes[ENVELOPE_HEADER_LEN..ENVELOPE_HEADER_LEN + payload_len].to_vec();
    Ok(Envelope {
        kind,
        codec,
        payload,
    })
}

/// Serializes `value` as UTF-8 JSON bytes for the `json` codec.
///
/// # Errors
///
/// Returns [`ErrorCode::AbiCodecError`] if serialization fails.
pub fn encode_json<T: Serialize>(value: &T) -> Result<Vec<u8>, RnxError> {
    serde_json::to_vec(value).map_err(|err| codec_error("json", &err.to_string()))
}

/// Deserializes UTF-8 JSON bytes for the `json` codec.
///
/// # Errors
///
/// Returns [`ErrorCode::AbiCodecError`] if deserialization fails.
pub fn decode_json<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, RnxError> {
    serde_json::from_slice(bytes).map_err(|err| codec_error("json", &err.to_string()))
}

/// Serializes `value` as binary MessagePack bytes for the `msgpack` codec.
///
/// # Errors
///
/// Returns [`ErrorCode::AbiCodecError`] if serialization fails.
pub fn encode_msgpack<T: Serialize>(value: &T) -> Result<Vec<u8>, RnxError> {
    rmp_serde::to_vec_named(value).map_err(|err| codec_error("msgpack", &err.to_string()))
}

/// Deserializes binary MessagePack bytes for the `msgpack` codec.
///
/// # Errors
///
/// Returns [`ErrorCode::AbiCodecError`] if deserialization fails.
pub fn decode_msgpack<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, RnxError> {
    rmp_serde::from_slice(bytes).map_err(|err| codec_error("msgpack", &err.to_string()))
}

#[derive(Debug, Serialize, Deserialize)]
struct ErrorPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    code: Option<String>,
    message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    details: Option<BTreeMap<String, Value>>,
}

/// Encodes an [`RnxError`] as a JSON `ResponseError` envelope payload (without header).
#[must_use]
pub fn encode_error_payload(err: &RnxError) -> Vec<u8> {
    let details = if err.details().is_empty() {
        None
    } else {
        Some(err.details().clone())
    };
    let payload = ErrorPayload {
        code: Some(err.code().as_str().to_owned()),
        message: err.message().to_owned(),
        details,
    };
    serde_json::to_vec(&payload).unwrap_or_else(|_| {
        br#"{"code":"INTERNAL_ERROR","message":"failed to encode error payload"}"#.to_vec()
    })
}

/// Encodes an [`RnxError`] as a complete `ResponseError` ABI v1 envelope with codec `json`.
#[must_use]
pub fn encode_error_envelope(err: &RnxError) -> Vec<u8> {
    let payload = encode_error_payload(err);
    let len = u32::try_from(payload.len()).unwrap_or(0);
    let mut out = Vec::with_capacity(ENVELOPE_HEADER_LEN + payload.len());
    out.push(ABI_VERSION as u8);
    out.push(EnvelopeKind::ResponseError as u8);
    out.push(codec_to_byte(Codec::Json));
    out.push(0x00);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&payload);
    out
}

/// Converts a guest `ResponseError` envelope into [`ErrorCode::WasmGuestError`].
#[must_use]
pub fn decode_guest_error(envelope: &Envelope, function_name: &str) -> RnxError {
    match envelope.codec {
        Codec::Raw => {
            let message = String::from_utf8_lossy(&envelope.payload).into_owned();
            RnxError::new(
                ErrorCode::WasmGuestError,
                format!("Function '{function_name}' returned error: {message}"),
            )
            .with_detail("function", function_name)
        }
        Codec::Json => match decode_json::<ErrorPayload>(&envelope.payload) {
            Ok(parsed) => guest_error_from_payload(function_name, parsed),
            Err(_) => {
                let fallback = String::from_utf8_lossy(&envelope.payload).into_owned();
                RnxError::new(
                    ErrorCode::WasmGuestError,
                    format!("Function '{function_name}' returned error: {fallback}"),
                )
                .with_detail("function", function_name)
            }
        },
        Codec::Msgpack => match decode_msgpack::<ErrorPayload>(&envelope.payload) {
            Ok(parsed) => guest_error_from_payload(function_name, parsed),
            Err(_) => RnxError::new(
                ErrorCode::WasmGuestError,
                format!("Function '{function_name}' returned undecodable msgpack error"),
            )
            .with_detail("function", function_name),
        },
    }
}

fn guest_error_from_payload(function_name: &str, parsed: ErrorPayload) -> RnxError {
    let mut err = RnxError::new(
        ErrorCode::WasmGuestError,
        format!(
            "Function '{function_name}' returned error: {}",
            parsed.message
        ),
    )
    .with_detail("function", function_name);
    if let Some(code) = parsed.code {
        err = err.with_detail("guestCode", code);
    }
    if let Some(details) = parsed.details {
        err = err.with_detail("guestDetails", Value::Object(details.into_iter().collect()));
    }
    err
}

/// Context bundled for direct guest linear-memory envelope writes.
pub struct GuestWriteContext<'a> {
    /// Name of the invoked function for error diagnostics.
    pub function_name: &'a str,
    /// Maximum allowed payload byte count.
    pub max_payload_bytes: u64,
    /// Shared fuel budget.
    pub fuel_budget: &'a mut FuelBudget,
    /// Cross-platform timeout and abort checker.
    pub deadline: &'a ExecutionDeadline,
}

/// Allocates space via guest `rnx_alloc` and writes an ABI v1 envelope header and payload
/// directly into linear memory (zero intermediate envelope copy for large `raw` buffers).
///
/// # Errors
///
/// Returns [`ErrorCode::AbiPayloadTooLarge`], [`ErrorCode::WasmMemoryLimitExceeded`],
/// [`ErrorCode::AbiAllocFailed`], or runtime trap/fuel/timeout errors.
#[allow(clippy::too_many_arguments)]
pub fn write_envelope_to_guest<T, F>(
    store: &mut Store<T>,
    memory: &Memory,
    alloc_fn: &TypedFunc<i32, i32>,
    ctx: GuestWriteContext<'_>,
    kind: EnvelopeKind,
    codec: Codec,
    payload: &[u8],
    is_memory_limit_exceeded: F,
) -> Result<(u32, u32), RnxError>
where
    F: FnOnce(&T) -> bool,
{
    check_payload_size(payload.len(), ctx.max_payload_bytes)?;
    let total_len_usize = ENVELOPE_HEADER_LEN
        .checked_add(payload.len())
        .ok_or_else(|| {
            RnxError::new(
                ErrorCode::AbiPayloadTooLarge,
                "Envelope byte length overflowed usize",
            )
        })?;
    let total_len = u32::try_from(total_len_usize).map_err(|_| {
        RnxError::new(
            ErrorCode::AbiPayloadTooLarge,
            format!("Envelope length {total_len_usize} exceeds 32-bit ABI limit"),
        )
        .with_detail("limit", u32::MAX)
        .with_detail("actual", total_len_usize as u64)
    })?;
    let header = write_header(kind, codec, payload.len())?;

    let ptr_i32 = call_typed_with_fuel(
        store,
        alloc_fn,
        total_len.cast_signed(),
        ctx.fuel_budget,
        ctx.deadline,
        ctx.function_name,
    )?;
    let ptr = ptr_i32.cast_unsigned();
    if ptr == 0 {
        if is_memory_limit_exceeded(store.data()) {
            return Err(RnxError::new(
                ErrorCode::WasmMemoryLimitExceeded,
                format!(
                    "Function '{}' exceeded memory limit allocating {total_len} bytes",
                    ctx.function_name
                ),
            )
            .with_detail("function", ctx.function_name));
        }
        return Err(RnxError::new(
            ErrorCode::AbiAllocFailed,
            format!(
                "Guest rnx_alloc returned null for {total_len} bytes in '{}'",
                ctx.function_name
            ),
        )
        .with_detail("function", ctx.function_name)
        .with_detail("requestedBytes", total_len));
    }

    let end = ptr.checked_add(total_len).ok_or_else(|| {
        RnxError::new(
            ErrorCode::AbiAllocFailed,
            format!(
                "Guest rnx_alloc returned overflowing range ({ptr} + {total_len}) in '{}'",
                ctx.function_name
            ),
        )
        .with_detail("function", ctx.function_name)
        .with_detail("requestedBytes", total_len)
    })?;
    let mem_len = memory.data_size(&*store);
    if (end as usize) > mem_len {
        return Err(RnxError::new(
            ErrorCode::AbiAllocFailed,
            format!(
                "Guest rnx_alloc returned out-of-bounds range [{ptr}..{end}] (memory={mem_len}) in '{}'",
                ctx.function_name
            ),
        )
        .with_detail("function", ctx.function_name)
        .with_detail("requestedBytes", total_len));
    }

    let start = ptr as usize;
    let data = memory.data_mut(store);
    data[start..start + ENVELOPE_HEADER_LEN].copy_from_slice(&header);
    data[start + ENVELOPE_HEADER_LEN..start + total_len_usize].copy_from_slice(payload);
    Ok((ptr, total_len))
}

/// Validates guest bounds and header in place before copying payload bytes out of linear memory.
///
/// # Errors
///
/// Returns [`ErrorCode::AbiMalformedEnvelope`] on invalid bounds/header or
/// [`ErrorCode::AbiPayloadTooLarge`] before allocating payload storage.
pub fn read_envelope_from_guest<T>(
    store: &Store<T>,
    memory: &Memory,
    ptr: u32,
    len: u32,
    max_payload_bytes: u64,
) -> Result<Envelope, RnxError> {
    let end = ptr
        .checked_add(len)
        .ok_or_else(|| malformed_envelope("guest pointer + length overflowed u32"))?;
    let data = memory.data(store);
    if (end as usize) > data.len() {
        return Err(malformed_envelope(format!(
            "guest envelope range [{ptr}..{end}] exceeds linear memory ({})",
            data.len()
        )));
    }
    let slice = &data[ptr as usize..end as usize];
    let (kind, codec, payload_len) = parse_header(slice, slice.len(), max_payload_bytes)?;
    let payload = slice[ENVELOPE_HEADER_LEN..ENVELOPE_HEADER_LEN + payload_len].to_vec();
    Ok(Envelope {
        kind,
        codec,
        payload,
    })
}

/// Invokes optional `rnx_abi_version() -> i32` when exported and rejects any version other than `1`.
///
/// # Errors
///
/// Returns [`ErrorCode::AbiUnsupportedVersion`] when the exported version differs from `1`.
pub fn verify_abi_version<T>(
    store: &mut Store<T>,
    instance: &Instance,
    fuel_budget: &mut FuelBudget,
    deadline: &ExecutionDeadline,
    function_name: &str,
) -> Result<(), RnxError> {
    let Ok(version_fn) = instance.get_typed_func::<(), i32>(&*store, "rnx_abi_version") else {
        return Ok(());
    };
    let version =
        call_typed_with_fuel(store, &version_fn, (), fuel_budget, deadline, function_name)?
            .cast_unsigned();
    if version != ABI_VERSION {
        return Err(RnxError::new(
            ErrorCode::AbiUnsupportedVersion,
            format!("Function '{function_name}' declares unsupported ABI version {version}"),
        )
        .with_detail("function", function_name)
        .with_detail("version", version));
    }
    Ok(())
}

/// Executes a typed `wasmi` function using fuel slicing and deadline/abort checks.
pub(crate) fn call_typed_with_fuel<T, P, R>(
    store: &mut Store<T>,
    func: &TypedFunc<P, R>,
    params: P,
    fuel_budget: &mut FuelBudget,
    deadline: &ExecutionDeadline,
    function_name: &str,
) -> Result<R, RnxError>
where
    P: WasmParams,
    R: WasmResults,
{
    deadline.check(function_name)?;
    let mut call = func.call_resumable(&mut *store, params).map_err(|err| {
        RnxError::new(
            ErrorCode::WasmTrap,
            format!("Function '{function_name}' trapped: {err}"),
        )
        .with_detail("function", function_name)
        .with_detail("reason", err.to_string())
    })?;
    loop {
        match call {
            TypedResumableCall::Finished(result) => return Ok(result),
            TypedResumableCall::OutOfFuel(paused) => {
                deadline.check(function_name)?;
                fuel_budget.grant_slice(store, paused.required_fuel(), function_name)?;
                call = paused.resume(&mut *store).map_err(|err| {
                    RnxError::new(
                        ErrorCode::WasmTrap,
                        format!("Function '{function_name}' trapped: {err}"),
                    )
                    .with_detail("function", function_name)
                    .with_detail("reason", err.to_string())
                })?;
            }
            TypedResumableCall::HostTrap(paused) => {
                return Err(RnxError::new(
                    ErrorCode::WasmTrap,
                    format!(
                        "Unexpected host trap while calling helper in '{function_name}': {}",
                        paused.host_error()
                    ),
                )
                .with_detail("function", function_name));
            }
        }
    }
}

fn malformed_envelope(reason: impl Into<String>) -> RnxError {
    let reason = reason.into();
    RnxError::new(
        ErrorCode::AbiMalformedEnvelope,
        format!("Malformed ABI envelope: {reason}"),
    )
    .with_detail("reason", reason)
}

fn codec_error(codec: &str, reason: &str) -> RnxError {
    RnxError::new(
        ErrorCode::AbiCodecError,
        format!("Failed to process '{codec}' payload: {reason}"),
    )
    .with_detail("codec", codec)
    .with_detail("reason", reason)
}

#[cfg(test)]
mod tests {
    use rnx_test_utils::wasm::{echo_wasm_with_max_pages, minimal_echo_wasm};
    use wasmi::Linker;

    use crate::callbacks::AbortHandle;
    use crate::runtime::cache::{CompiledModule, instantiate_isolated};
    use crate::runtime::create_engine;
    use crate::runtime::limits::DEFAULT_FUEL_SLICE;

    use super::*;

    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct BinaryDoc {
        label: String,
        #[serde(with = "byte_vec")]
        bytes: Vec<u8>,
    }

    mod byte_vec {
        use serde::{Deserialize, Deserializer, Serializer};

        pub fn serialize<S: Serializer>(bytes: &[u8], ser: S) -> Result<S::Ok, S::Error> {
            ser.serialize_bytes(bytes)
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(de: D) -> Result<Vec<u8>, D::Error> {
            Vec::<u8>::deserialize(de)
        }
    }

    fn echo_round_trip(wasm: &[u8], codec: Codec, payload: &[u8], max_payload: u64) -> Envelope {
        let engine = create_engine();
        let compiled = CompiledModule::compile(&engine, "echo", wasm).expect("compile");
        let linker = Linker::<()>::new(&engine);
        let mut budget = FuelBudget::new(50_000_000, DEFAULT_FUEL_SLICE);
        let deadline = ExecutionDeadline::new(5_000, AbortHandle::new());

        let (mut store, instance) =
            instantiate_isolated(&engine, &compiled, &linker, (), 50_000).expect("instantiate");
        budget.grant_slice(&mut store, 1, "echo").unwrap();
        verify_abi_version(&mut store, &instance, &mut budget, &deadline, "echo").unwrap();

        let memory = instance.get_memory(&store, "memory").unwrap();
        let alloc_fn = instance
            .get_typed_func::<i32, i32>(&store, "rnx_alloc")
            .unwrap();
        let dealloc_fn = instance
            .get_typed_func::<(i32, i32), ()>(&store, "rnx_dealloc")
            .unwrap();
        let invoke_fn = instance
            .get_typed_func::<(i32, i32), i64>(&store, "rnx_invoke")
            .unwrap();

        let (req_ptr, req_len) = write_envelope_to_guest(
            &mut store,
            &memory,
            &alloc_fn,
            GuestWriteContext {
                function_name: "echo",
                max_payload_bytes: max_payload,
                fuel_budget: &mut budget,
                deadline: &deadline,
            },
            EnvelopeKind::Request,
            codec,
            payload,
            |_| false,
        )
        .expect("write request");

        let packed = call_typed_with_fuel(
            &mut store,
            &invoke_fn,
            (req_ptr.cast_signed(), req_len.cast_signed()),
            &mut budget,
            &deadline,
            "echo",
        )
        .expect("invoke")
        .cast_unsigned();
        let (res_ptr, res_len) = unpack_ptr_len(packed);
        let env = read_envelope_from_guest(&store, &memory, res_ptr, res_len, max_payload)
            .expect("read response");
        let _ = call_typed_with_fuel(
            &mut store,
            &dealloc_fn,
            (req_ptr.cast_signed(), req_len.cast_signed()),
            &mut budget,
            &deadline,
            "echo",
        );
        let _ = call_typed_with_fuel(
            &mut store,
            &dealloc_fn,
            (res_ptr.cast_signed(), res_len.cast_signed()),
            &mut budget,
            &deadline,
            "echo",
        );
        env
    }

    #[test]
    fn round_trips_json_msgpack_and_large_raw_payloads() {
        let echo_wasm = minimal_echo_wasm();
        let json_bytes = encode_json(&serde_json::json!({ "ok": true, "n": 42 })).unwrap();
        let json_env = echo_round_trip(&echo_wasm, Codec::Json, &json_bytes, 1024 * 1024);
        assert_eq!(json_env.kind, EnvelopeKind::ResponseOk);
        assert_eq!(json_env.codec, Codec::Json);
        assert_eq!(
            decode_json::<Value>(&json_env.payload).unwrap()["n"],
            serde_json::json!(42)
        );

        let doc = BinaryDoc {
            label: "audio".to_owned(),
            bytes: vec![0, 1, 2, 255, 128],
        };
        let mp_bytes = encode_msgpack(&doc).unwrap();
        let mp_env = echo_round_trip(&echo_wasm, Codec::Msgpack, &mp_bytes, 1024 * 1024);
        assert_eq!(mp_env.codec, Codec::Msgpack);
        assert_eq!(decode_msgpack::<BinaryDoc>(&mp_env.payload).unwrap(), doc);

        let large_echo = echo_wasm_with_max_pages(64);
        let raw_payload: Vec<u8> = (0..(512 * 1024)).map(|i| (i % 251) as u8).collect();
        let raw_env = echo_round_trip(&large_echo, Codec::Raw, &raw_payload, 1024 * 1024);
        assert_eq!(raw_env.codec, Codec::Raw);
        assert_eq!(raw_env.payload, raw_payload);
    }

    #[test]
    fn rejects_malformed_headers_and_decodes_guest_errors_across_codecs() {
        assert_eq!(
            decode_envelope(&[1, 0, 0], 1024).unwrap_err().code(),
            ErrorCode::AbiMalformedEnvelope
        );
        assert_eq!(
            decode_envelope(&[2, 0, 0, 0, 0, 0, 0, 0], 1024)
                .unwrap_err()
                .code(),
            ErrorCode::AbiMalformedEnvelope
        );
        assert_eq!(
            decode_envelope(&[1, 9, 0, 0, 0, 0, 0, 0], 1024)
                .unwrap_err()
                .code(),
            ErrorCode::AbiMalformedEnvelope
        );
        assert_eq!(
            decode_envelope(&[1, 0, 9, 0, 0, 0, 0, 0], 1024)
                .unwrap_err()
                .code(),
            ErrorCode::AbiMalformedEnvelope
        );
        assert_eq!(
            decode_envelope(&[1, 0, 0, 1, 0, 0, 0, 0], 1024)
                .unwrap_err()
                .code(),
            ErrorCode::AbiMalformedEnvelope
        );
        assert_eq!(
            decode_envelope(&[1, 0, 0, 0, 5, 0, 0, 0], 1024)
                .unwrap_err()
                .code(),
            ErrorCode::AbiMalformedEnvelope
        );
        assert_eq!(
            encode_envelope(EnvelopeKind::Request, Codec::Raw, &[0u8; 10], 4)
                .unwrap_err()
                .code(),
            ErrorCode::AbiPayloadTooLarge
        );

        let err_json = encode_error_envelope(&RnxError::new(
            ErrorCode::PermissionDenied,
            "blocked by policy",
        ));
        let decoded = decode_guest_error(&decode_envelope(&err_json, 4096).unwrap(), "fn_a");
        assert_eq!(decoded.code(), ErrorCode::WasmGuestError);
        assert_eq!(decoded.details()["guestCode"], "PERMISSION_DENIED");

        let mp_err = Envelope {
            kind: EnvelopeKind::ResponseError,
            codec: Codec::Msgpack,
            payload: encode_msgpack(&ErrorPayload {
                code: Some("CUSTOM".to_owned()),
                message: "boom".to_owned(),
                details: None,
            })
            .unwrap(),
        };
        assert_eq!(
            decode_guest_error(&mp_err, "fn_b").details()["guestCode"],
            "CUSTOM"
        );

        let raw_err = Envelope {
            kind: EnvelopeKind::ResponseError,
            codec: Codec::Raw,
            payload: b"raw failure".to_vec(),
        };
        assert!(
            decode_guest_error(&raw_err, "fn_c")
                .message()
                .contains("raw failure")
        );
    }
}
