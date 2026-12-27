import fs from "node:fs";
import path from "node:path";

import { satisfiesSemverRange, parseSemver } from "../../react-native-extended/src/semver.ts";
import {
  type Ed25519KeyFile,
  generateEd25519KeyFile,
  sha256Hex,
  signManifestBytes,
  verifyManifestSignatureBytes,
} from "./crypto.ts";
import {
  type ExtensionTemplate,
  renderAssemblyScriptTemplate,
  renderRustTemplate,
} from "./templates.ts";
import {
  type ZipFileEntry,
  buildDeterministicZip,
  readAndValidateZip,
  validateArchivePath,
} from "./zip.ts";

const SAFE_ID_RE = /^[a-z0-9]+([._-][a-z0-9]+)*$/;
const PERMISSION_RE = /^[a-z][a-z0-9_-]*(\.[a-z][a-z0-9_-]*)*$/;
const WASM_MAGIC = Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);
const VALID_CODECS = new Set(["raw", "msgpack", "json"]);

export interface RnxConfigFile {
  manifestVersion: number;
  id: string;
  name: string;
  version: string;
  author: string;
  requiredLibraryVersion: string;
  requiredAppVersion: string;
  description?: string;
  homepage?: string;
  repository?: string;
  license?: string;
  keywords?: string[];
  icon?: string;
  permissions: string[];
  assets: Array<{ path: string; mimeType?: string }>;
  functions: Array<{
    name: string;
    path: string;
    source?: string;
    codec?: "raw" | "msgpack" | "json";
    inputCodec?: "raw" | "msgpack" | "json";
    outputCodec?: "raw" | "msgpack" | "json";
    permissions?: string[];
    usesAsyncHostCalls?: boolean;
    description?: string;
  }>;
  metadata?: Record<string, unknown>;
}

export interface InitOptions {
  dir: string;
  template: ExtensionTemplate;
  id: string;
  name: string;
  version: string;
  author: string;
  force?: boolean;
}

export interface KeygenOptions {
  outPath: string;
  force?: boolean;
}

export interface PackOptions {
  dir: string;
  outPath: string;
  keyPath?: string;
}

export interface SignOptions {
  zipPath: string;
  outPath?: string;
  keyPath: string;
}

export type VerifySignaturePolicy = "none" | "optional" | "pinned" | "tofu";

export interface VerifyOptions {
  zipPath: string;
  appVersion: string;
  libVersion?: string;
  policy?: VerifySignaturePolicy;
  trustedPublicKeys?: string[];
  pinnedFingerprint?: string;
}

export interface VerifySummary {
  id: string;
  version: string;
  signatureStatus: "skipped" | "unverified" | "verified";
  fingerprint?: string;
  assets: number;
  functions: number;
}

function assertSafeId(id: string): void {
  if (id.length < 3 || id.length > 128 || !SAFE_ID_RE.test(id)) {
    throw new Error(`Invalid extension id '${id}'`);
  }
}

function assertSemver(ver: string, label: string): void {
  if (!parseSemver(ver)) {
    throw new Error(`Invalid SemVer for ${label}: '${ver}'`);
  }
}

function readKeyFile(keyPath: string): Ed25519KeyFile {
  const parsed = JSON.parse(fs.readFileSync(keyPath, "utf8")) as Ed25519KeyFile;
  if (parsed.version !== 1 || parsed.algorithm !== "ed25519") {
    throw new Error(`Invalid Ed25519 key file: '${keyPath}'`);
  }
  return parsed;
}

/** Scaffolds a new extension project from a Rust or AssemblyScript template. */
export function initExtension(options: InitOptions): { filesCreated: string[] } {
  assertSafeId(options.id);
  assertSemver(options.version, "version");
  if (options.template !== "rust" && options.template !== "assemblyscript") {
    throw new Error(
      `Unsupported template '${String(options.template)}' (use rust or assemblyscript)`,
    );
  }

  const targetDir = path.resolve(options.dir);
  if (fs.existsSync(targetDir) && !options.force) {
    const existing = fs.readdirSync(targetDir);
    if (existing.length > 0) {
      throw new Error(`Target directory '${targetDir}' is not empty (pass --force to overwrite)`);
    }
  }
  fs.mkdirSync(targetDir, { recursive: true });

  const tplOpts = {
    id: options.id,
    name: options.name,
    version: options.version,
    author: options.author,
  };
  const rendered =
    options.template === "rust"
      ? renderRustTemplate(tplOpts)
      : renderAssemblyScriptTemplate(tplOpts);

  const filesCreated: string[] = [];
  for (const [relPath, content] of rendered.entries()) {
    const fullPath = path.join(targetDir, relPath);
    fs.mkdirSync(path.dirname(fullPath), { recursive: true });
    if (typeof content === "string") {
      fs.writeFileSync(fullPath, content, "utf8");
    } else {
      fs.writeFileSync(fullPath, content);
    }
    filesCreated.push(relPath);
  }
  return { filesCreated };
}

