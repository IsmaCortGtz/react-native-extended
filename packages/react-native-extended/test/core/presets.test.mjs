import assert from "node:assert/strict";
import test from "node:test";

import { ExtensionManager } from "../../dist/esm/manager.js";
import {
  PRESET_RUNTIME_LIMITS,
  PRESET_VALIDATION_LIMITS,
  resolveRuntimeConfig,
  resolveValidationConfig,
  validateRuntimeLimits,
  validateValidationLimits,
} from "../../dist/esm/presets.js";
import { RnxError } from "../../dist/esm/types.js";

const MIB = 1024 * 1024;
const KIB = 1024;
const VALID_KEY = "A".repeat(43) + "=";

test("preset defaults match docs/spec/presets.md exactly", () => {
  assert.equal(PRESET_VALIDATION_LIMITS.balanced.maxZipSize, 50 * MIB);
  assert.equal(PRESET_VALIDATION_LIMITS.assetHeavy.maxTotalUncompressedSize, 1024 * MIB);
  assert.equal(PRESET_VALIDATION_LIMITS.dataIntensive.maxFileSize, 150 * MIB);
  assert.equal(PRESET_VALIDATION_LIMITS.computeHeavy.maxEntries, 256);
  assert.equal(PRESET_VALIDATION_LIMITS.strict.minBytesForRatioCheck, 32 * KIB);

  assert.equal(PRESET_RUNTIME_LIMITS.balanced.maxMemoryPages, 256);
  assert.equal(PRESET_RUNTIME_LIMITS.assetHeavy.timeoutMs, 2_000);
  assert.equal(PRESET_RUNTIME_LIMITS.dataIntensive.maxPayloadBytes, 128 * MIB);
  assert.equal(PRESET_RUNTIME_LIMITS.computeHeavy.fuelLimit, 200_000_000);
  assert.equal(PRESET_RUNTIME_LIMITS.strict.verifyOnLoad, "all");
});

test("resolves hierarchical precedence: preset < global < per-extension < per-call", () => {
  const globalCfg = {
    preset: "balanced",
    limits: { maxFileSize: 30 * MIB },
    runtimeLimits: { timeoutMs: 7_500, fuelLimit: 12_000_000 },
  };
  const extOverride = {
    preset: "dataIntensive",
    runtimeLimits: { timeoutMs: 25_000 },
  };
  const resolvedVal = resolveValidationConfig(globalCfg, extOverride);
  assert.equal(resolvedVal.limits.maxZipSize, 200 * MIB);
  assert.equal(resolvedVal.limits.maxFileSize, 30 * MIB);

  const resolvedRt = resolveRuntimeConfig(globalCfg, extOverride, {
    timeoutMs: 900,
    maxPayloadBytes: 64 * MIB,
  });
  assert.equal(resolvedRt.maxMemoryPages, 2048);
  assert.equal(resolvedRt.fuelLimit, 12_000_000);
  assert.equal(resolvedRt.timeoutMs, 900);
  assert.equal(resolvedRt.maxPayloadBytes, 64 * MIB);
});

test("enforces all validation invariants and strict pinned key requirements", () => {
  assert.throws(
    () => resolveValidationConfig({ preset: "strict" }),
    (err) => err instanceof RnxError && err.code === "CONFIG_INVALID",
  );
  const strictOk = resolveValidationConfig({
    preset: "strict",
    trustedPublicKeys: [VALID_KEY],
  });
  assert.equal(strictOk.signaturePolicy.policy, "pinned");

  assert.throws(
    () => resolveValidationConfig({ preset: "strict", trustedPublicKeys: ["not-a-key"] }),
    (err) => err instanceof RnxError && err.code === "CONFIG_INVALID",
  );

  const badValidationCases = [
    { ...PRESET_VALIDATION_LIMITS.balanced, maxZipSize: 10 },
    { ...PRESET_VALIDATION_LIMITS.balanced, maxFileSize: 200 * MIB },
    { ...PRESET_VALIDATION_LIMITS.balanced, maxCompressionRatio: 0.5 },
    { ...PRESET_VALIDATION_LIMITS.balanced, maxPathLength: 12 },
    { ...PRESET_VALIDATION_LIMITS.balanced, maxManifestSize: 1 },
    { ...PRESET_VALIDATION_LIMITS.balanced, maxSignatureSize: 64 },
  ];
  for (const bad of badValidationCases) {
    assert.throws(
      () => validateValidationLimits(bad),
      (err) => err instanceof RnxError && err.code === "CONFIG_INVALID",
    );
  }

  const badRuntimeCases = [
    { ...PRESET_RUNTIME_LIMITS.balanced, maxMemoryPages: 0 },
    { ...PRESET_RUNTIME_LIMITS.balanced, maxMemoryPages: 65_537 },
    { ...PRESET_RUNTIME_LIMITS.balanced, fuelLimit: 0 },
    { ...PRESET_RUNTIME_LIMITS.balanced, timeoutMs: 0 },
    { ...PRESET_RUNTIME_LIMITS.balanced, maxPayloadBytes: 0 },
  ];
  for (const bad of badRuntimeCases) {
    assert.throws(
      () => validateRuntimeLimits(bad),
      (err) => err instanceof RnxError && err.code === "CONFIG_INVALID",
    );
  }
});

test("ExtensionManager applies shorthand signaturePolicy, per-extension overrides, and per-call overrides", async () => {
  let capturedLimits = null;
  const manager = new ExtensionManager({
    appVersion: "1.0.0",
    preset: "balanced",
    signaturePolicy: "tofu",
    adapter: {
      platform: "web",
      storage: {
        get: async () => ({
          id: "com.example.heavy",
          name: "Heavy",
          version: "1.0.0",
          activeSlot: "s1",
          enabled: true,
          manifest: {
            manifestVersion: 1,
            id: "com.example.heavy",
            name: "Heavy",
            version: "1.0.0",
            author: "Tester",
            requiredLibraryVersion: ">=0.1.0",
            requiredAppVersion: ">=1.0.0",
            permissions: [],
            assets: [],
            functions: [],
          },
          signature: { status: "unverified" },
          tofuFingerprint: null,
          installedAt: "2026-12-26T00:00:00Z",
          updatedAt: "2026-12-26T00:00:00Z",
        }),
        list: async () => [],
        setEnabled: async () => {
          throw new Error("unused");
        },
        uninstall: async () => {},
        getAssetUri: async () => "",
        readAssetBytes: async () => new Uint8Array(),
        revokeAssetUri: () => {},
        revokeExtensionAssetUris: () => {},
      },
      registerHostFunction: () => {},
      setPermissionChecker: () => {},
      call: async (_id, _fn, _input, opts) => {
        capturedLimits = opts?.limits ?? null;
        return { data: "ok", codec: "raw", hostCalls: 0 };
      },
      dispose: () => {},
    },
  });

  manager.setExtensionOverride("com.example.heavy", { preset: "dataIntensive" });
  const cfg = manager.getResolvedConfig("com.example.heavy");
  assert.equal(cfg.signaturePolicy.policy, "tofu");
  assert.equal(cfg.runtimeLimits.maxPayloadBytes, 128 * MIB);

  await manager.call("com.example.heavy", "convert", new Uint8Array([1, 2]), {
    codec: "raw",
    timeoutMs: 45_000,
  });
  assert.equal(capturedLimits.maxPayloadBytes, 128 * MIB);
  assert.equal(capturedLimits.timeoutMs, 45_000);
});
