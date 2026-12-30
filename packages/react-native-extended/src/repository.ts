import { collectManifestPermissions } from "./registry.js";
import { compareSemver, parseSemver, satisfiesSemverRange } from "./semver.js";
import { sha256Hex } from "./sha256.js";
import { type InstalledExtensionRecord, RnxError } from "./types.js";

export type PlatformName = "ios" | "android" | "web";

export interface RepositoryConfig {
  id: string;
  urlTemplate: string;
  headers?: Record<string, string>;
  variables?: Record<string, string>;
  timeoutMs?: number;
  maxIndexBytes?: number;
}

export interface RepositoryMetadata {
  id: string;
  name: string;
  description?: string;
  url?: string;
  generatedAt?: string;
  publicKeys?: string[];
}

export interface RepositoryRelease {
  version: string;
  downloadUrl: string;
  sha256: string;
  size: number;
  requiredLibraryVersion: string;
  requiredAppVersion: string;
  platforms?: PlatformName[];
  permissions?: string[];
  signed?: boolean;
  publishedAt?: string;
  changelog?: string;
  deprecated?: boolean;
}

export interface RepositoryExtensionEntry {
  id: string;
  name: string;
  author: string;
  latestVersion: string;
  releases: RepositoryRelease[];
  description?: string;
  license?: string;
  keywords?: string[];
  iconUrl?: string;
  metadata?: Record<string, unknown>;
}

export interface RepositoryIndex {
  schemaVersion: 1;
  repository: RepositoryMetadata;
  extensions: RepositoryExtensionEntry[];
}

export interface CatalogExtensionItem {
  repositoryId: string;
  extension: RepositoryExtensionEntry;
  compatibleRelease: RepositoryRelease | null;
}

export interface AvailableUpdate {
  id: string;
  repositoryId: string;
  installedVersion: string;
  availableVersion: string;
  release: RepositoryRelease;
  addedPermissions: string[];
}

export interface DownloadProgress {
  receivedBytes: number;
  totalBytes: number;
}

export interface RepositoryClientOptions {
  appVersion: string;
  libraryVersion: string;
  platform: PlatformName;
  appId?: string;
  fetchImpl?: typeof fetch;
  defaultTimeoutMs?: number;
  defaultMaxIndexBytes?: number;
}

const DEFAULT_TIMEOUT_MS = 15_000;
const DEFAULT_MAX_INDEX_BYTES = 5 * 1024 * 1024;
const SAFE_ID_RE = /^[a-z0-9]+([._-][a-z0-9]+)*$/;
const SHA256_RE = /^[0-9a-f]{64}$/;
const ED25519_PUB_RE = /^[A-Za-z0-9+/]{43}=$/;
const PERMISSION_RE = /^[a-z][a-z0-9_-]*(\.[a-z][a-z0-9_-]*)*$/;
const PLACEHOLDER_RE = /\{\{([a-zA-Z0-9_.-]*)\}\}/g;
const VALID_PLATFORMS = new Set<string>(["ios", "android", "web"]);

const ROOT_KEYS = new Set(["schemaVersion", "repository", "extensions"]);
const REPO_KEYS = new Set(["id", "name", "description", "url", "generatedAt", "publicKeys"]);
const EXT_KEYS = new Set([
  "id",
  "name",
  "author",
  "latestVersion",
  "releases",
  "description",
  "license",
  "keywords",
  "iconUrl",
  "metadata",
]);
const REL_KEYS = new Set([
  "version",
  "downloadUrl",
  "sha256",
  "size",
  "requiredLibraryVersion",
  "requiredAppVersion",
  "platforms",
  "permissions",
  "signed",
  "publishedAt",
  "changelog",
  "deprecated",
]);

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function assertAllowedKeys(
  repositoryId: string,
  obj: Record<string, unknown>,
  allowed: Set<string>,
  label: string,
): void {
  for (const key of Object.keys(obj)) {
    if (!allowed.has(key)) {
      throw invalidIndex(repositoryId, `Unexpected property '${key}' in ${label}`);
    }
  }
}