/** Generates an Ed25519 signing key file with mode `0o600`. */
export function keygenCommand(options: KeygenOptions): Ed25519KeyFile {
  const outPath = path.resolve(options.outPath);
  if (fs.existsSync(outPath) && !options.force) {
    throw new Error(`Key file '${outPath}' already exists (pass --force to overwrite)`);
  }
  const keyFile = generateEd25519KeyFile();
  fs.mkdirSync(path.dirname(outPath), { recursive: true });
  fs.writeFileSync(outPath, `${JSON.stringify(keyFile, null, 2)}\n`, {
    encoding: "utf8",
    mode: 0o600,
  });
  return keyFile;
}

/** Packs an extension project directory into a deterministic `.zip` archive (optionally signed). */
export function packExtension(options: PackOptions): {
  outPath: string;
  size: number;
  sha256: string;
  signed: boolean;
} {
  const projectDir = path.resolve(options.dir);
  const configPath = path.join(projectDir, "rnx.config.json");
  if (!fs.existsSync(configPath)) {
    throw new Error(`Missing rnx.config.json in '${projectDir}'`);
  }

  const config = JSON.parse(fs.readFileSync(configPath, "utf8")) as RnxConfigFile;
  if (config.manifestVersion !== 1) {
    throw new Error("manifestVersion must be 1");
  }
  assertSafeId(config.id);
  assertSemver(config.version, "version");
  for (const perm of config.permissions) {
    if (!PERMISSION_RE.test(perm)) {
      throw new Error(`Invalid permission identifier '${perm}'`);
    }
  }
  const rootPerms = new Set(config.permissions);

  const zipEntries: ZipFileEntry[] = [];
  const manifestAssets: Array<{ path: string; sha256: string; size: number; mimeType?: string }> =
    [];
  for (const asset of config.assets) {
    const archivePath = validateArchivePath(asset.path);
    const fullPath = path.join(projectDir, archivePath);
    if (!fs.existsSync(fullPath)) {
      throw new Error(`Asset file missing: '${fullPath}'`);
    }
    const bytes = new Uint8Array(fs.readFileSync(fullPath));
    const entry: { path: string; sha256: string; size: number; mimeType?: string } = {
      path: archivePath,
      sha256: sha256Hex(bytes),
      size: bytes.byteLength,
    };
    if (asset.mimeType) {
      entry.mimeType = asset.mimeType;
    }
    manifestAssets.push(entry);
    zipEntries.push({ path: archivePath, data: bytes });
  }

  const manifestFunctions: Array<Record<string, unknown>> = [];
  for (const fn of config.functions) {
    const archivePath = validateArchivePath(fn.path);
    const sourcePath = path.join(projectDir, fn.source ?? archivePath);
    if (!fs.existsSync(sourcePath)) {
      throw new Error(`WASM file missing for function '${fn.name}': '${sourcePath}'`);
    }
    const bytes = new Uint8Array(fs.readFileSync(sourcePath));
    if (bytes.byteLength < 8 || !Buffer.from(bytes.subarray(0, 8)).equals(WASM_MAGIC)) {
      throw new Error(`Function '${fn.name}' at '${sourcePath}' is not a valid WASM v1 module`);
    }
    if (fn.codec && !VALID_CODECS.has(fn.codec)) {
      throw new Error(`Invalid codec '${fn.codec}' for function '${fn.name}'`);
    }
    if (fn.permissions) {
      for (const perm of fn.permissions) {
        if (!PERMISSION_RE.test(perm) || !rootPerms.has(perm)) {
          throw new Error(
            `Function '${fn.name}' declares permission '${perm}' not in root permissions`,
          );
        }
      }
    }
    const entry: Record<string, unknown> = {
      name: fn.name,
      path: archivePath,
      sha256: sha256Hex(bytes),
      size: bytes.byteLength,
    };
    if (fn.codec) {
      entry["codec"] = fn.codec;
    }
    if (fn.inputCodec) {
      entry["inputCodec"] = fn.inputCodec;
    }
    if (fn.outputCodec) {
      entry["outputCodec"] = fn.outputCodec;
    }
    if (fn.permissions) {
      entry["permissions"] = fn.permissions;
    }
    if (fn.usesAsyncHostCalls !== undefined) {
      entry["usesAsyncHostCalls"] = fn.usesAsyncHostCalls;
    }
    if (fn.description) {
      entry["description"] = fn.description;
    }
    manifestFunctions.push(entry);
    zipEntries.push({ path: archivePath, data: bytes });
  }

  const manifest: Record<string, unknown> = {
    manifestVersion: 1,
    id: config.id,
    name: config.name,
    version: config.version,
    author: config.author,
    requiredLibraryVersion: config.requiredLibraryVersion,
    requiredAppVersion: config.requiredAppVersion,
    permissions: config.permissions,
    assets: manifestAssets,
    functions: manifestFunctions,
  };
  for (const field of [
    "description",
    "homepage",
    "repository",
    "license",
    "keywords",
    "icon",
    "metadata",
  ] as const) {
    if (config[field] !== undefined) {
      manifest[field] = config[field];
    }
  }

  const manifestBytes = new Uint8Array(
    Buffer.from(`${JSON.stringify(manifest, null, 2)}\n`, "utf8"),
  );
  zipEntries.push({ path: "manifest.json", data: manifestBytes });

  let signed = false;
  if (options.keyPath) {
    const keyFile = readKeyFile(path.resolve(options.keyPath));
    const sigEnvelope = signManifestBytes(manifestBytes, keyFile);
    zipEntries.push({
      path: "manifest.sig",
      data: new Uint8Array(Buffer.from(`${JSON.stringify(sigEnvelope, null, 2)}\n`, "utf8")),
    });
    signed = true;
  }

  const zipBytes = buildDeterministicZip(zipEntries);
  const outPath = path.resolve(options.outPath);
  fs.mkdirSync(path.dirname(outPath), { recursive: true });
  fs.writeFileSync(outPath, zipBytes);

  return {
    outPath,
    size: zipBytes.byteLength,
    sha256: sha256Hex(zipBytes),
    signed,
  };
}

