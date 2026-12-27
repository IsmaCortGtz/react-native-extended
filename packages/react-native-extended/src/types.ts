/**
 * Core shared TypeScript types aligned with docs/spec/* and crates/rnx-core.
 */

export type RnxErrorCategory =
  | "zip"
  | "manifest"
  | "signature"
  | "wasm"
  | "lifecycle"
  | "repository"
  | "config";

export type RnxErrorCode =
  | "ZIP_INVALID_ARCHIVE"
  | "ZIP_ENCRYPTED_NOT_ALLOWED"
  | "ZIP_UNSUPPORTED_COMPRESSION"
  | "ZIP_SLIP_PATH_REJECTED"
  | "ZIP_SYMLINK_REJECTED"
  | "ZIP_DUPLICATE_ENTRY"
  | "ZIP_HEADER_DISCREPANCY"
  | "ZIP_ARCHIVE_SIZE_LIMIT_EXCEEDED"
  | "ZIP_ENTRY_SIZE_LIMIT_EXCEEDED"
  | "ZIP_TOTAL_SIZE_LIMIT_EXCEEDED"
  | "ZIP_ENTRY_COUNT_LIMIT_EXCEEDED"
  | "ZIP_COMPRESSION_RATIO_EXCEEDED"
  | "ZIP_PATH_LENGTH_LIMIT_EXCEEDED"
  | "ZIP_MANIFEST_SIZE_LIMIT_EXCEEDED"
  | "MANIFEST_MISSING"
  | "MANIFEST_INVALID_JSON"
  | "MANIFEST_SCHEMA_VIOLATION"
  | "MANIFEST_UNSUPPORTED_VERSION"
  | "MANIFEST_INCOMPATIBLE_LIBRARY_VERSION"
  | "MANIFEST_INCOMPATIBLE_APP_VERSION"
  | "MANIFEST_INVALID_PERMISSION"
  | "INTEGRITY_HASH_MISMATCH"
  | "INTEGRITY_MISSING_FILE"
  | "INTEGRITY_ORPHAN_FILE"
  | "SIGNATURE_MISSING"
  | "SIGNATURE_INVALID_FORMAT"
  | "SIGNATURE_INVALID"
  | "SIGNATURE_KEY_NOT_TRUSTED"
  | "SIGNATURE_KEY_MISMATCH"
  | "WASM_INVALID_MODULE"
  | "WASM_MEMORY_LIMIT_EXCEEDED"
  | "WASM_COMPILATION_FAILED"
  | "WASM_INSTANTIATION_FAILED"
  | "ABI_UNSUPPORTED_VERSION"
  | "ABI_MALFORMED_ENVELOPE"
  | "ABI_ALLOC_FAILED"
  | "ABI_PAYLOAD_TOO_LARGE"
  | "ABI_CODEC_ERROR"
  | "WASM_OUT_OF_FUEL"
  | "WASM_TIMEOUT"
  | "PERMISSION_DENIED"
  | "WASM_TRAP"
  | "WASM_GUEST_ERROR"
  | "HOST_FUNCTION_ERROR"
  | "OPERATION_ABORTED"
  | "EXTENSION_ALREADY_INSTALLED"
  | "EXTENSION_NOT_FOUND"
  | "EXTENSION_DISABLED"
  | "EXTENSION_DOWNGRADE_REJECTED"
  | "EXTENSION_PERMISSION_UPGRADE_REJECTED"
  | "FUNCTION_NOT_FOUND"
  | "ASSET_NOT_FOUND"
  | "STORAGE_IO_ERROR"
  | "STORAGE_CORRUPTED"
  | "REPO_NOT_FOUND"
  | "REPO_TEMPLATE_ERROR"
  | "REPO_NETWORK_ERROR"
  | "REPO_INVALID_INDEX"
  | "REPO_DOWNLOAD_LIMIT_EXCEEDED"
  | "REPO_PACKAGE_HASH_MISMATCH"
  | "CONFIG_INVALID"
  | "INTERNAL_ERROR";

