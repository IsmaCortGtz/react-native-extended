import { spawnSync } from "node:child_process";
import { createServer } from "node:http";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { build } from "esbuild";
import { chromium } from "playwright-core";

const testDir = dirname(fileURLToPath(import.meta.url));
const pkgRoot = resolve(testDir, "../..");
const repoRoot = resolve(pkgRoot, "../..");
const rnxWasmPkgDir = resolve(repoRoot, "crates/rnx-wasm/pkg");
const workDir = mkdtempSync(join(tmpdir(), "rnx-web-tests-"));
const corpusDir = join(workDir, "corpus");
const distDir = join(workDir, "dist");

const MIME_TYPES = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".wasm": "application/wasm",
  ".json": "application/json; charset=utf-8",
  ".zip": "application/zip",
};

function ensureWasmPkg() {
  if (!existsSync(join(rnxWasmPkgDir, "rnx_wasm.js"))) {
    const res = spawnSync("node", ["scripts/build-wasm.mjs"], {
      cwd: repoRoot,
      stdio: "inherit",
    });
    if (res.status !== 0) {
      throw new Error("Failed building rnx-wasm package");
    }
  }
}

function findChromeExecutable() {
  for (const candidate of [
    "/usr/bin/google-chrome",
    "/usr/bin/google-chrome-stable",
    "/usr/bin/chromium",
  ]) {
    if (existsSync(candidate)) {
      return candidate;
    }
  }
  throw new Error("No local Chrome/Chromium executable found");
}

function startStaticServer() {
  // Intentionally omit COOP/COEP headers to prove zero SharedArrayBuffer dependency.
  const server = createServer((req, res) => {
    const urlPath = (req.url ?? "/").split("?")[0];
    if (urlPath === "/" || urlPath === "/index.html") {
      res.writeHead(200, { "Content-Type": MIME_TYPES[".html"] });
      res.end(
        '<!doctype html><html><head><meta charset="utf-8"></head><body><script type="module" src="/suite.js"></script></body></html>',
      );
      return;
    }

    let filePath = null;
    if (urlPath.startsWith("/corpus/")) {
      filePath = join(corpusDir, urlPath.slice("/corpus/".length));
    } else if (urlPath.startsWith("/pkg/")) {
      filePath = join(rnxWasmPkgDir, urlPath.slice("/pkg/".length));
    } else {
      filePath = join(distDir, urlPath.slice(1));
    }

    if (!existsSync(filePath)) {
      res.writeHead(404);
      res.end("Not found");
      return;
    }
    const mime = MIME_TYPES[extname(filePath)] ?? "application/octet-stream";
    res.writeHead(200, { "Content-Type": mime });
    res.end(readFileSync(filePath));
  });

  return new Promise((resolvePromise) => {
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address();
      resolvePromise({ server, url: `http://127.0.0.1:${addr.port}` });
    });
  });
}

let server;
let browser;

try {
  ensureWasmPkg();

  const exp = spawnSync(
    "cargo",
    ["run", "-p", "rnx-test-utils", "--example", "export_corpus", "--", corpusDir],
    { cwd: repoRoot, stdio: "inherit" },
  );
  if (exp.status !== 0) {
    throw new Error("Failed exporting corpus");
  }

  await build({
    entryPoints: [join(testDir, "browser-suite.ts")],
    outfile: join(distDir, "suite.js"),
    bundle: true,
    format: "esm",
    platform: "browser",
    target: "es2022",
  });
  await build({
    entryPoints: [join(pkgRoot, "src/web/worker/entry.ts")],
    outfile: join(distDir, "worker.js"),
    bundle: true,
    format: "esm",
    platform: "browser",
    target: "es2022",
  });

  const started = await startStaticServer();
  server = started.server;

  browser = await chromium.launch({
    executablePath: findChromeExecutable(),
    headless: true,
    args: ["--no-sandbox", "--disable-dev-shm-usage"],
  });

  const page = await browser.newPage();
  page.on("pageerror", (err) => console.error("[pageerror]", err));
  await page.goto(started.url, { waitUntil: "networkidle" });
  await page.waitForFunction(() => typeof globalThis.runRnxWebTests === "function");

  const results = await page.evaluate(() => globalThis.runRnxWebTests());
  let failures = 0;
  for (const result of results) {
    if (result.ok) {
      console.log(`PASS ${result.name}`);
    } else {
      failures += 1;
      console.error(`FAIL ${result.name}: ${result.detail}`);
    }
  }
  if (failures > 0) {
    process.exitCode = 1;
  } else {
    console.log(`All ${results.length} real-browser Web tests passed without COOP/COEP`);
  }
} finally {
  if (browser) {
    await browser.close();
  }
  if (server) {
    server.close();
  }
  rmSync(workDir, { recursive: true, force: true });
}
