import { decode as decodeMsgpack, encode as encodeMsgpack } from "@msgpack/msgpack";

import { type Codec, RnxError } from "../types.ts";

export const ABI_VERSION = 1;
export const ENVELOPE_HEADER_LEN = 8;

export const enum EnvelopeKind {
  Request = 0x00,
  ResponseOk = 0x01,
  ResponseError = 0x02,
}

export interface DecodedEnvelope {
  kind: EnvelopeKind;
  codec: Codec;
  payload: Uint8Array;
}

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder("utf-8", { fatal: true });
const lossyDecoder = new TextDecoder("utf-8", { fatal: false });

export function packPtrLen(ptr: number, len: number): bigint {
  return (BigInt(ptr >>> 0) << 32n) | BigInt(len >>> 0);
}

export function unpackPtrLen(packed: bigint): [number, number] {
  const ptr = Number((packed >> 32n) & 0xffff_ffffn);
  const len = Number(packed & 0xffff_ffffn);
  return [ptr, len];
}

export function codecToByte(codec: Codec): number {
  switch (codec) {
    case "raw":
      return 0x00;
    case "msgpack":
      return 0x01;
    case "json":
      return 0x02;
  }
}

export function codecFromByte(byte: number): Codec {
  switch (byte) {
    case 0x00:
      return "raw";
    case 0x01:
      return "msgpack";
    case 0x02:
      return "json";
    default:
      throw RnxError.create(
        "ABI_MALFORMED_ENVELOPE",
        1306,
        "wasm",
        `Unknown envelope codec byte 0x${byte.toString(16)}`,
        { reason: `unknown codec ${byte}` },
      );
  }
}

export function checkPayloadLimit(actualBytes: number, maxPayloadBytes: number): void {
  if (actualBytes > maxPayloadBytes) {
    throw RnxError.create(
      "ABI_PAYLOAD_TOO_LARGE",
      1308,
      "wasm",
      `Payload size ${actualBytes} exceeds maxPayloadBytes (${maxPayloadBytes})`,
      { limit: maxPayloadBytes, actual: actualBytes },
    );
  }
}

export function encodeEnvelope(
  kind: EnvelopeKind,
  codec: Codec,
  payload: Uint8Array,
  maxPayloadBytes: number,
): Uint8Array {
  checkPayloadLimit(payload.byteLength, maxPayloadBytes);
  const out = new Uint8Array(ENVELOPE_HEADER_LEN + payload.byteLength);
  const view = new DataView(out.buffer);
  out[0] = ABI_VERSION;
  out[1] = kind;
  out[2] = codecToByte(codec);
  out[3] = 0x00;
  view.setUint32(4, payload.byteLength, true);
  out.set(payload, ENVELOPE_HEADER_LEN);
  return out;
}

export function parseEnvelopeHeader(
  slice: Uint8Array,
  totalLen: number,
  maxPayloadBytes: number,
): { kind: EnvelopeKind; codec: Codec; payloadLen: number } {
  if (totalLen < ENVELOPE_HEADER_LEN || slice.byteLength < ENVELOPE_HEADER_LEN) {
    throw RnxError.create(
      "ABI_MALFORMED_ENVELOPE",
      1306,
      "wasm",
      "Envelope shorter than 8-byte header",
      { reason: "truncated header" },
    );
  }
  const version = slice[0]!;
  if (version !== ABI_VERSION) {
    throw RnxError.create(
      "ABI_MALFORMED_ENVELOPE",
      1306,
      "wasm",
      `Unsupported envelope version 0x${version.toString(16)}`,
      { reason: `unsupported version ${version}` },
    );
  }
  const kindByte = slice[1]!;
  if (
    kindByte !== EnvelopeKind.Request &&
    kindByte !== EnvelopeKind.ResponseOk &&
    kindByte !== EnvelopeKind.ResponseError
  ) {
    throw RnxError.create(
      "ABI_MALFORMED_ENVELOPE",
      1306,
      "wasm",
      `Unknown envelope kind 0x${kindByte.toString(16)}`,
      { reason: `unknown kind ${kindByte}` },
    );
  }
  const codec = codecFromByte(slice[2]!);
  const flags = slice[3]!;
  if (flags !== 0x00) {
    throw RnxError.create(
      "ABI_MALFORMED_ENVELOPE",
      1306,
      "wasm",
      `Non-zero reserved envelope flags 0x${flags.toString(16)}`,
      { reason: `non-zero flags ${flags}` },
    );
  }
  const view = new DataView(slice.buffer, slice.byteOffset, ENVELOPE_HEADER_LEN);
  const payloadLen = view.getUint32(4, true);
  if (ENVELOPE_HEADER_LEN + payloadLen !== totalLen) {
    throw RnxError.create(
      "ABI_MALFORMED_ENVELOPE",
      1306,
      "wasm",
      `Envelope payload length mismatch: header=${payloadLen}, total=${totalLen}`,
      { reason: "length mismatch" },
    );
  }
  checkPayloadLimit(payloadLen, maxPayloadBytes);
  return { kind: kindByte as EnvelopeKind, codec, payloadLen };
}

