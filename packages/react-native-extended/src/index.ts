/**
 * Public entry point for react-native-extended.
 */
export const LIBRARY_VERSION = "0.2.0";

export * from "./types.js";
export * from "./codec.js";
export * from "./semver.js";
export * from "./presets.js";
export * from "./registry.js";
export * from "./repository.js";
export * from "./manager.js";
export * from "./adapters.js";
import * as native from "./native/index.js";
import * as web from "./web/index.js";
export { native, web };