function invalidIndex(repositoryId: string, reason: string): RnxError {
  return RnxError.create(
    "REPO_INVALID_INDEX",
    1504,
    "repository",
    `Invalid repository index '${repositoryId}': ${reason}`,
    { repositoryId, reason },
  );
}

function isHttpUrl(value: string): boolean {
  try {
    const parsed = new URL(value);
    return parsed.protocol === "http:" || parsed.protocol === "https:";
  } catch {
    return false;
  }
}

/**
 * Expands `{{placeholder}}` variables in a repository URL template with `encodeURIComponent`.
 * Rejects unresolved/malformed placeholders or non-HTTP(S) outputs with `REPO_TEMPLATE_ERROR`.
 */
export function expandUrlTemplate(
  template: string,
  variables: Record<string, string | undefined>,
): string {
  const expanded = template.replaceAll(PLACEHOLDER_RE, (_full, name: string) => {
    if (!name) {
      throw RnxError.create(
        "REPO_TEMPLATE_ERROR",
        1502,
        "repository",
        `Empty placeholder in repository URL template '${template}'`,
        { template, placeholder: "" },
      );
    }
    const value = variables[name];
    if (typeof value !== "string" || value.length === 0) {
      throw RnxError.create(
        "REPO_TEMPLATE_ERROR",
        1502,
        "repository",
        `Missing value for placeholder '{{${name}}}' in '${template}'`,
        { template, placeholder: name },
      );
    }
    return encodeURIComponent(value);
  });

  if (expanded.includes("{{") || expanded.includes("}}")) {
    throw RnxError.create(
      "REPO_TEMPLATE_ERROR",
      1502,
      "repository",
      `Malformed placeholder braces in repository URL template '${template}'`,
      { template, placeholder: "" },
    );
  }
  if (!isHttpUrl(expanded)) {
    throw RnxError.create(
      "REPO_TEMPLATE_ERROR",
      1502,
      "repository",
      `Expanded repository URL '${expanded}' must use http:// or https://`,
      { template, placeholder: "" },
    );
  }
  return expanded;
}

