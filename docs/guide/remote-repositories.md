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

Before writing anything to disk or OPFS, `installFromRepository()`:

1. Checks `release.size <= maxZipSize` before opening the HTTP download.
2. Enforces `Content-Length` and live chunk-by-chunk byte ceilings (`REPO_DOWNLOAD_LIMIT_EXCEEDED`, `1505`).
3. Verifies exact archive SHA-256 against `release.sha256` (`REPO_PACKAGE_HASH_MISMATCH`, `1506`).
4. Runs the full streaming ZIP, manifest, SemVer, and Ed25519 signature validator with atomic upgrade and rollback.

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
