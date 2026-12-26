import type { HostFunctionSpec } from "../../types.ts";
import type { ExecutionEngineMode } from "./protocol.ts";

/**
 * Minimal ambient typing for the WebAssembly JS Promise Integration (JSPI) proposal.
 */
interface WebAssemblyJspiApi {
  Suspending?: new <T extends (...args: never[]) => Promise<unknown>>(fn: T) => object;
  promising?: <T extends (...args: never[]) => unknown>(
    fn: T,
  ) => (...args: Parameters<T>) => Promise<Awaited<ReturnType<T>>>;
}

export function getJspiApi(): WebAssemblyJspiApi {
  return WebAssembly as unknown as WebAssemblyJspiApi;
}

/**
 * Detects whether the current browser/Worker environment supports native WebAssembly JSPI
 * (`WebAssembly.Suspending` and `WebAssembly.promising`).
 */
export function hasJspiSupport(): boolean {
  const api = getJspiApi();
  return typeof api.Suspending === "function" && typeof api.promising === "function";
}

/**
 * Selects the execution engine per `ADR-003`:
 * - Pure modules (zero host imports, or zero async imports) always stay on `"native"`.
 * - Modules requiring async host RPC use `"native-jspi"` when JSPI is available (and not forced
 *   into fallback mode), or transparently fall back to resumable `"wasmi-fallback"`.
 */
export function selectExecutionEngine(
  importedHostFunctions: string[],
  registryMap: Map<string, HostFunctionSpec>,
  jspiSupported: boolean,
  forceFallback: boolean,
): ExecutionEngineMode {
  const needsAsyncRpc = importedHostFunctions.some((name) => {
    const spec = registryMap.get(name);
    // Worker <-> main-thread postMessage RPC is inherently asynchronous whenever a module imports
    // any host function; pure modules always stay on native WebAssembly.
    return spec === undefined ? true : spec.isAsync || true;
  });
  if (!needsAsyncRpc) {
    return "native";
  }
  if (jspiSupported && !forceFallback) {
    return "native-jspi";
  }
  return "wasmi-fallback";
}