/** Validates a parsed JSON object against `docs/spec/repository.schema.json`. */
export function validateRepositoryIndex(repositoryId: string, raw: unknown): RepositoryIndex {
  if (!isRecord(raw)) {
    throw invalidIndex(repositoryId, "root must be a JSON object");
  }
  assertAllowedKeys(repositoryId, raw, ROOT_KEYS, "root");
  if (raw["schemaVersion"] !== 1) {
    throw invalidIndex(repositoryId, "schemaVersion must be 1");
  }

  const repo = raw["repository"];
  if (!isRecord(repo)) {
    throw invalidIndex(repositoryId, "repository must be an object");
  }
  assertAllowedKeys(repositoryId, repo, REPO_KEYS, "repository");
  if (typeof repo["id"] !== "string" || !SAFE_ID_RE.test(repo["id"])) {
    throw invalidIndex(repositoryId, "repository.id must match safeId pattern");
  }
  if (typeof repo["name"] !== "string" || repo["name"].length < 1 || repo["name"].length > 128) {
    throw invalidIndex(repositoryId, "repository.name must be a non-empty string (<=128 chars)");
  }
  if (repo["publicKeys"] !== undefined) {
    if (!Array.isArray(repo["publicKeys"])) {
      throw invalidIndex(repositoryId, "repository.publicKeys must be an array");
    }
    const seen = new Set<string>();
    for (const key of repo["publicKeys"]) {
      if (typeof key !== "string" || !ED25519_PUB_RE.test(key) || seen.has(key)) {
        throw invalidIndex(
          repositoryId,
          "repository.publicKeys must contain unique 44-char base64 Ed25519 keys",
        );
      }
      seen.add(key);
    }
  }

  const extensions = raw["extensions"];
  if (!Array.isArray(extensions)) {
    throw invalidIndex(repositoryId, "extensions must be an array");
  }

  for (const ext of extensions) {
    if (!isRecord(ext)) {
      throw invalidIndex(repositoryId, "extension entry must be an object");
    }
    assertAllowedKeys(repositoryId, ext, EXT_KEYS, "extensionEntry");
    if (typeof ext["id"] !== "string" || ext["id"].length < 3 || !SAFE_ID_RE.test(ext["id"])) {
      throw invalidIndex(repositoryId, "extension.id must match safeId pattern");
    }
    if (typeof ext["name"] !== "string" || ext["name"].length < 1 || ext["name"].length > 128) {
      throw invalidIndex(repositoryId, `extension '${ext["id"]}' has invalid name`);
    }
    if (
      typeof ext["author"] !== "string" ||
      ext["author"].length < 1 ||
      ext["author"].length > 128
    ) {
      throw invalidIndex(repositoryId, `extension '${ext["id"]}' has invalid author`);
    }
    if (typeof ext["latestVersion"] !== "string" || !parseSemver(ext["latestVersion"])) {
      throw invalidIndex(repositoryId, `extension '${ext["id"]}' has invalid latestVersion`);
    }
    if (!Array.isArray(ext["releases"]) || ext["releases"].length < 1) {
      throw invalidIndex(
        repositoryId,
        `extension '${ext["id"]}' must declare at least one release`,
      );
    }

    for (const rel of ext["releases"]) {
      if (!isRecord(rel)) {
        throw invalidIndex(repositoryId, `extension '${ext["id"]}' release must be an object`);
      }
      assertAllowedKeys(repositoryId, rel, REL_KEYS, "releaseEntry");
      if (typeof rel["version"] !== "string" || !parseSemver(rel["version"])) {
        throw invalidIndex(repositoryId, `extension '${ext["id"]}' has invalid release version`);
      }
      if (typeof rel["downloadUrl"] !== "string" || !isHttpUrl(rel["downloadUrl"])) {
        throw invalidIndex(
          repositoryId,
          `extension '${ext["id"]}' release '${rel["version"]}' has invalid downloadUrl`,
        );
      }
      if (typeof rel["sha256"] !== "string" || !SHA256_RE.test(rel["sha256"])) {
        throw invalidIndex(
          repositoryId,
          `extension '${ext["id"]}' release '${rel["version"]}' has invalid sha256`,
        );
      }
      if (typeof rel["size"] !== "number" || !Number.isInteger(rel["size"]) || rel["size"] < 1) {
        throw invalidIndex(
          repositoryId,
          `extension '${ext["id"]}' release '${rel["version"]}' size must be a positive integer`,
        );
      }
      if (
        typeof rel["requiredLibraryVersion"] !== "string" ||
        rel["requiredLibraryVersion"].length < 1
      ) {
        throw invalidIndex(
          repositoryId,
          `extension '${ext["id"]}' release '${rel["version"]}' missing requiredLibraryVersion`,
        );
      }
      if (typeof rel["requiredAppVersion"] !== "string" || rel["requiredAppVersion"].length < 1) {
        throw invalidIndex(
          repositoryId,
          `extension '${ext["id"]}' release '${rel["version"]}' missing requiredAppVersion`,
        );
      }
      if (rel["platforms"] !== undefined) {
        if (!Array.isArray(rel["platforms"])) {
          throw invalidIndex(repositoryId, "release.platforms must be an array");
        }
        for (const platform of rel["platforms"]) {
          if (typeof platform !== "string" || !VALID_PLATFORMS.has(platform)) {
            throw invalidIndex(repositoryId, `invalid platform '${String(platform)}'`);
          }
        }
      }
      if (rel["permissions"] !== undefined) {
        if (!Array.isArray(rel["permissions"])) {
          throw invalidIndex(repositoryId, "release.permissions must be an array");
        }
        for (const perm of rel["permissions"]) {
          if (typeof perm !== "string" || !PERMISSION_RE.test(perm)) {
            throw invalidIndex(repositoryId, `invalid permission '${String(perm)}'`);
          }
        }
      }
    }
  }

  return raw as unknown as RepositoryIndex;
}

