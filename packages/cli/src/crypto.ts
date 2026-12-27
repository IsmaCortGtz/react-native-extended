import crypto from "node:crypto";

const ED25519_SPKI_PREFIX = Buffer.from("302a300506032b6570032100", "hex");

export interface Ed25519KeyFile {
  version: 1;
  algorithm: "ed25519";
  publicKey: string;
  privateKeyPkcs8: string;
  fingerprint: string;
}

export interface ManifestSignatureEnvelope {
  version: 1;
  algorithm: "ed25519";
  publicKey: string;
  signature: string;
}

/** Computes lowercase hexadecimal SHA-256 of raw bytes. */
export function sha256Hex(bytes: Uint8Array): string {
  return crypto.createHash("sha256").update(bytes).digest("hex");
}

function extractRawPublicKey(spkiDer: Buffer): Buffer {
  if (
    spkiDer.byteLength !== 44 ||
    !spkiDer.subarray(0, ED25519_SPKI_PREFIX.byteLength).equals(ED25519_SPKI_PREFIX)
  ) {
    throw new Error("Invalid Ed25519 SPKI DER public key encoding");
  }
  return spkiDer.subarray(ED25519_SPKI_PREFIX.byteLength);
}

/** Generates a new Ed25519 key pair encoded for `rnx` CLI signing and `pinned`/`tofu` configs. */
export function generateEd25519KeyFile(): Ed25519KeyFile {
  const { publicKey, privateKey } = crypto.generateKeyPairSync("ed25519");
  const spki = publicKey.export({ format: "der", type: "spki" });
  const rawPub = extractRawPublicKey(Buffer.from(spki));
  const privateKeyPkcs8 = privateKey.export({ format: "pem", type: "pkcs8" }).toString();
  return {
    version: 1,
    algorithm: "ed25519",
    publicKey: rawPub.toString("base64"),
    privateKeyPkcs8,
    fingerprint: sha256Hex(rawPub),
  };
}

/** Signs the exact raw bytes of `manifest.json` producing a schema-valid `manifest.sig` envelope. */
export function signManifestBytes(
  manifestBytes: Uint8Array,
  keyFile: Ed25519KeyFile,
): ManifestSignatureEnvelope {
  if (keyFile.version !== 1 || keyFile.algorithm !== "ed25519") {
    throw new Error("Unsupported key file format (expected version 1 ed25519)");
  }
  const privateKey = crypto.createPrivateKey({
    key: keyFile.privateKeyPkcs8,
    format: "pem",
    type: "pkcs8",
  });
  const sig = crypto.sign(null, Buffer.from(manifestBytes), privateKey);
  if (sig.byteLength !== 64) {
    throw new Error(`Unexpected Ed25519 signature length: ${sig.byteLength}`);
  }
  return {
    version: 1,
    algorithm: "ed25519",
    publicKey: keyFile.publicKey,
    signature: sig.toString("base64"),
  };
}

/** Verifies `manifest.sig` JSON bytes over the exact raw bytes of `manifest.json`. */
export function verifyManifestSignatureBytes(
  manifestBytes: Uint8Array,
  sigBytes: Uint8Array,
): { publicKey: string; fingerprint: string } {
  const parsed = JSON.parse(Buffer.from(sigBytes).toString("utf8")) as Record<string, unknown>;
  const keys = Object.keys(parsed);
  if (
    keys.length !== 4 ||
    parsed["version"] !== 1 ||
    parsed["algorithm"] !== "ed25519" ||
    typeof parsed["publicKey"] !== "string" ||
    typeof parsed["signature"] !== "string"
  ) {
    throw new Error("Invalid manifest.sig envelope format");
  }
  const pubB64 = parsed["publicKey"];
  const sigB64 = parsed["signature"];
  if (!/^[A-Za-z0-9+/]{43}=$/.test(pubB64) || !/^[A-Za-z0-9+/]{86}==$/.test(sigB64)) {
    throw new Error("Invalid base64 encoding in manifest.sig");
  }

  const rawPub = Buffer.from(pubB64, "base64");
  const rawSig = Buffer.from(sigB64, "base64");
  if (rawPub.byteLength !== 32 || rawSig.byteLength !== 64) {
    throw new Error("Decoded Ed25519 key or signature length mismatch");
  }

  const spki = Buffer.concat([ED25519_SPKI_PREFIX, rawPub]);
  const pubKeyObj = crypto.createPublicKey({ key: spki, format: "der", type: "spki" });
  const ok = crypto.verify(null, Buffer.from(manifestBytes), pubKeyObj, rawSig);
  if (!ok) {
    throw new Error("Ed25519 signature verification failed");
  }
  return {
    publicKey: pubB64,
    fingerprint: sha256Hex(rawPub),
  };
}
