import {
  type Codec,
  type PresetName,
  RnxError,
  type RuntimeLimits,
  type SignaturePolicy,
  type ValidationLimits,
  type VerifyOnLoad,
} from "./types.js";

const KIB = 1024;
const MIB = 1024 * 1024;
const ED25519_PUB_KEY_RE = /^[A-Za-z0-9+/]{43}=$/;
const SHA256_HEX_RE = /^[0-9a-f]{64}$/;

/** Exact default `ValidationLimits` matrix defined in `docs/spec/presets.md`. */
export const PRESET_VALIDATION_LIMITS: Record<PresetName, ValidationLimits> = {
  balanced: {
    maxZipSize: 50 * MIB,
    maxFileSize: 20 * MIB,
    maxTotalUncompressedSize: 100 * MIB,
    maxEntries: 512,
    maxCompressionRatio: 25.0,
    minBytesForRatioCheck: 64 * KIB,
    maxManifestSize: 256 * KIB,
    maxSignatureSize: 4 * KIB,
    maxPathLength: 256,
  },
  assetHeavy: {
    maxZipSize: 500 * MIB,
    maxFileSize: 250 * MIB,
    maxTotalUncompressedSize: 1024 * MIB,
    maxEntries: 2048,
    maxCompressionRatio: 20.0,
    minBytesForRatioCheck: 64 * KIB,
    maxManifestSize: 512 * KIB,
    maxSignatureSize: 4 * KIB,
    maxPathLength: 256,
  },
  dataIntensive: {
    maxZipSize: 200 * MIB,
    maxFileSize: 150 * MIB,
    maxTotalUncompressedSize: 500 * MIB,
    maxEntries: 512,
    maxCompressionRatio: 25.0,
    minBytesForRatioCheck: 64 * KIB,
    maxManifestSize: 256 * KIB,
    maxSignatureSize: 4 * KIB,
    maxPathLength: 256,
  },
  computeHeavy: {
    maxZipSize: 50 * MIB,
    maxFileSize: 16 * MIB,
    maxTotalUncompressedSize: 100 * MIB,
    maxEntries: 256,
    maxCompressionRatio: 25.0,
    minBytesForRatioCheck: 64 * KIB,
    maxManifestSize: 256 * KIB,
    maxSignatureSize: 4 * KIB,
    maxPathLength: 256,
  },
  strict: {
    maxZipSize: 10 * MIB,
    maxFileSize: 2 * MIB,
    maxTotalUncompressedSize: 20 * MIB,
    maxEntries: 64,
    maxCompressionRatio: 10.0,
    minBytesForRatioCheck: 32 * KIB,
    maxManifestSize: 64 * KIB,
    maxSignatureSize: 4 * KIB,
    maxPathLength: 128,
  },
};

/** Exact default `RuntimeLimits` matrix defined in `docs/spec/presets.md`. */
export const PRESET_RUNTIME_LIMITS: Record<PresetName, RuntimeLimits> = {
  balanced: {
    maxMemoryPages: 256,
    maxTableElements: 1024,
    fuelLimit: 10_000_000,
    timeoutMs: 5_000,
    maxPayloadBytes: 16 * MIB,
    verifyOnLoad: "wasm-only",
  },
  assetHeavy: {
    maxMemoryPages: 128,
    maxTableElements: 512,
    fuelLimit: 2_000_000,
    timeoutMs: 2_000,
    maxPayloadBytes: 8 * MIB,
    verifyOnLoad: "wasm-only",
  },
  dataIntensive: {
    maxMemoryPages: 2048,
    maxTableElements: 1024,
    fuelLimit: 50_000_000,
    timeoutMs: 30_000,
    maxPayloadBytes: 128 * MIB,
    verifyOnLoad: "wasm-only",
  },
  computeHeavy: {
    maxMemoryPages: 1024,
    maxTableElements: 4096,
    fuelLimit: 200_000_000,
    timeoutMs: 60_000,
    maxPayloadBytes: 16 * MIB,
    verifyOnLoad: "wasm-only",
  },
  strict: {
    maxMemoryPages: 64,
    maxTableElements: 256,
    fuelLimit: 1_000_000,
    timeoutMs: 1_000,
    maxPayloadBytes: 1 * MIB,
    verifyOnLoad: "all",
  },
};

/** Default signature policy kind per preset (`strict` requires `pinned`). */
export const PRESET_SIGNATURE_POLICIES: Record<PresetName, "none" | "pinned"> = {
  balanced: "none",
  assetHeavy: "none",
  dataIntensive: "none",
  computeHeavy: "none",
  strict: "pinned",
};

/** Ergonomic signature policy input accepting shorthand strings or structured objects. */
export type SignaturePolicyInput = SignaturePolicy | "none" | "optional" | "tofu" | "pinned";