export interface RnxErrorWire {
  code: RnxErrorCode;
  numericCode: number;
  category: RnxErrorCategory;
  message: string;
  details?: Record<string, unknown>;
}

/**
 * Typed error thrown across native and Web adapters matching `docs/spec/errors.md`.
 */
export class RnxError extends Error {
  readonly code: RnxErrorCode;
  readonly numericCode: number;
  readonly category: RnxErrorCategory;
  readonly details: Record<string, unknown>;

  constructor(wire: RnxErrorWire) {
    super(wire.message);
    this.name = "RnxError";
    this.code = wire.code;
    this.numericCode = wire.numericCode;
    this.category = wire.category;
    this.details = wire.details ?? {};
  }

  static create(
    code: RnxErrorCode,
    numericCode: number,
    category: RnxErrorCategory,
    message: string,
    details?: Record<string, unknown>,
  ): RnxError {
    return new RnxError({ code, numericCode, category, message, details });
  }

  static fromWire(wire: RnxErrorWire): RnxError {
    return new RnxError(wire);
  }

  static fromUnknown(err: unknown, fallbackMessage = "Unexpected error"): RnxError {
    if (err instanceof RnxError) {
      return err;
    }
    if (typeof err === "string") {
      try {
        const parsed = JSON.parse(err) as Partial<RnxErrorWire>;
        if (
          typeof parsed.code === "string" &&
          typeof parsed.numericCode === "number" &&
          typeof parsed.category === "string" &&
          typeof parsed.message === "string"
        ) {
          return new RnxError(parsed as RnxErrorWire);
        }
      } catch {
        // Fall through to generic INTERNAL_ERROR.
      }
      return RnxError.create("INTERNAL_ERROR", 1699, "config", err);
    }
    if (err instanceof Error) {
      return RnxError.create("INTERNAL_ERROR", 1699, "config", err.message || fallbackMessage);
    }
    return RnxError.create("INTERNAL_ERROR", 1699, "config", fallbackMessage);
  }

  toWire(): RnxErrorWire {
    const wire: RnxErrorWire = {
      code: this.code,
      numericCode: this.numericCode,
      category: this.category,
      message: this.message,
    };
    if (Object.keys(this.details).length > 0) {
      wire.details = this.details;
    }
    return wire;
  }
}

export type Codec = "raw" | "msgpack" | "json";
export type PresetName = "balanced" | "assetHeavy" | "dataIntensive" | "computeHeavy" | "strict";
export type VerifyOnLoad = "wasm-only" | "all" | "none";

export type SignaturePolicy =
  | { policy: "none" }
  | { policy: "optional" }
  | { policy: "pinned"; trustedPublicKeys: string[] }
  | { policy: "tofu"; pinnedFingerprint?: string | null };

export type SignatureVerification =
  | { status: "skipped" }
  | { status: "unverified" }
  | { status: "verified"; publicKey: string; fingerprint: string };

export interface ValidationLimits {
  maxZipSize: number;
  maxFileSize: number;
  maxTotalUncompressedSize: number;
  maxEntries: number;
  maxCompressionRatio: number;
  minBytesForRatioCheck: number;
  maxManifestSize: number;
  maxSignatureSize: number;
  maxPathLength: number;
}

export interface RuntimeLimits {
  maxMemoryPages: number;
  maxTableElements: number;
  fuelLimit: number;
  timeoutMs: number;
  maxPayloadBytes: number;
  verifyOnLoad: VerifyOnLoad;
}

export interface AssetEntry {
  path: string;
  sha256: string;
  size: number;
  mimeType?: string;
}

export interface FunctionEntry {
  name: string;
  path: string;
  sha256: string;
  size: number;
  codec?: Codec;
  inputCodec?: Codec;
  outputCodec?: Codec;
  permissions?: string[];
  usesAsyncHostCalls?: boolean;
  description?: string;
}