export function decodeEnvelope(bytes: Uint8Array, maxPayloadBytes: number): DecodedEnvelope {
  const { kind, codec, payloadLen } = parseEnvelopeHeader(bytes, bytes.byteLength, maxPayloadBytes);
  const payload = bytes.slice(ENVELOPE_HEADER_LEN, ENVELOPE_HEADER_LEN + payloadLen);
  return { kind, codec, payload };
}

export function encodePayload(codec: Codec, value: unknown): Uint8Array {
  if (codec === "raw") {
    if (value instanceof Uint8Array) {
      return value;
    }
    if (value instanceof ArrayBuffer) {
      return new Uint8Array(value);
    }
    throw RnxError.create(
      "ABI_CODEC_ERROR",
      1309,
      "wasm",
      "raw codec requires a Uint8Array or ArrayBuffer payload",
      { codec: "raw", reason: "expected binary buffer" },
    );
  }
  if (codec === "msgpack") {
    try {
      const encoded = encodeMsgpack(value);
      return new Uint8Array(encoded.buffer, encoded.byteOffset, encoded.byteLength);
    } catch (err) {
      const reason = err instanceof Error ? err.message : String(err);
      throw RnxError.create("ABI_CODEC_ERROR", 1309, "wasm", `msgpack encode failed: ${reason}`, {
        codec: "msgpack",
        reason,
      });
    }
  }
  try {
    return textEncoder.encode(JSON.stringify(value));
  } catch (err) {
    const reason = err instanceof Error ? err.message : String(err);
    throw RnxError.create("ABI_CODEC_ERROR", 1309, "wasm", `json encode failed: ${reason}`, {
      codec: "json",
      reason,
    });
  }
}

export function decodePayload<T = unknown>(codec: Codec, bytes: Uint8Array): T {
  if (codec === "raw") {
    return bytes as T;
  }
  if (codec === "msgpack") {
    try {
      return decodeMsgpack(bytes) as T;
    } catch (err) {
      const reason = err instanceof Error ? err.message : String(err);
      throw RnxError.create("ABI_CODEC_ERROR", 1309, "wasm", `msgpack decode failed: ${reason}`, {
        codec: "msgpack",
        reason,
      });
    }
  }
  try {
    return JSON.parse(textDecoder.decode(bytes)) as T;
  } catch (err) {
    const reason = err instanceof Error ? err.message : String(err);
    throw RnxError.create("ABI_CODEC_ERROR", 1309, "wasm", `json decode failed: ${reason}`, {
      codec: "json",
      reason,
    });
  }
}

export function encodeErrorPayload(err: RnxError): Uint8Array {
  const wire: { code: string; message: string; details?: Record<string, unknown> } = {
    code: err.code,
    message: err.message,
  };
  if (Object.keys(err.details).length > 0) {
    wire.details = err.details;
  }
  return textEncoder.encode(JSON.stringify(wire));
}

export function decodeGuestError(
  codec: Codec,
  payload: Uint8Array,
  functionName: string,
): RnxError {
  if (codec === "raw") {
    const msg = lossyDecoder.decode(payload);
    return RnxError.create(
      "WASM_GUEST_ERROR",
      1314,
      "wasm",
      `Function '${functionName}' returned error: ${msg}`,
      { function: functionName },
    );
  }
  try {
    const parsed = decodePayload<{
      code?: string;
      message?: string;
      details?: Record<string, unknown>;
    }>(codec, payload);
    const details: Record<string, unknown> = { function: functionName };
    if (typeof parsed.code === "string") {
      details["guestCode"] = parsed.code;
    }
    if (parsed.details) {
      details["guestDetails"] = parsed.details;
    }
    return RnxError.create(
      "WASM_GUEST_ERROR",
      1314,
      "wasm",
      `Function '${functionName}' returned error: ${parsed.message ?? "unknown guest error"}`,
      details,
    );
  } catch {
    return RnxError.create(
      "WASM_GUEST_ERROR",
      1314,
      "wasm",
      `Function '${functionName}' returned undecodable error envelope`,
      { function: functionName },
    );
  }
}
