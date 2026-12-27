export type ExtensionTemplate = "rust" | "assemblyscript";

export interface TemplateOptions {
  id: string;
  name: string;
  version: string;
  author: string;
}

/** Exact ABI v1 echo `.wasm` binary matching `rnx-test-utils::wasm::minimal_echo_wasm()`. */
const ECHO_WASM_BASE64 =
  "AGFzbQEAAAABGQVgAAF/YAF/AX9gAn9/AGAAAX5gAn9/AX4DBgUAAQIDBAUEAQEBEAYHAX8BQYAICwdDBQZtZW1vcnkCAA9ybnhfYWJpX3ZlcnNpb24AAAlybnhfYWxsb2MAAQtybnhfZGVhbGxvYwACCnJueF9pbnZva2UABAr3AwUEAEEBC3QBBn8gAEUgAEGAgMAAS3IEQEEADwsgAEEHakF4cSECIwAhASABIAJqIQMgAyABSSADQYCAwABLcgRAQQAPCz8AIQQgBEEQdCEFIAMgBUsEQCADQf//A2pBEHYgBGshBiAGQABBf0YEQEEADwsLIAMkACABCwIAC2cBAX9BGBABIQAgAEUEQEIADwsgAEEBOgAAIABBAWpBAjoAACAAQQJqQQA6AAAgAEEDakEAOgAAIABBBGpBEDYCACAAQQhqQcAAKQMANwMAIABBEGpByAApAwA3AwAgAK1CIIZCGIQLjwIBCX8gAUEISQRAEAMPCyAAIAFqIQI/AEEQdCEDIAIgAEkgAiADS3IEQBADDwsgAC0AACEEIABBAWotAAAhBSAAQQJqLQAAIQYgAEEDai0AACEHIABBBGooAgAhCCAEQQFHBEAQAw8LIAVBAEcEQBADDwsgBkECSwRAEAMPCyAHQQBHBEAQAw8LIAggAUEIa0cEQBADDwsgARABIQkgCUUEQEIADwsgCUEBOgAAIAlBAWpBAToAACAJQQJqIAY6AAAgCUEDakEAOgAAIAlBBGogCDYCAEEAIQoCQANAIAogCE8NASAJQQhqIApqIABBCGogCmotAAA6AAAgCkEBaiEKDAALCyAJrUIghiABrYQLCxcBAEHAAAsQaW52YWxpZCBlbnZlbG9wZQDuAQRuYW1lARgCAQlybnhfYWxsb2MDCm1ha2VfZXJyb3ICsgEEAQcABHNpemUBA3B0cgIHYWxpZ25lZAMDZW5kBAljdXJfcGFnZXMFCW1lbV9ieXRlcwYMbmVlZGVkX3BhZ2VzAgIAA3B0cgEEc2l6ZQMBAAdyZXNfcHRyBAsAB3JlcV9wdHIBB3JlcV9sZW4CA2VuZAMJbWVtX2J5dGVzBAd2ZXJzaW9uBQRraW5kBgVjb2RlYwcFZmxhZ3MIC3BheWxvYWRfbGVuCQdyZXNfcHRyCgFpAw8BBAIIBGRvbmUJBGNvcHkHBwEABGJ1bXA=";

export function defaultEchoWasmBytes(): Uint8Array {
  return new Uint8Array(Buffer.from(ECHO_WASM_BASE64, "base64"));
}

function renderRnxConfig(opts: TemplateOptions): string {
  return JSON.stringify(
    {
      manifestVersion: 1,
      id: opts.id,
      name: opts.name,
      version: opts.version,
      author: opts.author,
      requiredLibraryVersion: ">=0.1.0",
      requiredAppVersion: ">=1.0.0",
      permissions: [],
      assets: [{ path: "assets/hello.txt", mimeType: "text/plain" }],
      functions: [
        {
          name: "echo",
          path: "wasm/echo.wasm",
          source: "dist/echo.wasm",
          codec: "json",
          description: "Echoes ABI v1 envelopes across json, msgpack, and raw codecs.",
        },
      ],
    },
    null,
    2,
  );
}