export interface GlobalConfigInput {
  preset?: PresetName;
  limits?: Partial<ValidationLimits>;
  runtimeLimits?: Partial<RuntimeLimits>;
  signaturePolicy?: SignaturePolicyInput;
  trustedPublicKeys?: string[];
}

export interface ExtensionConfigOverride {
  preset?: PresetName;
  limits?: Partial<ValidationLimits>;
  runtimeLimits?: Partial<RuntimeLimits>;
  signaturePolicy?: SignaturePolicyInput;
  trustedPublicKeys?: string[];
}

export interface CallOverrides {
  codec?: Codec;
  maxPayloadBytes?: number;
  fuelLimit?: number;
  timeoutMs?: number;
  verifyOnLoad?: VerifyOnLoad;
}

export interface ResolvedValidationConfig {
  limits: ValidationLimits;
  signaturePolicy: SignaturePolicy;
}

function configError(field: string, reason: string): RnxError {
  return RnxError.create(
    "CONFIG_INVALID",
    1601,
    "config",
    `Invalid configuration for '${field}': ${reason}`,
    { field, reason },
  );
}

function assertValidPreset(preset: PresetName): void {
  if (!(preset in PRESET_VALIDATION_LIMITS)) {
    throw configError("preset", `unknown preset '${String(preset)}'`);
  }
}

/** Normalizes shorthand signature policy strings into structured `SignaturePolicy` objects. */
export function normalizeSignaturePolicy(
  input: SignaturePolicyInput | undefined,
  fallbackPreset: PresetName = "balanced",
  trustedPublicKeys?: string[],
): SignaturePolicy {
  const effective = input ?? PRESET_SIGNATURE_POLICIES[fallbackPreset];
  if (typeof effective === "string") {
    if (effective === "none") {
      return { policy: "none" };
    }
    if (effective === "optional") {
      return { policy: "optional" };
    }
    if (effective === "tofu") {
      return { policy: "tofu" };
    }
    if (effective === "pinned") {
      return { policy: "pinned", trustedPublicKeys: trustedPublicKeys ?? [] };
    }
    throw configError("signaturePolicy", `unknown policy '${String(effective)}'`);
  }
  return effective;
}

/** Enforces every `ValidationLimits` invariant defined in `docs/spec/presets.md`. */
export function validateValidationLimits(limits: ValidationLimits): void {
  if (!Number.isFinite(limits.maxZipSize) || limits.maxZipSize < 22) {
    throw configError("maxZipSize", "must be at least 22 bytes");
  }
  if (!Number.isFinite(limits.maxFileSize) || limits.maxFileSize <= 0) {
    throw configError("maxFileSize", "must be greater than 0");
  }
  if (!Number.isFinite(limits.maxTotalUncompressedSize) || limits.maxTotalUncompressedSize <= 0) {
    throw configError("maxTotalUncompressedSize", "must be greater than 0");
  }
  if (limits.maxFileSize > limits.maxTotalUncompressedSize) {
    throw configError("maxFileSize", "must not exceed maxTotalUncompressedSize");
  }
  if (!Number.isInteger(limits.maxEntries) || limits.maxEntries < 1) {
    throw configError("maxEntries", "must be an integer >= 1");
  }
  if (!Number.isFinite(limits.maxCompressionRatio) || limits.maxCompressionRatio < 1.0) {
    throw configError("maxCompressionRatio", "must be finite and >= 1.0");
  }
  if (!Number.isFinite(limits.minBytesForRatioCheck) || limits.minBytesForRatioCheck < 1) {
    throw configError("minBytesForRatioCheck", "must be >= 1");
  }
  if (limits.maxManifestSize < 2 || limits.maxManifestSize > limits.maxFileSize) {
    throw configError("maxManifestSize", "must be between 2 and maxFileSize");
  }
  if (limits.maxSignatureSize < 128 || limits.maxSignatureSize > limits.maxFileSize) {
    throw configError("maxSignatureSize", "must be between 128 and maxFileSize");
  }
  if (!Number.isInteger(limits.maxPathLength) || limits.maxPathLength < 13) {
    throw configError("maxPathLength", "must be an integer >= 13");
  }
}