/** Signs (or re-signs) an existing `.zip` extension archive by embedding `manifest.sig`. */
export function signArchive(options: SignOptions): { outPath: string; fingerprint: string } {
  const zipPath = path.resolve(options.zipPath);
  const outPath = path.resolve(options.outPath ?? zipPath);
  const files = readAndValidateZip(new Uint8Array(fs.readFileSync(zipPath)));
  const manifestBytes = files.get("manifest.json");
  if (!manifestBytes) {
    throw new Error("Archive is missing root manifest.json");
  }

  const keyFile = readKeyFile(path.resolve(options.keyPath));
  const envelope = signManifestBytes(manifestBytes, keyFile);
  files.set(
    "manifest.sig",
    new Uint8Array(Buffer.from(`${JSON.stringify(envelope, null, 2)}\n`, "utf8")),
  );

  const entries: ZipFileEntry[] = [];
  for (const [entryPath, data] of files.entries()) {
    entries.push({ path: entryPath, data });
  }
  const signedZip = buildDeterministicZip(entries);
  fs.mkdirSync(path.dirname(outPath), { recursive: true });

  const tmpPath = `${outPath}.tmp-${process.pid}`;
  fs.writeFileSync(tmpPath, signedZip);
  fs.renameSync(tmpPath, outPath);
  return { outPath, fingerprint: keyFile.fingerprint };
}