/** Selects the highest compatible SemVer release for the host app, library, and platform. */
export function selectCompatibleRelease(
  releases: RepositoryRelease[],
  context: {
    appVersion: string;
    libraryVersion: string;
    platform: PlatformName;
    requestedVersion?: string;
  },
): RepositoryRelease | null {
  const candidates = releases.filter((rel) => {
    if (context.requestedVersion) {
      if (rel.version !== context.requestedVersion) {
        return false;
      }
    } else if (rel.deprecated) {
      return false;
    }
    if (rel.platforms && rel.platforms.length > 0 && !rel.platforms.includes(context.platform)) {
      return false;
    }
    return (
      satisfiesSemverRange(context.appVersion, rel.requiredAppVersion) &&
      satisfiesSemverRange(context.libraryVersion, rel.requiredLibraryVersion)
    );
  });

  if (candidates.length === 0) {
    return null;
  }
  let best = candidates[0]!;
  for (let i = 1; i < candidates.length; i += 1) {
    const current = candidates[i]!;
    if (compareSemver(current.version, best.version) > 0) {
      best = current;
    }
  }
  return best;
}

async function readResponseWithLimit(
  response: Response,
  url: string,
  byteLimit: number,
  onProgress?: (progress: DownloadProgress) => void,
  declaredTotal?: number,
): Promise<Uint8Array> {
  const contentLengthHeader = response.headers.get("content-length");
  if (contentLengthHeader !== null) {
    const parsedLen = Number(contentLengthHeader);
    if (Number.isFinite(parsedLen) && parsedLen > byteLimit) {
      await response.body?.cancel().catch(() => {});
      throw RnxError.create(
        "REPO_DOWNLOAD_LIMIT_EXCEEDED",
        1505,
        "repository",
        `Download Content-Length (${parsedLen}) exceeds limit (${byteLimit})`,
        { url, limit: byteLimit, actual: parsedLen },
      );
    }
  }

  const reader = response.body?.getReader();
  if (!reader) {
    const buffer = new Uint8Array(await response.arrayBuffer());
    if (buffer.byteLength > byteLimit) {
      throw RnxError.create(
        "REPO_DOWNLOAD_LIMIT_EXCEEDED",
        1505,
        "repository",
        `Downloaded body (${buffer.byteLength}) exceeds limit (${byteLimit})`,
        { url, limit: byteLimit, actual: buffer.byteLength },
      );
    }
    onProgress?.({
      receivedBytes: buffer.byteLength,
      totalBytes: declaredTotal ?? buffer.byteLength,
    });
    return buffer;
  }

  const chunks: Uint8Array[] = [];
  let total = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) {
        break;
      }
      if (!value || value.byteLength === 0) {
        continue;
      }
      total += value.byteLength;
      if (total > byteLimit) {
        await reader.cancel().catch(() => {});
        throw RnxError.create(
          "REPO_DOWNLOAD_LIMIT_EXCEEDED",
          1505,
          "repository",
          `Streamed download exceeded limit (${byteLimit} bytes)`,
          { url, limit: byteLimit, actual: total },
        );
      }
      chunks.push(value);
      onProgress?.({ receivedBytes: total, totalBytes: declaredTotal ?? total });
    }
  } finally {
    reader.releaseLock();
  }

  const combined = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    combined.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return combined;
}

