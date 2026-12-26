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
  invokeBytes(
    operationId: string,
    keyJson: string,
    wasmBytes: ArrayBuffer,
    requestJson: string,
    payload: ArrayBuffer,
  ): Promise<InvokeResultWire>;
}

export default TurboModuleRegistry.getEnforcing<Spec>("RnxExtended");
