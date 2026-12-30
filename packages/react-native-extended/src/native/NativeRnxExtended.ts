import { RnxError } from "../types.js";

export interface NativeInvokeResultWire {
  codec: number;
  payload: ArrayBuffer;
  metaJson: string;
}

/**
 * Runtime contract implemented by the CxxTurboModule (`codegen/NativeRnxExtended.ts`) on
 * iOS/Android New Architecture (>= 0.76).
 */
export interface RnxNativeModuleSpec {
  getCoreVersion(): string;
  getDefaultSandboxRoot(): string;
  hasNativeDownloader?(): boolean;
  downloadToFile?(
    operationId: string,
    url: string,
    destPath: string,
    optionsJson: string,
  ): Promise<string>;
  removeTempFile?(path: string): boolean;
  setHostCallDispatcher(
    dispatcher: ((callId: number, metaJson: string, payload: ArrayBuffer) => void) | null,
  ): void;
  setValidationEventDispatcher(
    dispatcher: ((operationId: string, eventJson: string) => void) | null,
  ): void;
  registerHostFunction(specJson: string): void;
  invalidateExtension(extensionId: string): void;
  abortOperation(operationId: string): boolean;
  resolveHostCall(callId: number, codec: number, payload: ArrayBuffer): boolean;
  rejectHostCall(callId: number, errorJson: string): boolean;
  validateAndExtractFile(
    operationId: string,
    zipPath: string,
    stagingRoot: string,
    destDir: string,
    optionsJson: string,
  ): Promise<string>;
  validateAndExtractBytes(
    operationId: string,
    zipBytes: ArrayBuffer,
    stagingRoot: string,
    destDir: string,
    optionsJson: string,
  ): Promise<string>;
  storageCommitStaged(
    sandboxRoot: string,
    stagedDir: string,
    summaryJson: string,
    source: string,
  ): string;
  storageCleanupStaged(sandboxRoot: string, stagedDir: string): void;
  invokeBytes(
    operationId: string,
    keyJson: string,
    wasmBytes: ArrayBuffer,
    requestJson: string,
    payload: ArrayBuffer,
  ): Promise<NativeInvokeResultWire>;
  storageInstallFromFile(
    operationId: string,
    sandboxRoot: string,
    zipPath: string,
    optionsJson: string,
    source: string,
  ): Promise<string>;
  storageList(sandboxRoot: string): string;
  storageGet(sandboxRoot: string, extensionId: string): string;
  storageSetEnabled(sandboxRoot: string, extensionId: string, enabled: boolean): string;
  storageVerifyExtension(sandboxRoot: string, extensionId: string, verifyOnLoad: string): void;
  storageGetAssetUri(
    sandboxRoot: string,
    extensionId: string,
    relPath: string,
    verifyOnLoad: string,
  ): string;
  storageReadFile(
    sandboxRoot: string,
    extensionId: string,
    relPath: string,
    kind: string,
    verifyOnLoad: string,
  ): ArrayBuffer;
  storageUninstall(sandboxRoot: string, extensionId: string): void;
  invokeInstalled(
    operationId: string,
    sandboxRoot: string,
    extensionId: string,
    functionName: string,
    requestJson: string,
    payload: ArrayBuffer,
  ): Promise<NativeInvokeResultWire>;
}

interface TurboModuleGlobal {
  __turboModuleProxy?: (name: string) => unknown;
  TurboModuleRegistry?: {
    get?: (name: string) => unknown;
  };
  nativeModuleProxy?: {
    RnxExtended?: unknown;
  };
}

type ReactNativeModuleFallback = () => RnxNativeModuleSpec | null | undefined;

let registeredNativeModule: RnxNativeModuleSpec | null = null;
let reactNativeModuleFallback: ReactNativeModuleFallback | null = null;

/** Explicitly binds a native module implementation (used by tests or custom hosts). */
export function setNativeRnxModule(mod: RnxNativeModuleSpec | null): void {
  registeredNativeModule = mod;
}

/**
 * Registers a platform-specific fallback resolver (wired automatically by React Native
 * entrypoints so non-RN Web/Node bundlers never traverse `react-native`).
 */
export function setReactNativeModuleFallback(fn: ReactNativeModuleFallback | null): void {
  reactNativeModuleFallback = fn;
}

/**
 * Resolves the React Native New Architecture `RnxExtended` CxxTurboModule.
 * Throws a structured `CONFIG_INVALID` error if the native module is unavailable.
 */
export function getNativeRnxModule(): RnxNativeModuleSpec {
  if (registeredNativeModule) {
    return registeredNativeModule;
  }
  const g = globalThis as TurboModuleGlobal;
  try {
    const proxyCandidate = g.__turboModuleProxy?.("RnxExtended") as
      | RnxNativeModuleSpec
      | null
      | undefined;
    if (proxyCandidate) {
      return proxyCandidate;
    }
  } catch {
    // Fall through to subsequent Bridgeless / React Native lookups.
  }
  try {
    const candidate = g.TurboModuleRegistry?.get?.("RnxExtended") as
      | RnxNativeModuleSpec
      | null
      | undefined;
    if (candidate) {
      return candidate;
    }
  } catch {
    // Fall through to subsequent Bridgeless / React Native lookups.
  }
  try {
    const nativeProxyCandidate = g.nativeModuleProxy?.RnxExtended as
      | RnxNativeModuleSpec
      | null
      | undefined;
    if (nativeProxyCandidate) {
      return nativeProxyCandidate;
    }
  } catch {
    // Fall through to registered React Native module fallback.
  }
  try {
    const rnCandidate = reactNativeModuleFallback?.();
    if (rnCandidate) {
      return rnCandidate;
    }
  } catch {
    // Ignore errors from fallback resolver and report CONFIG_INVALID below.
  }
  throw RnxError.create(
    "CONFIG_INVALID",
    1601,
    "config",
    "Native CxxTurboModule 'RnxExtended' is not available. Ensure React Native New Architecture (>= 0.76) is enabled and the package is linked.",
    { field: "nativeModule", reason: "RnxExtended TurboModule not found" },
  );
}