async function fetchWithTimeout(
  url: string,
  options: {
    headers?: Record<string, string>;
    fetchImpl: typeof fetch;
    timeoutMs: number;
    signal?: AbortSignal;
  },
): Promise<Response> {
  const controller = new AbortController();
  let timedOut = false;
  let callerAborted = false;

  const onCallerAbort = () => {
    callerAborted = true;
    controller.abort();
  };
  if (options.signal) {
    if (options.signal.aborted) {
      throw RnxError.create("OPERATION_ABORTED", 1401, "lifecycle", "Download aborted by caller", {
        stage: "repository-fetch",
      });
    }
    options.signal.addEventListener("abort", onCallerAbort, { once: true });
  }

  const timer = setTimeout(() => {
    timedOut = true;
    controller.abort();
  }, options.timeoutMs);

  try {
    const response = await options.fetchImpl(url, {
      headers: options.headers,
      signal: controller.signal,
    });
    if (!response.ok) {
      throw RnxError.create(
        "REPO_NETWORK_ERROR",
        1503,
        "repository",
        `HTTP ${response.status} fetching '${url}'`,
        { url, status: response.status, reason: response.statusText || `HTTP ${response.status}` },
      );
    }
    return response;
  } catch (err) {
    if (err instanceof RnxError) {
      throw err;
    }
    if (callerAborted) {
      throw RnxError.create("OPERATION_ABORTED", 1401, "lifecycle", "Download aborted by caller", {
        stage: "repository-fetch",
      });
    }
    const reason = timedOut
      ? `request timed out after ${options.timeoutMs} ms`
      : err instanceof Error
        ? err.message
        : String(err);
    throw RnxError.create(
      "REPO_NETWORK_ERROR",
      1503,
      "repository",
      `Failed fetching '${url}': ${reason}`,
      { url, reason },
    );
  } finally {
    clearTimeout(timer);
    options.signal?.removeEventListener("abort", onCallerAbort);
  }
}

/**
 * Streams a release `.zip` archive enforcing pre-flight size limits, live Content-Length and
 * chunk-by-chunk ceilings, exact byte size matching, and SHA-256 verification.
 */
export async function downloadReleaseArchive(
  release: RepositoryRelease,
  options: {
    extensionId: string;
    maxZipSize: number;
    headers?: Record<string, string>;
    fetchImpl?: typeof fetch;
    signal?: AbortSignal;
    timeoutMs?: number;
    onDownloadProgress?: (progress: DownloadProgress) => void;
  },
): Promise<Uint8Array> {
  if (release.size > options.maxZipSize) {
    throw RnxError.create(
      "REPO_DOWNLOAD_LIMIT_EXCEEDED",
      1505,
      "repository",
      `Release '${options.extensionId}@${release.version}' declared size (${release.size}) exceeds maxZipSize (${options.maxZipSize})`,
      { url: release.downloadUrl, limit: options.maxZipSize, actual: release.size },
    );
  }

  const fetchImpl = options.fetchImpl ?? globalThis.fetch;
  const response = await fetchWithTimeout(release.downloadUrl, {
    headers: options.headers,
    fetchImpl,
    timeoutMs: options.timeoutMs ?? DEFAULT_TIMEOUT_MS,
    signal: options.signal,
  });

  const byteLimit = Math.min(options.maxZipSize, release.size);
  const bytes = await readResponseWithLimit(
    response,
    release.downloadUrl,
    byteLimit,
    options.onDownloadProgress,
    release.size,
  );
  if (bytes.byteLength !== release.size) {
    throw RnxError.create(
      "REPO_DOWNLOAD_LIMIT_EXCEEDED",
      1505,
      "repository",
      `Downloaded size (${bytes.byteLength}) does not match declared release size (${release.size})`,
      { url: release.downloadUrl, limit: release.size, actual: bytes.byteLength },
    );
  }

  const actualSha = await sha256Hex(bytes);
  if (actualSha !== release.sha256) {
    throw RnxError.create(
      "REPO_PACKAGE_HASH_MISMATCH",
      1506,
      "repository",
      `Downloaded archive SHA-256 mismatch for '${options.extensionId}@${release.version}'`,
      { extensionId: options.extensionId, expected: release.sha256, actual: actualSha },
    );
  }
  return bytes;
}

/**
 * Multi-repository catalog client supporting URL template expansion, `repository.json`
 * validation, filtering, update discovery, and verified streaming archive downloads.
 */
export class RepositoryClient {
  private readonly repos = new Map<string, RepositoryConfig>();
  private readonly appVersion: string;
  private readonly libraryVersion: string;
  private readonly platform: PlatformName;
  private readonly appId: string;
  private readonly fetchImpl: typeof fetch;
  private readonly defaultTimeoutMs: number;
  private readonly defaultMaxIndexBytes: number;