export interface Manifest {
  manifestVersion: number;
  id: string;
  name: string;
  version: string;
  author: string;
  requiredLibraryVersion: string;
  requiredAppVersion: string;
  description?: string;
  homepage?: string;
  repository?: string;
  license?: string;
  keywords?: string[];
  icon?: string;
  permissions: string[];
  assets: AssetEntry[];
  functions: FunctionEntry[];
  metadata?: Record<string, unknown>;
}

export interface ValidatedPackage {
  manifest: Manifest;
  signature: SignatureVerification;
  totalUncompressedBytes: number;
  processedEntries: number;
}

export interface EntryEvent {
  path: string;
  declaredSize: number;
  compressedSize: number;
  entryIndex: number;
  totalEntries: number;
}

export interface ProgressEvent {
  processedEntries: number;
  totalEntries: number;
  totalBytes: number;
  currentEntry?: string;
  currentEntryBytes: number;
}

export type WarningSeverity = "low" | "medium" | "high";

export type SuspiciousCode =
  | "HIGH_COMPRESSION_RATIO"
  | "LARGE_ARCHIVE_USAGE"
  | "UNSIGNED_PACKAGE"
  | "HIDDEN_FILE_PATH"
  | "MANY_ENTRIES";

export interface SuspiciousWarning {
  code: SuspiciousCode;
  severity: WarningSeverity;
  path?: string;
  detail: string;
}

export interface ValidationCallbacks {
  onManifest?: (manifest: Manifest, signature: SignatureVerification, abort: () => void) => void;
  onEntry?: (entry: EntryEvent, abort: () => void) => void;
  onProgress?: (progress: ProgressEvent, abort: () => void) => void;
  onSuspicious?: (warning: SuspiciousWarning, abort: () => void) => void;
}

export interface HostFunctionSpec {
  name: string;
  requiredPermission?: string;
  defaultCodec: Codec;
  isAsync: boolean;
}

export interface HostCallContext {
  readonly extensionId: string;
  readonly functionName: string;
  readonly hostFunction: string;
  readonly permission?: string;
}

export interface PermissionRequest {
  extensionId: string;
  functionName: string;
  hostFunction: string;
  permission?: string;
}

export type PermissionCheckFn = (request: PermissionRequest) => boolean | Promise<boolean>;

export interface StagedFile {
  path: string;
  bytes: Uint8Array;
}

export interface InstalledExtensionRecord {
  id: string;
  name: string;
  version: string;
  activeSlot: string;
  enabled: boolean;
  manifest: Manifest;
  signature: SignatureVerification;
  tofuFingerprint: string | null;
  installedAt: string;
  updatedAt: string;
  source?: string;
}

export interface StorageBackend {
  installOrUpgrade(
    record: Omit<InstalledExtensionRecord, "activeSlot">,
    files: StagedFile[],
  ): Promise<InstalledExtensionRecord>;
  get(id: string): Promise<InstalledExtensionRecord | null>;
  list(): Promise<InstalledExtensionRecord[]>;
  setEnabled(id: string, enabled: boolean): Promise<InstalledExtensionRecord>;
  readAssetBytes(id: string, path: string): Promise<Uint8Array>;
  readWasmBytes(id: string, path: string): Promise<Uint8Array>;
  getAssetUri(id: string, path: string): Promise<string>;
  revokeAssetUri(uri: string): void;
  revokeExtensionAssetUris(id: string): void;
  uninstall(id: string): Promise<void>;
  dispose(): void;
}

export function effectiveFunctionPermissions(manifest: Manifest, fn: FunctionEntry): string[] {
  return fn.permissions ?? manifest.permissions;
}

export function effectiveInputCodec(fn: FunctionEntry): Codec {
  return fn.inputCodec ?? fn.codec ?? "json";
}

export function effectiveOutputCodec(fn: FunctionEntry): Codec {
  return fn.outputCodec ?? fn.codec ?? "json";
}
