import { decode as decodeMsgpack, encode as encodeMsgpack } from "@msgpack/msgpack";

import { type Codec, RnxError } from "./types.js";

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder("utf-8", { fatal: true });
const lossyDecoder = new TextDecoder("utf-8", { fatal: false });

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

export function codecToNumber(codec: Codec): number {
  switch (codec) {
    case "raw":
      return 0;
    case "msgpack":
      return 1;
    case "json":
      return 2;
  }
}

export function codecFromNumber(value: number): Codec {
  switch (value) {
    case 0:
      return "raw";
    case 1:
      return "msgpack";
    case 2:
      return "json";
    default:
      throw RnxError.create(
        "ABI_CODEC_ERROR",
        1309,
        "wasm",
        `Unknown native codec identifier ${value}`,
        { codec: value },
      );
  }
}
