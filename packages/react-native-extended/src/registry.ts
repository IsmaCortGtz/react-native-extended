import { compareSemver } from "./semver.js";
import {
  type InstalledExtensionRecord,
  type Manifest,
  RnxError,
  type SignaturePolicy,
} from "./types.js";

/** Minimal storage surface required by `ExtensionRegistry`. */
export interface RegistryStorage {
  get(id: string): Promise<InstalledExtensionRecord | null>;
  list(): Promise<InstalledExtensionRecord[]>;
  setEnabled(id: string, enabled: boolean): Promise<InstalledExtensionRecord>;
  uninstall(id: string): Promise<void>;
}

/** Context passed to `onPermissionChange` when an upgrade introduces new permissions. */
export interface PermissionChangeContext {
  extensionId: string;
  fromVersion: string;
  toVersion: string;
  existingPermissions: string[];
  requestedPermissions: string[];
  addedPermissions: string[];
  removedPermissions: string[];
}

export type PermissionChangeHandler = (
  addedPermissions: string[],
  context: PermissionChangeContext,
) => boolean | Promise<boolean>;

export interface InstallPolicyOptions {
  allowUpgrade?: boolean;
  allowDowngrade?: boolean;
  allowPermissionEscalation?: boolean;
  onPermissionChange?: PermissionChangeHandler;
}

export interface InstallCheckResult {
  existing: InstalledExtensionRecord | null;
  isUpgrade: boolean;
  addedPermissions: string[];
  removedPermissions: string[];
}

function sortStrings(values: Iterable<string>): string[] {
  const out: string[] = [];
  for (const item of values) {
    let idx = out.length;
    while (idx > 0 && out[idx - 1]! > item) {
      idx -= 1;
    }
    out.splice(idx, 0, item);
  }
  return out;
}

/** Returns the sorted, deduplicated union of root and per-function permissions in `manifest`. */
export function collectManifestPermissions(manifest: Manifest): string[] {
  const perms = new Set<string>(manifest.permissions);
  for (const fn of manifest.functions) {
    if (fn.permissions) {
      for (const perm of fn.permissions) {
        perms.add(perm);
      }
    }
  }
  return sortStrings(perms);
}

/** Computes added and removed permissions between an installed and candidate manifest. */
export function diffPermissions(
  existingManifest: Manifest,
  candidateManifest: Manifest,
): {
  existingPermissions: string[];
  requestedPermissions: string[];
  addedPermissions: string[];
  removedPermissions: string[];
} {
  const existingPermissions = collectManifestPermissions(existingManifest);
  const requestedPermissions = collectManifestPermissions(candidateManifest);
  const existingSet = new Set(existingPermissions);
  const requestedSet = new Set(requestedPermissions);
  const addedPermissions = requestedPermissions.filter((perm) => !existingSet.has(perm));
  const removedPermissions = existingPermissions.filter((perm) => !requestedSet.has(perm));
  return {
    existingPermissions,
    requestedPermissions,
    addedPermissions,
    removedPermissions,
  };
}

/**
 * Resolves the effective `SignaturePolicy` for an extension, injecting any stored TOFU key
 * fingerprint when the host uses `{ policy: "tofu" }` with `pinnedFingerprint` omitted or `null`.
 */
export function resolveTofuPolicy(
  policy: SignaturePolicy,
  existing: InstalledExtensionRecord | null,
): SignaturePolicy {
  if (policy.policy !== "tofu") {
    return policy;
  }
  if (policy.pinnedFingerprint !== undefined && policy.pinnedFingerprint !== null) {
    return policy;
  }
  return {
    policy: "tofu",
    pinnedFingerprint: existing?.tofuFingerprint ?? null,
  };
}

/**
 * Tracks installed extensions by `id` and enforces duplicate detection, anti-downgrade rules,
 * permission escalation checks, and enable/disable/uninstall lifecycle transitions.
 */
export class ExtensionRegistry {
  private readonly storage: RegistryStorage;

  constructor(storage: RegistryStorage) {
    this.storage = storage;
  }

  get(id: string): Promise<InstalledExtensionRecord | null> {
    return this.storage.get(id);
  }

  list(): Promise<InstalledExtensionRecord[]> {
    return this.storage.list();
  }

  async has(id: string): Promise<boolean> {
    return (await this.storage.get(id)) !== null;
  }

  enable(id: string): Promise<InstalledExtensionRecord> {
    return this.storage.setEnabled(id, true);
  }

  disable(id: string): Promise<InstalledExtensionRecord> {
    return this.storage.setEnabled(id, false);
  }

  setEnabled(id: string, enabled: boolean): Promise<InstalledExtensionRecord> {
    return this.storage.setEnabled(id, enabled);
  }

  uninstall(id: string): Promise<void> {
    return this.storage.uninstall(id);
  }

  /**
   * Validates whether `candidateManifest` is permitted to install or upgrade over any existing
   * record for `candidateManifest.id`.
   */
  async assertInstallAllowed(
    candidateManifest: Manifest,
    options: InstallPolicyOptions = {},
  ): Promise<InstallCheckResult> {
    const existing = await this.storage.get(candidateManifest.id);
    if (!existing) {
      return {
        existing: null,
        isUpgrade: false,
        addedPermissions: collectManifestPermissions(candidateManifest),
        removedPermissions: [],
      };
    }

    if (!options.allowUpgrade) {
      throw RnxError.create(
        "EXTENSION_ALREADY_INSTALLED",
        1402,
        "lifecycle",
        `Extension '${candidateManifest.id}' is already installed (version ${existing.version})`,
        {
          extensionId: candidateManifest.id,
          installedVersion: existing.version,
        },
      );
    }

    if (!options.allowDowngrade && compareSemver(candidateManifest.version, existing.version) < 0) {
      throw RnxError.create(
        "EXTENSION_DOWNGRADE_REJECTED",
        1405,
        "lifecycle",
        `Cannot downgrade '${candidateManifest.id}' from ${existing.version} to ${candidateManifest.version}`,
        {
          extensionId: candidateManifest.id,
          installedVersion: existing.version,
          candidateVersion: candidateManifest.version,
        },
      );
    }

    const diff = diffPermissions(existing.manifest, candidateManifest);
    if (diff.addedPermissions.length > 0 && !options.allowPermissionEscalation) {
      const context: PermissionChangeContext = {
        extensionId: candidateManifest.id,
        fromVersion: existing.version,
        toVersion: candidateManifest.version,
        ...diff,
      };
      let approved = false;
      if (options.onPermissionChange) {
        try {
          approved = await options.onPermissionChange(diff.addedPermissions, context);
        } catch (err) {
          throw RnxError.create(
            "EXTENSION_PERMISSION_UPGRADE_REJECTED",
            1406,
            "lifecycle",
            `Permission upgrade handler rejected new permissions for '${candidateManifest.id}': ${err instanceof Error ? err.message : String(err)}`,
            {
              extensionId: candidateManifest.id,
              addedPermissions: diff.addedPermissions,
            },
          );
        }
      }
      if (!approved) {
        throw RnxError.create(
          "EXTENSION_PERMISSION_UPGRADE_REJECTED",
          1406,
          "lifecycle",
          `Upgrade of '${candidateManifest.id}' rejected because new permissions were not approved: ${diff.addedPermissions.join(", ")}`,
          {
            extensionId: candidateManifest.id,
            addedPermissions: diff.addedPermissions,
          },
        );
      }
    }

    return {
      existing,
      isUpgrade: true,
      addedPermissions: diff.addedPermissions,
      removedPermissions: diff.removedPermissions,
    };
  }
}
