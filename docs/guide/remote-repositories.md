# Remote Repositories

`ExtensionManager` includes a multi-repository client supporting dynamic URL templates, compatibility filtering, update discovery, and SHA-256 verified streaming downloads.

## Adding Repositories with URL Templates

URL templates support built-in placeholders (automatically percent-encoded):

- `{{app}}` — host app version (`appVersion`).
- `{{library}}` — `react-native-extended` version.
- `{{platform}}` — `"ios"`, `"android"`, or `"web"`.
- `{{appId}}` — host app identifier (`appId`).
- Any custom key supplied in `variables`.

```ts
extensions.addRepository({
  id: "official",
  urlTemplate:
    "https://extensions.example.com/index.json?a={{app}}&l={{library}}&p={{platform}}&id={{appId}}&ch={{channel}}",
  variables: { channel: "stable" },
  headers: { Authorization: "Bearer <token>" },
});
```

Missing or malformed placeholders fail fast with `REPO_TEMPLATE_ERROR` (`1502`).

## Browsing, Searching, and Checking Updates

```ts
// List compatible extensions across all registered repositories
const catalog = await extensions.list();

// Search by id, name, author, description, or keywords
const matches = await extensions.search("audio", {
  repositoryId: "official",
  limit: 10,
});

// Find newer compatible versions for installed extensions
const updates = await extensions.checkUpdates();
for (const update of updates) {
  console.log(
    `${update.id}: ${update.installedVersion} -> ${update.availableVersion}`,
    "new permissions:",
    update.addedPermissions,
  );
}
```

Deprecated releases, platform mismatches, and incompatible SemVer requirements are filtered out automatically.

## Installing and Updating from a Repository

```ts
await extensions.installFromRepository("com.example.audio-tools", {
  repositoryId: "official",
  onDownloadProgress: ({ receivedBytes, totalBytes }) => {
    console.log(`Downloading ${receivedBytes}/${totalBytes}`);
  },
  onPermissionChange: async (addedPermissions) => {
    return confirmWithUser(addedPermissions);
  },
});
```

Before promoting anything into active storage, `installFromRepository()` and `installFromUrl()`:

1. Check `release.size <= maxZipSize` before opening the HTTP download.
2. Stream chunks directly to storage with **zero HTTP/TLS dependencies in Rust** and constant RAM usage:
   - **iOS**: `NSURLSession` (`NSURLSessionDataDelegate`) streams chunks to a temp file on disk and validates via `installFromFile()`.
   - **Android**: `java.net.HttpURLConnection` (64 KB buffer via lightweight JNI) streams chunks to a temp file on disk and validates via `installFromFile()`.
   - **Web**: `fetch()` + `ReadableStream` inside the Web Worker streams chunks to **OPFS** (`FileSystemSyncAccessHandle`), with `validateExtensionZipFromReader` supporting random-access `Read + Seek` validation in `rnx-wasm`.
   - When a custom `fetchImpl` is passed or native streaming is unavailable, it automatically falls back to `fetch()` + `installFromBytes()`.
3. Enforce `Content-Length`, live chunk-by-chunk byte ceilings (`REPO_DOWNLOAD_LIMIT_EXCEEDED`, `1505`), and `AbortSignal` cancellation, deleting partial temp files in `finally`.
4. Verify archive SHA-256 against `release.sha256` (`REPO_PACKAGE_HASH_MISMATCH`, `1506`) on the fallback repository path and run full streaming ZIP, manifest, SemVer, and Ed25519 signature validation with atomic upgrade and rollback.

## Installing Directly from a URL

```ts
await extensions.installFromUrl("https://cdn.example.com/extensions/audio-tools-1.2.0.zip", {
  maxZipSize: 50 * 1024 * 1024,
  signal: controller.signal,
  onDownloadProgress: ({ receivedBytes, totalBytes }) => {
    console.log(`Downloading ${receivedBytes}/${totalBytes}`);
  },
});
```

## Hosting `repository.json`

A minimal valid `repository.json` index (schema v1):

```json
{
  "schemaVersion": 1,
  "repository": {
    "id": "official",
    "name": "Official Extensions"
  },
  "extensions": [
    {
      "id": "com.example.audio-tools",
      "name": "Audio Tools",
      "author": "Example Corp",
      "latestVersion": "1.2.0",
      "keywords": ["audio"],
      "releases": [
        {
          "version": "1.2.0",
          "downloadUrl": "https://cdn.example.com/audio-tools-1.2.0.zip",
          "sha256": "<64-char-lowercase-hex>",
          "size": 48120,
          "requiredLibraryVersion": ">=0.1.0",
          "requiredAppVersion": ">=1.0.0",
          "platforms": ["ios", "android", "web"],
          "permissions": ["storage.read"]
        }
      ]
    }
  ]
}
```
