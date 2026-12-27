import {
  initExtension,
  keygenCommand,
  packExtension,
  signArchive,
  verifyArchive,
} from "./commands.js";
import type { ExtensionTemplate } from "./templates.js";
import type { VerifySignaturePolicy } from "./commands.js";

export const CLI_VERSION = "0.2.1";

function parseFlags(args: string[]): { positional: string[]; flags: Map<string, string[]> } {
  const positional: string[] = [];
  const flags = new Map<string, string[]>();
  for (let i = 0; i < args.length; i += 1) {
    const token = args[i]!;
    if (!token.startsWith("--")) {
      positional.push(token);
      continue;
    }
    const eq = token.indexOf("=");
    if (eq !== -1) {
      const key = token.slice(2, eq);
      const val = token.slice(eq + 1);
      const prev = flags.get(key) ?? [];
      prev.push(val);
      flags.set(key, prev);
      continue;
    }
    const key = token.slice(2);
    const next = args[i + 1];
    if (next !== undefined && !next.startsWith("--")) {
      const prev = flags.get(key) ?? [];
      prev.push(next);
      flags.set(key, prev);
      i += 1;
    } else {
      const prev = flags.get(key) ?? [];
      prev.push("true");
      flags.set(key, prev);
    }
  }
  return { positional, flags };
}

function getFlag(flags: Map<string, string[]>, key: string): string | undefined {
  return flags.get(key)?.at(-1);
}

function printHelp(write: (text: string) => void): void {
  write(`react-native-extended CLI v${CLI_VERSION}

Usage:
  rnx init <dir> --id <id> [--template rust|assemblyscript] [--name <name>] [--version <ver>] [--author <author>] [--force]
  rnx keygen --out <key.json> [--force]
  rnx pack --dir <projectDir> --out <ext.zip> [--key <key.json>]
  rnx sign --zip <ext.zip> --key <key.json> [--out <signed.zip>]
  rnx verify --zip <ext.zip> --app-version <ver> [--lib-version <ver>] [--policy none|optional|pinned|tofu] [--trusted-key <b64>] [--pinned-fingerprint <hex>]
`);
}

/** Runs the CLI returning a process exit code (`0` on success). */
export async function runCli(
  argv: string[],
  io: { stdout?: (s: string) => void; stderr?: (s: string) => void } = {},
): Promise<number> {
  const stdout = io.stdout ?? ((s: string) => process.stdout.write(s));
  const stderr = io.stderr ?? ((s: string) => process.stderr.write(s));
  const [command, ...rest] = argv;

  if (!command || command === "--help" || command === "-h") {
    printHelp(stdout);
    return 0;
  }
  if (command === "--version" || command === "-v") {
    stdout(`${CLI_VERSION}\n`);
    return 0;
  }

  const { positional, flags } = parseFlags(rest);
  try {
    if (command === "init") {
      const dir = getFlag(flags, "dir") ?? positional[0];
      const id = getFlag(flags, "id");
      if (!dir || !id) {
        throw new Error("init requires <dir> and --id <extensionId>");
      }
      const template = (getFlag(flags, "template") ?? "rust") as ExtensionTemplate;
      const result = initExtension({
        dir,
        id,
        template,
        name: getFlag(flags, "name") ?? id,
        version: getFlag(flags, "version") ?? "0.1.0",
        author: getFlag(flags, "author") ?? "Extension Author",
        force: flags.has("force"),
      });
      stdout(`Initialized ${template} extension (${result.filesCreated.length} files) in ${dir}\n`);
      return 0;
    }

    if (command === "keygen") {
      const outPath = getFlag(flags, "out") ?? positional[0];
      if (!outPath) {
        throw new Error("keygen requires --out <key.json>");
      }
      const key = keygenCommand({ outPath, force: flags.has("force") });
      stdout(
        `Generated Ed25519 key pair at ${outPath}\npublicKey=${key.publicKey}\nfingerprint=${key.fingerprint}\n`,
      );
      return 0;
    }

    if (command === "pack") {
      const dir = getFlag(flags, "dir") ?? positional[0] ?? ".";
      const outPath = getFlag(flags, "out");
      if (!outPath) {
        throw new Error("pack requires --out <extension.zip>");
      }
      const res = packExtension({ dir, outPath, keyPath: getFlag(flags, "key") });
      stdout(
        `Packed ${res.outPath} (${res.size} bytes, sha256=${res.sha256}, signed=${res.signed})\n`,
      );
      return 0;
    }

    if (command === "sign") {
      const zipPath = getFlag(flags, "zip") ?? positional[0];
      const keyPath = getFlag(flags, "key");
      if (!zipPath || !keyPath) {
        throw new Error("sign requires --zip <extension.zip> and --key <key.json>");
      }
      const res = signArchive({ zipPath, outPath: getFlag(flags, "out"), keyPath });
      stdout(`Signed ${res.outPath} (fingerprint=${res.fingerprint})\n`);
      return 0;
    }

    if (command === "verify") {
      const zipPath = getFlag(flags, "zip") ?? positional[0];
      const appVersion = getFlag(flags, "app-version");
      if (!zipPath || !appVersion) {
        throw new Error("verify requires --zip <extension.zip> and --app-version <ver>");
      }
      const policy = (getFlag(flags, "policy") ?? "none") as VerifySignaturePolicy;
      const summary = verifyArchive({
        zipPath,
        appVersion,
        libVersion: getFlag(flags, "lib-version"),
        policy,
        trustedPublicKeys: flags.get("trusted-key"),
        pinnedFingerprint: getFlag(flags, "pinned-fingerprint"),
      });
      stdout(
        `Verified ${summary.id}@${summary.version} (signature=${summary.signatureStatus}, assets=${summary.assets}, functions=${summary.functions})\n`,
      );
      return 0;
    }

    throw new Error(`Unknown command '${command}'`);
  } catch (err) {
    stderr(`${err instanceof Error ? err.message : String(err)}\n`);
    return 1;
  }
}
