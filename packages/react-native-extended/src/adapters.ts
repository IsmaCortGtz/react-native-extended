import type { RuntimeAdapter, StageOptions, StagedInstallation } from "./manager.js";
import type { NativeExtensionRuntime } from "./native/runtime.js";
import type { ValidatedPackage } from "./types.js";
import type { WebExtensionRuntime } from "./web/runtime.js";

/** Wraps a `WebExtensionRuntime` with true two-phase OPFS/IndexedDB staging and rollback. */
export function createWebRuntimeAdapter(runtime: WebExtensionRuntime): RuntimeAdapter {
  return {
    platform: "web",
    storage: {
      get: (id) => runtime.storage.get(id),
      list: () => runtime.storage.list(),
      setEnabled: (id, enabled) => runtime.storage.setEnabled(id, enabled),
      uninstall: (id) => runtime.uninstall(id),
      getAssetUri: (id, path) => runtime.getAssetUri(id, path),
      readAssetBytes: (id, path) => runtime.readAssetBytes(id, path),
      revokeAssetUri: (uri) => runtime.revokeAssetUri(uri),
      revokeExtensionAssetUris: (id) => runtime.storage.revokeExtensionAssetUris(id),
    },
    registerHostFunction: (name, options) => runtime.registerHostFunction(name, options),
    setPermissionChecker: (checker) => runtime.setPermissionChecker(checker),
    async stageFromBytes(zipBytes: Uint8Array, options: StageOptions): Promise<StagedInstallation> {
      const { validated, files } = await runtime.validateBytes(zipBytes, options);
      let committed = false;
      return {
        manifest: validated.manifest,
        signature: validated.signature,
        async commit() {
          const existing = await runtime.storage.get(validated.manifest.id);
          const tofuFingerprint =
            validated.signature.status === "verified"
              ? validated.signature.fingerprint
              : (existing?.tofuFingerprint ?? null);
          const now = new Date().toISOString();
          const record = await runtime.storage.installOrUpgrade(
            {
              id: validated.manifest.id,
              name: validated.manifest.name,
              version: validated.manifest.version,
              enabled: existing?.enabled ?? true,
              manifest: validated.manifest,
              signature: validated.signature,
              tofuFingerprint,
              installedAt: existing?.installedAt ?? now,
              updatedAt: now,
              source: options.source,
            },
            files,
          );
          if (existing) {
            runtime.workerPool.invalidateExtension(record.id);
          }
          committed = true;
          return record;
        },
        async rollback() {
          if (!committed) {
            files.length = 0;
          }
        },
      };
    },
    async call<TInput, TOutput>(
      extensionId: string,
      functionName: string,
      input: TInput,
      options?: Parameters<RuntimeAdapter["call"]>[3],
    ) {
      const res = await runtime.call<TInput, TOutput>(extensionId, functionName, input, options);
      return {
        data: res.data,
        codec: res.codec,
        hostCalls: res.hostCalls,
        engineUsed: res.engineUsed,
      };
    },
    dispose: () => runtime.dispose(),
  };
}

let nativeStageSeq = 0;

function createNativeStagedInstallation(
  runtime: NativeExtensionRuntime,
  destDir: string,
  summary: ValidatedPackage,
  source?: string,
): StagedInstallation {
  let settled = false;
  return {
    manifest: summary.manifest,
    signature: summary.signature,
    async commit() {
      try {
        const record = await runtime.commitStaged(destDir, summary, source);
        settled = true;
        return record;
      } catch (err) {
        runtime.cleanupStaged(destDir);
        settled = true;
        throw err;
      }
    },
    async rollback() {
      if (!settled) {
        settled = true;
        runtime.cleanupStaged(destDir);
      }
    },
  };
}

/** Wraps a `NativeExtensionRuntime` with pre-flight staging validation before atomic commit. */
export function createNativeRuntimeAdapter(
  runtime: NativeExtensionRuntime,
  platform: "ios" | "android" = "android",
): RuntimeAdapter {
  return {
    platform,
    storage: {
      get: (id) => runtime.storage.get(id),
      list: () => runtime.storage.list(),
      setEnabled: (id, enabled) => runtime.storage.setEnabled(id, enabled),
      uninstall: (id) => runtime.uninstall(id),
      getAssetUri: (id, path, verifyOnLoad) => runtime.getAssetUri(id, path, verifyOnLoad),
      readAssetBytes: (id, path, verifyOnLoad) => runtime.readAssetBytes(id, path, verifyOnLoad),
      revokeAssetUri: (uri) => runtime.storage.revokeAssetUri(uri),
      revokeExtensionAssetUris: (id) => runtime.storage.revokeExtensionAssetUris(id),
    },
    registerHostFunction: (name, options) => runtime.registerHostFunction(name, options),
    setPermissionChecker: (checker) => runtime.setPermissionChecker(checker),
    downloadToTempFile: runtime.hasNativeDownloader()
      ? (url, options) => runtime.downloadToTempFile(url, options)
      : undefined,
    removeTempFile: (path) => runtime.removeTempFile(path),
    async stageFromBytes(zipBytes: Uint8Array, options: StageOptions): Promise<StagedInstallation> {
      nativeStageSeq += 1;
      const destDir = `${runtime.storage.sandboxRoot}/staging/stage-${nativeStageSeq}`;
      const summary = await runtime.validateAndExtractBytes(zipBytes, destDir, {
        preset: options.preset,
        limits: options.limits,
        signaturePolicy: options.signaturePolicy,
        source: options.source,
        callbacks: options.callbacks,
      });
      return createNativeStagedInstallation(runtime, destDir, summary, options.source);
    },
    async stageFromFile(zipPath: string, options: StageOptions): Promise<StagedInstallation> {
      nativeStageSeq += 1;
      const destDir = `${runtime.storage.sandboxRoot}/staging/stage-${nativeStageSeq}`;
      const summary = await runtime.validateAndExtractFile(zipPath, destDir, {
        preset: options.preset,
        limits: options.limits,
        signaturePolicy: options.signaturePolicy,
        source: options.source,
        callbacks: options.callbacks,
      });
      return createNativeStagedInstallation(runtime, destDir, summary, options.source);
    },
    async call(extensionId, functionName, input, options) {
      const res = await runtime.call(extensionId, functionName, input, {
        codec: options?.codec,
        limits: options?.limits,
        maxHostCalls: options?.maxHostCalls,
      });
      return {
        data: res.data as never,
        codec: res.codec,
        hostCalls: res.hostCalls,
        fuelConsumed: res.fuelConsumed,
      };
    },
    dispose: () => runtime.dispose(),
  };
}