/** Verifies archive structure, manifest, SemVer compatibility, hashes, parity, and signatures. */
export function verifyArchive(options: VerifyOptions): VerifySummary {
  const zipPath = path.resolve(options.zipPath);
  const files = readAndValidateZip(new Uint8Array(fs.readFileSync(zipPath)));
  const manifestBytes = files.get("manifest.json");
  if (!manifestBytes) {
    throw new Error("MANIFEST_MISSING: root manifest.json not found");
  }

  const manifest = JSON.parse(Buffer.from(manifestBytes).toString("utf8")) as {
    manifestVersion: number;
    id: string;
    version: string;
    requiredLibraryVersion: string;
    requiredAppVersion: string;
    permissions: string[];
    assets: Array<{ path: string; sha256: string; size: number }>;
    functions: Array<{ name: string; path: string; sha256: string; size: number }>;
  };

  if (manifest.manifestVersion !== 1) {
    throw new Error(`MANIFEST_UNSUPPORTED_VERSION: ${manifest.manifestVersion}`);
  }
  assertSafeId(manifest.id);
  assertSemver(manifest.version, "manifest.version");

  const libVersion = options.libVersion ?? "0.1.0";
  if (!satisfiesSemverRange(libVersion, manifest.requiredLibraryVersion)) {
    throw new Error(
      `MANIFEST_INCOMPATIBLE_LIBRARY_VERSION: required ${manifest.requiredLibraryVersion}, actual ${libVersion}`,
    );
  }
  if (!satisfiesSemverRange(options.appVersion, manifest.requiredAppVersion)) {
    throw new Error(
      `MANIFEST_INCOMPATIBLE_APP_VERSION: required ${manifest.requiredAppVersion}, actual ${options.appVersion}`,
    );
  }

  const declared = new Set<string>(["manifest.json"]);
  if (files.has("manifest.sig")) {
    declared.add("manifest.sig");
  }

  const checkDeclared = (entry: { path: string; sha256: string; size: number }) => {
    validateArchivePath(entry.path);
    declared.add(entry.path);
    const data = files.get(entry.path);
    if (!data) {
      throw new Error(`INTEGRITY_MISSING_FILE: '${entry.path}'`);
    }
    if (data.byteLength !== entry.size) {
      throw new Error(
        `INTEGRITY_HASH_MISMATCH: '${entry.path}' size expected ${entry.size}, actual ${data.byteLength}`,
      );
    }
    const actualSha = sha256Hex(data);
    if (actualSha !== entry.sha256) {
      throw new Error(
        `INTEGRITY_HASH_MISMATCH: '${entry.path}' sha256 expected ${entry.sha256}, actual ${actualSha}`,
      );
    }
  };

  for (const asset of manifest.assets) {
    checkDeclared(asset);
  }
  for (const fn of manifest.functions) {
    checkDeclared(fn);
  }
  for (const actualPath of files.keys()) {
    if (!declared.has(actualPath)) {
      throw new Error(`INTEGRITY_ORPHAN_FILE: '${actualPath}'`);
    }
  }

  const policy = options.policy ?? "none";
  const sigBytes = files.get("manifest.sig");
  let signatureStatus: "skipped" | "unverified" | "verified" = "skipped";
  let fingerprint: string | undefined;

  if (policy === "optional") {
    if (!sigBytes) {
      signatureStatus = "unverified";
    } else {
      const verified = verifyManifestSignatureBytes(manifestBytes, sigBytes);
      signatureStatus = "verified";
      fingerprint = verified.fingerprint;
    }
  } else if (policy === "pinned") {
    if (!sigBytes) {
      throw new Error("SIGNATURE_MISSING: pinned policy requires manifest.sig");
    }
    const verified = verifyManifestSignatureBytes(manifestBytes, sigBytes);
    const trusted = options.trustedPublicKeys ?? [];
    if (!trusted.includes(verified.publicKey)) {
      throw new Error(`SIGNATURE_KEY_NOT_TRUSTED: ${verified.fingerprint}`);
    }
    signatureStatus = "verified";
    fingerprint = verified.fingerprint;
  } else if (policy === "tofu") {
    if (!sigBytes) {
      if (options.pinnedFingerprint) {
        throw new Error("SIGNATURE_MISSING: tofu upgrade requires manifest.sig");
      }
      signatureStatus = "unverified";
    } else {
      const verified = verifyManifestSignatureBytes(manifestBytes, sigBytes);
      if (options.pinnedFingerprint && verified.fingerprint !== options.pinnedFingerprint) {
        throw new Error(
          `SIGNATURE_KEY_MISMATCH: expected ${options.pinnedFingerprint}, actual ${verified.fingerprint}`,
        );
      }
      signatureStatus = "verified";
      fingerprint = verified.fingerprint;
    }
  }

  return {
    id: manifest.id,
    version: manifest.version,
    signatureStatus,
    fingerprint,
    assets: manifest.assets.length,
    functions: manifest.functions.length,
  };
}