  constructor(options: RepositoryClientOptions) {
    this.appVersion = options.appVersion;
    this.libraryVersion = options.libraryVersion;
    this.platform = options.platform;
    this.appId = options.appId ?? "app";
    this.fetchImpl = options.fetchImpl ?? globalThis.fetch;
    this.defaultTimeoutMs = options.defaultTimeoutMs ?? DEFAULT_TIMEOUT_MS;
    this.defaultMaxIndexBytes = options.defaultMaxIndexBytes ?? DEFAULT_MAX_INDEX_BYTES;
  }

  addRepository(config: RepositoryConfig): void {
    if (!config.id || !SAFE_ID_RE.test(config.id)) {
      throw RnxError.create(
        "CONFIG_INVALID",
        1601,
        "config",
        `Invalid repository id '${config.id}'`,
        { field: "repository.id", reason: "must match safeId pattern" },
      );
    }
    this.repos.set(config.id, config);
  }

  removeRepository(id: string): boolean {
    return this.repos.delete(id);
  }

  getRepositories(): RepositoryConfig[] {
    return Array.from(this.repos.values());
  }

  async fetchIndex(repositoryId: string, signal?: AbortSignal): Promise<RepositoryIndex> {
    const repo = this.repos.get(repositoryId);
    if (!repo) {
      throw RnxError.create(
        "REPO_NOT_FOUND",
        1501,
        "repository",
        `Repository '${repositoryId}' is not registered`,
        { repositoryId },
      );
    }

    const url = expandUrlTemplate(repo.urlTemplate, {
      ...repo.variables,
      app: this.appVersion,
      library: this.libraryVersion,
      platform: this.platform,
      appId: this.appId,
    });

    const response = await fetchWithTimeout(url, {
      headers: repo.headers,
      fetchImpl: this.fetchImpl,
      timeoutMs: repo.timeoutMs ?? this.defaultTimeoutMs,
      signal,
    });

    const rawBytes = await readResponseWithLimit(
      response,
      url,
      repo.maxIndexBytes ?? this.defaultMaxIndexBytes,
    );
    let parsed: unknown;
    try {
      parsed = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(rawBytes));
    } catch (err) {
      throw invalidIndex(repositoryId, err instanceof Error ? err.message : String(err));
    }
    return validateRepositoryIndex(repositoryId, parsed);
  }

  async list(
    options: { repositoryId?: string; compatibleOnly?: boolean; signal?: AbortSignal } = {},
  ): Promise<CatalogExtensionItem[]> {
    const repoIds = options.repositoryId ? [options.repositoryId] : Array.from(this.repos.keys());
    const compatibleOnly = options.compatibleOnly ?? true;
    const results: CatalogExtensionItem[] = [];

    for (const repoId of repoIds) {
      const index = await this.fetchIndex(repoId, options.signal);
      for (const extension of index.extensions) {
        const compatibleRelease = selectCompatibleRelease(extension.releases, {
          appVersion: this.appVersion,
          libraryVersion: this.libraryVersion,
          platform: this.platform,
        });
        if (compatibleOnly && !compatibleRelease) {
          continue;
        }
        results.push({ repositoryId: repoId, extension, compatibleRelease });
      }
    }
    return results;
  }

  async search(
    query: string,
    options: {
      repositoryId?: string;
      compatibleOnly?: boolean;
      limit?: number;
      signal?: AbortSignal;
    } = {},
  ): Promise<CatalogExtensionItem[]> {
    const needle = query.trim().toLowerCase();
    const items = await this.list(options);
    const filtered = !needle
      ? items
      : items.filter(({ extension }) => {
          const haystacks = [
            extension.id,
            extension.name,
            extension.author,
            extension.description ?? "",
            ...(extension.keywords ?? []),
          ];
          return haystacks.some((value) => value.toLowerCase().includes(needle));
        });
    return options.limit !== undefined ? filtered.slice(0, options.limit) : filtered;
  }

  async checkUpdates(
    installedRecords: InstalledExtensionRecord[],
    options: { repositoryId?: string; signal?: AbortSignal } = {},
  ): Promise<AvailableUpdate[]> {
    const catalog = await this.list({
      repositoryId: options.repositoryId,
      compatibleOnly: true,
      signal: options.signal,
    });
    const installedById = new Map(installedRecords.map((rec) => [rec.id, rec]));
    const updatesById = new Map<string, AvailableUpdate>();

    for (const item of catalog) {
      const installed = installedById.get(item.extension.id);
      const release = item.compatibleRelease;
      if (!installed || !release) {
        continue;
      }
      if (compareSemver(release.version, installed.version) <= 0) {
        continue;
      }
      const prev = updatesById.get(installed.id);
      if (prev && compareSemver(release.version, prev.availableVersion) <= 0) {
        continue;
      }
      const existingPerms = new Set(collectManifestPermissions(installed.manifest));
      const addedPermissions = (release.permissions ?? []).filter(
        (perm) => !existingPerms.has(perm),
      );
      updatesById.set(installed.id, {
        id: installed.id,
        repositoryId: item.repositoryId,
        installedVersion: installed.version,
        availableVersion: release.version,
        release,
        addedPermissions,
      });
    }
    return Array.from(updatesById.values());
  }

  /** Resolves the best compatible release metadata without downloading the archive bytes. */
  async resolveExtensionRelease(
    extensionId: string,
    options: {
      repositoryId?: string;
      version?: string;
      signal?: AbortSignal;
    } = {},
  ): Promise<{ repositoryId: string; release: RepositoryRelease }> {
    const repoIds = options.repositoryId ? [options.repositoryId] : Array.from(this.repos.keys());

    let matchedRepoId: string | null = null;
    let matchedRelease: RepositoryRelease | null = null;
    for (const repoId of repoIds) {
      const index = await this.fetchIndex(repoId, options.signal);
      const entry = index.extensions.find((ext) => ext.id === extensionId);
      if (!entry) {
        continue;
      }
      const candidate = selectCompatibleRelease(entry.releases, {
        appVersion: this.appVersion,
        libraryVersion: this.libraryVersion,
        platform: this.platform,
        requestedVersion: options.version,
      });
      if (!candidate) {
        continue;
      }
      if (!matchedRelease || compareSemver(candidate.version, matchedRelease.version) > 0) {
        matchedRepoId = repoId;
        matchedRelease = candidate;
      }
    }

    if (!matchedRepoId || !matchedRelease) {
      throw RnxError.create(
        "EXTENSION_NOT_FOUND",
        1403,
        "lifecycle",
        `Compatible extension '${extensionId}' not found in configured repositories`,
        { extensionId },
      );
    }

    return { repositoryId: matchedRepoId, release: matchedRelease };
  }

  async downloadExtension(
    extensionId: string,
    options: {
      repositoryId?: string;
      version?: string;
      maxZipSize: number;
      signal?: AbortSignal;
      onDownloadProgress?: (progress: DownloadProgress) => void;
    },
  ): Promise<{ repositoryId: string; release: RepositoryRelease; zipBytes: Uint8Array }> {
    const { repositoryId: matchedRepoId, release: matchedRelease } =
      await this.resolveExtensionRelease(extensionId, {
        repositoryId: options.repositoryId,
        version: options.version,
        signal: options.signal,
      });

    const repoConfig = this.repos.get(matchedRepoId)!;
    const zipBytes = await downloadReleaseArchive(matchedRelease, {
      extensionId,
      maxZipSize: options.maxZipSize,
      headers: repoConfig.headers,
      fetchImpl: this.fetchImpl,
      timeoutMs: repoConfig.timeoutMs ?? this.defaultTimeoutMs,
      signal: options.signal,
      onDownloadProgress: options.onDownloadProgress,
    });
    return { repositoryId: matchedRepoId, release: matchedRelease, zipBytes };
  }
}
