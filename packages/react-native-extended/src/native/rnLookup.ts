import { NativeModules, TurboModuleRegistry } from "react-native";

import { type RnxNativeModuleSpec, setReactNativeModuleFallback } from "./NativeRnxExtended.js";

setReactNativeModuleFallback(() => {
  try {
    const fromRegistry = TurboModuleRegistry?.get?.("RnxExtended") as
      | RnxNativeModuleSpec
      | null
      | undefined;
    if (fromRegistry) {
      return fromRegistry;
    }
  } catch {
    // Fall through to NativeModules lookup.
  }
  try {
    const modules = NativeModules as Record<string, unknown> | undefined;
    return (modules?.["RnxExtended"] as RnxNativeModuleSpec | null | undefined) ?? null;
  } catch {
    return null;
  }
});
