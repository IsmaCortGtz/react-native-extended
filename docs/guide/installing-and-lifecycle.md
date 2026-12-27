# Installing & Lifecycle

`ExtensionManager` enforces safe installation, atomic upgrades, anti-downgrade protection, and permission-change approvals across every platform.

## Installing an Extension

### On iOS & Android (`installFromFile`)

Stream directly from disk without loading the `.zip` into JavaScript memory:

```ts
const installed = await extensions.installFromFile("file:///path/to/plugin.zip", {
  onManifest: (manifest, signature, abort) => {
    console.log(`${manifest.id}@${manifest.version} (${signature.status})`);
    if (manifest.author === "Blocked Author") {
      abort();
    }
  },
  onProgress: ({ processedEntries, totalEntries, totalBytes }) => {
    console.log(`Entries: ${processedEntries}/${totalEntries}, bytes: ${totalBytes}`);
  },
  onSuspicious: (warning, abort) => {
    if (warning.severity === "high") {
      abort();
    }
  },
});
```

### On Web (`installFromBytes`)

Pass a `Uint8Array` (for example from a `<input type="file">` picker or download):

```ts
const fileBytes = new Uint8Array(await file.arrayBuffer());
const installed = await extensions.installFromBytes(fileBytes, {
  onProgress: ({ processedEntries, totalBytes }) => {
    console.log(`${processedEntries} files (${totalBytes} bytes)`);
  },
});
```

Calling `abort()` from any callback stops streaming decompression immediately, throws `OPERATION_ABORTED` (`1401`), and removes all temporary staging files.

## Duplicate Detection & Atomic Upgrades

Installing an `id` that already exists fails with `EXTENSION_ALREADY_INSTALLED` (`1402`) unless you explicitly upgrade:

```ts
const updated = await extensions.upgradeFromFile("file:///path/to/plugin-v2.zip", {
  onPermissionChange: async (addedPermissions, context) => {
    return new Promise((resolve) => {
      Alert.alert(
        "New Permissions Requested",
        `${context.extensionId} (${context.fromVersion} -> ${context.toVersion}) asks for:\n${addedPermissions.join(", ")}`,
        [
          { text: "Cancel", style: "cancel", onPress: () => resolve(false) },
          { text: "Allow", onPress: () => resolve(true) },
        ],
      );
    });
  },
});
```

During any upgrade:

1. The candidate archive is validated in an isolated staging phase.
2. Anti-downgrade rejects lower SemVer versions with `EXTENSION_DOWNGRADE_REJECTED` (`1405`) unless `{ allowDowngrade: true }` is passed.
3. Newly requested permissions require approval via `onPermissionChange`; omitting the handler or returning `false` throws `EXTENSION_PERMISSION_UPGRADE_REJECTED` (`1406`).
4. Under `signaturePolicy: "tofu"`, the signer key fingerprint must match the key pinned on first install (`SIGNATURE_KEY_MISMATCH`, `1205`).
5. Only after every check passes does the new slot replace the active record. On any error, the previous version remains installed and runnable.

## Enable, Disable, and Uninstall

```ts
// Temporarily disable execution without deleting files
await extensions.disable("com.example.demo");

// Calls now fail with EXTENSION_DISABLED (1404)
await extensions.enable("com.example.demo");

// Remove registry entry, evict compiled module cache, and delete sandbox/OPFS files
await extensions.uninstall("com.example.demo");
```

Inspect installed extensions at any time:

```ts
const single = await extensions.getExtension("com.example.demo");
const all = await extensions.listExtensions();
```