/** Generates starter files for a Rust-based ABI v1 extension. */
export function renderRustTemplate(opts: TemplateOptions): Map<string, string | Uint8Array> {
  const files = new Map<string, string | Uint8Array>();
  files.set("rnx.config.json", `${renderRnxConfig(opts)}\n`);
  files.set(
    "Cargo.toml",
    `[package]
name = "${opts.id.replaceAll(/[^a-z0-9_]/g, "_")}"
version = "${opts.version}"
edition = "2024"

[lib]
crate-type = ["cdylib"]
`,
  );
  files.set(
    "src/lib.rs",
    `const ABI_VERSION: u32 = 1;
const HEADER_LEN: usize = 8;
const KIND_REQUEST: u8 = 0x00;
const KIND_RESPONSE_OK: u8 = 0x01;
const KIND_RESPONSE_ERROR: u8 = 0x02;
const CODEC_RAW: u8 = 0x00;

#[unsafe(no_mangle)]
pub extern "C" fn rnx_abi_version() -> u32 {
    ABI_VERSION
}

#[unsafe(no_mangle)]
pub extern "C" fn rnx_alloc(size: u32) -> u32 {
    if size == 0 {
        return 0;
    }
    let Ok(layout) = std::alloc::Layout::from_size_align(size as usize, 8) else {
        return 0;
    };
    let ptr = unsafe { std::alloc::alloc(layout) };
    if ptr.is_null() { 0 } else { ptr as u32 }
}

#[unsafe(no_mangle)]
pub extern "C" fn rnx_dealloc(ptr: u32, size: u32) {
    if ptr == 0 || size == 0 {
        return;
    }
    if let Ok(layout) = std::alloc::Layout::from_size_align(size as usize, 8) {
        unsafe { std::alloc::dealloc(ptr as *mut u8, layout) };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rnx_invoke(req_ptr: u32, req_len: u32) -> u64 {
    let input = unsafe { std::slice::from_raw_parts(req_ptr as *const u8, req_len as usize) };
    let response = if input.len() >= HEADER_LEN && input[0] == 1 && input[1] == KIND_REQUEST {
        let mut out = input.to_vec();
        out[1] = KIND_RESPONSE_OK;
        out
    } else {
        let msg = b"invalid envelope";
        let mut out = Vec::with_capacity(HEADER_LEN + msg.len());
        out.extend_from_slice(&[1, KIND_RESPONSE_ERROR, CODEC_RAW, 0]);
        out.extend_from_slice(&(msg.len() as u32).to_le_bytes());
        out.extend_from_slice(msg);
        out
    };
    let ptr = rnx_alloc(response.len() as u32);
    if ptr == 0 {
        return 0;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(response.as_ptr(), ptr as *mut u8, response.len());
    }
    (u64::from(ptr) << 32) | u64::from(response.len() as u32)
}
`,
  );
  files.set("assets/hello.txt", `Hello from ${opts.name}!\n`);
  files.set("dist/echo.wasm", defaultEchoWasmBytes());
  files.set(
    "README.md",
    `# ${opts.name}

Rust extension scaffolded by \`rnx init --template rust\`.

## Build & Pack

\`\`\`bash
cargo build --target wasm32-unknown-unknown --release
# Copy your compiled .wasm to dist/echo.wasm, then:
rnx pack --dir . --out dist/extension.zip
rnx verify --zip dist/extension.zip --app-version 1.0.0
\`\`\`
`,
  );
  return files;
}

/** Generates starter files for an AssemblyScript-based ABI v1 extension. */
export function renderAssemblyScriptTemplate(
  opts: TemplateOptions,
): Map<string, string | Uint8Array> {
  const files = new Map<string, string | Uint8Array>();
  files.set("rnx.config.json", `${renderRnxConfig(opts)}\n`);
  files.set(
    "package.json",
    `${JSON.stringify(
      {
        name: opts.id,
        version: opts.version,
        private: true,
        scripts: {
          build: "asc assembly/index.ts -o dist/echo.wasm --optimize --exportRuntime",
        },
        devDependencies: {
          assemblyscript: "^0.27.31",
        },
      },
      null,
      2,
    )}\n`,
  );
  files.set(
    "asconfig.json",
    `${JSON.stringify(
      {
        targets: {
          release: {
            outFile: "dist/echo.wasm",
            optimizeLevel: 3,
            shrinkLevel: 1,
          },
        },
      },
      null,
      2,
    )}\n`,
  );
  files.set(
    "assembly/index.ts",
    `const ABI_VERSION: u32 = 1;
const HEADER_LEN: u32 = 8;
const KIND_REQUEST: u8 = 0x00;
const KIND_RESPONSE_OK: u8 = 0x01;
const KIND_RESPONSE_ERROR: u8 = 0x02;
const CODEC_RAW: u8 = 0x00;

export function rnx_abi_version(): u32 {
  return ABI_VERSION;
}

export function rnx_alloc(size: u32): usize {
  return heap.alloc(size);
}

export function rnx_dealloc(ptr: usize, _size: u32): void {
  heap.free(ptr);
}

export function rnx_invoke(reqPtr: usize, reqLen: u32): u64 {
  if (reqLen >= HEADER_LEN && load<u8>(reqPtr) == 1 && load<u8>(reqPtr + 1) == KIND_REQUEST) {
    const outPtr = rnx_alloc(reqLen);
    memory.copy(outPtr, reqPtr, reqLen);
    store<u8>(outPtr + 1, KIND_RESPONSE_OK);
    return ((outPtr as u64) << 32) | (reqLen as u64);
  }
  const msg = String.UTF8.encode("invalid envelope");
  const totalLen = HEADER_LEN + (msg.byteLength as u32);
  const outPtr = rnx_alloc(totalLen);
  store<u8>(outPtr, 1);
  store<u8>(outPtr + 1, KIND_RESPONSE_ERROR);
  store<u8>(outPtr + 2, CODEC_RAW);
  store<u8>(outPtr + 3, 0);
  store<u32>(outPtr + 4, msg.byteLength as u32);
  memory.copy(outPtr + HEADER_LEN, changetype<usize>(msg), msg.byteLength);
  return ((outPtr as u64) << 32) | (totalLen as u64);
}
`,
  );
  files.set("assets/hello.txt", `Hello from ${opts.name}!\n`);
  files.set("dist/echo.wasm", defaultEchoWasmBytes());
  files.set(
    "README.md",
    `# ${opts.name}

AssemblyScript extension scaffolded by \`rnx init --template assemblyscript\`.

## Build & Pack

\`\`\`bash
pnpm build
rnx pack --dir . --out dist/extension.zip
rnx verify --zip dist/extension.zip --app-version 1.0.0
\`\`\`
`,
  );
  return files;
}
