import { type Codec, RnxError } from "../types.js";

export {
  codecFromNumber,
  codecToNumber,
  decodeGuestError,
  decodePayload,
  encodeErrorPayload,
  encodePayload,
} from "../codec.js";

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
