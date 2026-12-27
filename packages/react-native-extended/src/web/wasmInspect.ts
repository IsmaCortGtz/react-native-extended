import { RnxError } from "../types.js";

const WASM_HEADER = [0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
const VAL_I32 = 0x7f;
const VAL_I64 = 0x7e;
const HOST_MODULE_NAME = "rnx_host";

const utf8 = new TextDecoder("utf-8", { fatal: true });

interface FuncSig {
  params: number[];
  results: number[];
}

export interface WasmModuleInfo {
  memoryMinPages: number;
  memoryMaxPages: number | null;
  importedHostFunctions: string[];
  hasAbiVersionExport: boolean;
}

class BinaryReader {
  private offset = 0;
  private readonly bytes: Uint8Array;

  constructor(bytes: Uint8Array) {
    this.bytes = bytes;
  }

  get pos(): number {
    return this.offset;
  }

  get remaining(): number {
    return this.bytes.byteLength - this.offset;
  }

  setPos(pos: number): void {
    this.offset = pos;
  }

  readU8(fnName: string): number {
    const val = this.bytes[this.offset];
    if (val === undefined) {
      throw invalidModule(fnName, "unexpected end of WASM binary");
    }
    this.offset += 1;
    return val;
  }

  readU32Leb(fnName: string): number {
    let result = 0;
    let shift = 0;
    for (let i = 0; i < 5; i += 1) {
      const byte = this.readU8(fnName);
      result |= (byte & 0x7f) << shift;
      if ((byte & 0x80) === 0) {
        return result >>> 0;
      }
      shift += 7;
    }
    throw invalidModule(fnName, "LEB128 u32 overflow");
  }

  readBytes(len: number, fnName: string): Uint8Array {
    if (len > this.remaining) {
      throw invalidModule(fnName, "section extends past end of WASM binary");
    }
    const slice = this.bytes.subarray(this.offset, this.offset + len);
    this.offset += len;
    return slice;
  }

  readString(fnName: string): string {
    const len = this.readU32Leb(fnName);
    const bytes = this.readBytes(len, fnName);
    try {
      return utf8.decode(bytes);
    } catch {
      throw invalidModule(fnName, "invalid UTF-8 string in WASM section");
    }
  }

  readLimits(fnName: string): { min: number; max: number | null } {
    const flags = this.readU8(fnName);
    if ((flags & 0x04) !== 0) {
      throw invalidModule(fnName, "memory64 is not supported");
    }
    const min = this.readU32Leb(fnName);
    const hasMax = (flags & 0x01) !== 0;
    const max = hasMax ? this.readU32Leb(fnName) : null;
    return { min, max };
  }
}

function invalidModule(functionName: string, reason: string): RnxError {
  return RnxError.create(
    "WASM_INVALID_MODULE",
    1301,
    "wasm",
    `Invalid WASM module for '${functionName}': ${reason}`,
    { function: functionName, reason },
  );
}

function instantiationError(functionName: string, reason: string): RnxError {
  return RnxError.create(
    "WASM_INSTANTIATION_FAILED",
    1304,
    "wasm",
    `ABI validation failed for '${functionName}': ${reason}`,
    { function: functionName, reason },
  );
}

function sigEquals(sig: FuncSig | undefined, params: number[], results: number[]): boolean {
  if (!sig) {
    return false;
  }
  if (sig.params.length !== params.length || sig.results.length !== results.length) {
    return false;
  }
  return (
    sig.params.every((val, idx) => val === params[idx]) &&
    sig.results.every((val, idx) => val === results[idx])
  );
}

/**
 * Pure-TypeScript WebAssembly binary section inspector validating ABI v1 exports/imports and
 * extracting declared linear-memory limits before compilation (`ADR-002`, `ADR-004`).
 */
export function inspectWasmBinary(bytes: Uint8Array, functionName: string): WasmModuleInfo {
  if (bytes.byteLength < WASM_HEADER.length) {
    throw invalidModule(functionName, "module shorter than 8-byte header");
  }
  for (let i = 0; i < WASM_HEADER.length; i += 1) {
    if (bytes[i] !== WASM_HEADER[i]) {
      throw invalidModule(functionName, "invalid WebAssembly magic or version header");
    }
  }

  const reader = new BinaryReader(bytes);
  reader.setPos(8);

  const types: FuncSig[] = [];
  const importedFuncTypes: number[] = [];
  const importedHostFunctions: string[] = [];
  const seenImports = new Set<string>();
  const definedFuncTypes: number[] = [];
  const memories: Array<{ min: number; max: number | null }> = [];
  const exportsMap = new Map<string, { kind: number; index: number }>();

  while (reader.remaining > 0) {
    const sectionId = reader.readU8(functionName);
    const sectionSize = reader.readU32Leb(functionName);
    const sectionEnd = reader.pos + sectionSize;
    if (sectionEnd > bytes.byteLength) {
      throw invalidModule(functionName, "truncated WASM section");
    }

    if (sectionId === 1) {
      const count = reader.readU32Leb(functionName);
      for (let i = 0; i < count; i += 1) {
        const form = reader.readU8(functionName);
        if (form !== 0x60) {
          throw invalidModule(functionName, `unsupported type form 0x${form.toString(16)}`);
        }
        const paramCount = reader.readU32Leb(functionName);
        const params: number[] = [];
        for (let p = 0; p < paramCount; p += 1) {
          params.push(reader.readU8(functionName));
        }
        const resultCount = reader.readU32Leb(functionName);
        const results: number[] = [];
        for (let r = 0; r < resultCount; r += 1) {
          results.push(reader.readU8(functionName));
        }
        types.push({ params, results });
      }
    } else if (sectionId === 2) {
      const count = reader.readU32Leb(functionName);
      for (let i = 0; i < count; i += 1) {
        const moduleName = reader.readString(functionName);
        const fieldName = reader.readString(functionName);
        const kind = reader.readU8(functionName);
        if (moduleName !== HOST_MODULE_NAME) {
          throw instantiationError(
            functionName,
            `disallowed import module '${moduleName}' (only '${HOST_MODULE_NAME}' is permitted)`,
          );
        }
        if (kind !== 0) {
          throw instantiationError(functionName, `host import '${fieldName}' must be a function`);
        }
        const typeIdx = reader.readU32Leb(functionName);
        const sig = types[typeIdx];
        if (!sigEquals(sig, [VAL_I32, VAL_I32], [VAL_I64])) {
          throw instantiationError(
            functionName,
            `host import '${fieldName}' must have signature (i32, i32) -> i64`,
          );
        }
        importedFuncTypes.push(typeIdx);
        if (!seenImports.has(fieldName)) {
          seenImports.add(fieldName);
          importedHostFunctions.push(fieldName);
        }
      }
    } else if (sectionId === 3) {
      const count = reader.readU32Leb(functionName);
      for (let i = 0; i < count; i += 1) {
        definedFuncTypes.push(reader.readU32Leb(functionName));
      }
    } else if (sectionId === 5) {
      const count = reader.readU32Leb(functionName);
      if (count > 1) {
        throw invalidModule(functionName, "multi-memory modules are not supported");
      }
      for (let i = 0; i < count; i += 1) {
        memories.push(reader.readLimits(functionName));
      }
    } else if (sectionId === 7) {
      const count = reader.readU32Leb(functionName);
      for (let i = 0; i < count; i += 1) {
        const name = reader.readString(functionName);
        const kind = reader.readU8(functionName);
        const index = reader.readU32Leb(functionName);
        exportsMap.set(name, { kind, index });
      }
    }

    reader.setPos(sectionEnd);
  }

  const allFuncTypes = [...importedFuncTypes, ...definedFuncTypes];
  const checkFuncExport = (
    name: string,
    params: number[],
    results: number[],
    required: boolean,
  ): boolean => {
    const exp = exportsMap.get(name);
    if (!exp) {
      if (required) {
        throw instantiationError(functionName, `missing required export '${name}'`);
      }
      return false;
    }
    if (exp.kind !== 0) {
      throw instantiationError(functionName, `export '${name}' must be a function`);
    }
    const typeIdx = allFuncTypes[exp.index];
    const sig = typeIdx !== undefined ? types[typeIdx] : undefined;
    if (!sigEquals(sig, params, results)) {
      throw instantiationError(functionName, `export '${name}' has incompatible ABI v1 signature`);
    }
    return true;
  };

  const memExport = exportsMap.get("memory");
  if (!memExport || memExport.kind !== 2) {
    throw instantiationError(functionName, "missing required export 'memory'");
  }
  const memory = memories[memExport.index];
  if (!memory) {
    throw invalidModule(functionName, "exported memory index out of bounds");
  }

  checkFuncExport("rnx_alloc", [VAL_I32], [VAL_I32], true);
  checkFuncExport("rnx_dealloc", [VAL_I32, VAL_I32], [], true);
  checkFuncExport("rnx_invoke", [VAL_I32, VAL_I32], [VAL_I64], true);
  const hasAbiVersionExport = checkFuncExport("rnx_abi_version", [], [VAL_I32], false);

  return {
    memoryMinPages: memory.min,
    memoryMaxPages: memory.max,
    importedHostFunctions,
    hasAbiVersionExport,
  };
}

/**
 * Enforces the Web memory policy: every module MUST declare an explicit `max` page count that
 * does not exceed `maxMemoryPages` (`ADR-001`, `docs/spec/abi.md`).
 */
export function assertWebMemoryLimits(
  info: WasmModuleInfo,
  functionName: string,
  maxMemoryPages: number,
): void {
  if (info.memoryMinPages > maxMemoryPages) {
    throw RnxError.create(
      "WASM_MEMORY_LIMIT_EXCEEDED",
      1302,
      "wasm",
      `Function '${functionName}' initial memory (${info.memoryMinPages} pages) exceeds limit (${maxMemoryPages} pages)`,
      { function: functionName, limitPages: maxMemoryPages, actualPages: info.memoryMinPages },
    );
  }
  if (info.memoryMaxPages === null) {
    throw RnxError.create(
      "WASM_MEMORY_LIMIT_EXCEEDED",
      1302,
      "wasm",
      `Function '${functionName}' must declare a maximum linear memory size on Web`,
      { function: functionName, limitPages: maxMemoryPages },
    );
  }
  if (info.memoryMaxPages > maxMemoryPages) {
    throw RnxError.create(
      "WASM_MEMORY_LIMIT_EXCEEDED",
      1302,
      "wasm",
      `Function '${functionName}' maximum memory (${info.memoryMaxPages} pages) exceeds limit (${maxMemoryPages} pages)`,
      { function: functionName, limitPages: maxMemoryPages, actualPages: info.memoryMaxPages },
    );
  }
}