/** Enforces every `RuntimeLimits` invariant defined in `docs/spec/presets.md`. */
export function validateRuntimeLimits(limits: RuntimeLimits): void {
  if (
    !Number.isInteger(limits.maxMemoryPages) ||
    limits.maxMemoryPages < 1 ||
    limits.maxMemoryPages > 65_536
  ) {
    throw configError("maxMemoryPages", "must be an integer between 1 and 65536");
  }
  if (!Number.isInteger(limits.maxTableElements) || limits.maxTableElements < 0) {
    throw configError("maxTableElements", "must be an integer >= 0");
  }
  if (!Number.isFinite(limits.fuelLimit) || limits.fuelLimit < 1) {
    throw configError("fuelLimit", "must be >= 1");
  }
  if (!Number.isFinite(limits.timeoutMs) || limits.timeoutMs < 1) {
    throw configError("timeoutMs", "must be >= 1");
  }
  if (!Number.isFinite(limits.maxPayloadBytes) || limits.maxPayloadBytes < 1) {
    throw configError("maxPayloadBytes", "must be >= 1");
  }
  if (
    limits.verifyOnLoad !== "wasm-only" &&
    limits.verifyOnLoad !== "all" &&
    limits.verifyOnLoad !== "none"
  ) {
    throw configError("verifyOnLoad", "must be 'wasm-only', 'all', or 'none'");
  }
}

/** Validates a normalized `SignaturePolicy`. */
export function validateSignaturePolicy(policy: SignaturePolicy): void {
  if (policy.policy === "none" || policy.policy === "optional") {
    return;
  }
  if (policy.policy === "pinned") {
    if (!Array.isArray(policy.trustedPublicKeys) || policy.trustedPublicKeys.length === 0) {
      throw configError(
        "signaturePolicy.trustedPublicKeys",
        "pinned policy requires at least one trusted Ed25519 public key",
      );
    }
    for (const key of policy.trustedPublicKeys) {
      if (typeof key !== "string" || !ED25519_PUB_KEY_RE.test(key)) {
        throw configError(
          "signaturePolicy.trustedPublicKeys",
          "public key must be a 44-character standard base64 32-byte Ed25519 key",
        );
      }
    }
    return;
  }
  if (policy.policy === "tofu") {
    if (
      policy.pinnedFingerprint !== undefined &&
      policy.pinnedFingerprint !== null &&
      !SHA256_HEX_RE.test(policy.pinnedFingerprint)
    ) {
      throw configError(
        "signaturePolicy.pinnedFingerprint",
        "pinnedFingerprint must be a 64-character lowercase hex SHA-256 digest",
      );
    }
  }
}

/**
 * Resolves and validates `ValidationLimits` and `SignaturePolicy` with precedence:
 * `preset defaults < global config < per-extension override`.
 */
export function resolveValidationConfig(
  globalCfg: GlobalConfigInput = {},
  extensionOverride?: ExtensionConfigOverride,
): ResolvedValidationConfig {
  const globalPreset = globalCfg.preset ?? "balanced";
  assertValidPreset(globalPreset);
  const effectivePreset = extensionOverride?.preset ?? globalPreset;
  assertValidPreset(effectivePreset);

  const limits: ValidationLimits = {
    ...PRESET_VALIDATION_LIMITS[effectivePreset],
    ...globalCfg.limits,
    ...extensionOverride?.limits,
  };
  validateValidationLimits(limits);

  const trustedKeys = extensionOverride?.trustedPublicKeys ?? globalCfg.trustedPublicKeys;
  const policyInput = extensionOverride?.signaturePolicy ?? globalCfg.signaturePolicy;
  const signaturePolicy = normalizeSignaturePolicy(policyInput, effectivePreset, trustedKeys);
  validateSignaturePolicy(signaturePolicy);

  return { limits, signaturePolicy };
}

/**
 * Resolves and validates `RuntimeLimits` with precedence:
 * `preset defaults < global config < per-extension override < per-invocation override`.
 */
export function resolveRuntimeConfig(
  globalCfg: GlobalConfigInput = {},
  extensionOverride?: ExtensionConfigOverride,
  callOverrides?: CallOverrides,
): RuntimeLimits {
  const globalPreset = globalCfg.preset ?? "balanced";
  assertValidPreset(globalPreset);
  const effectivePreset = extensionOverride?.preset ?? globalPreset;
  assertValidPreset(effectivePreset);

  const merged: RuntimeLimits = {
    ...PRESET_RUNTIME_LIMITS[effectivePreset],
    ...globalCfg.runtimeLimits,
    ...extensionOverride?.runtimeLimits,
  };
  if (callOverrides?.maxPayloadBytes !== undefined) {
    merged.maxPayloadBytes = callOverrides.maxPayloadBytes;
  }
  if (callOverrides?.fuelLimit !== undefined) {
    merged.fuelLimit = callOverrides.fuelLimit;
  }
  if (callOverrides?.timeoutMs !== undefined) {
    merged.timeoutMs = callOverrides.timeoutMs;
  }
  if (callOverrides?.verifyOnLoad !== undefined) {
    merged.verifyOnLoad = callOverrides.verifyOnLoad;
  }
  validateRuntimeLimits(merged);
  return merged;
}
