import type { TurboModule } from "react-native";
import { TurboModuleRegistry } from "react-native";

export interface InvokeResultWire {
  codec: number;
  payload: ArrayBuffer;
  metaJson: string;
}

export interface Spec extends TurboModule {
  getCoreVersion(): string;
  getDefaultSandboxRoot(): string;
  setHostCallDispatcher(
    dispatcher: (callId: number, metaJson: string, payload: ArrayBuffer) => void,
  ): void;
  setValidationEventDispatcher(dispatcher: (operationId: string, eventJson: string) => void): void;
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
  ): Promise<InvokeResultWire>;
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
  ): Promise<InvokeResultWire>;
}

export default TurboModuleRegistry.getEnforcing<Spec>("RnxExtended");
