import { RnxError } from "./types.ts";

export interface ParsedSemver {
  major: number;
  minor: number;
  patch: number;
  prerelease: Array<number | string>;
  build: string[];
  raw: string;
}

const SEMVER_RE =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-((?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*)(?:\.(?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*))*))?(?:\+([0-9a-zA-Z-]+(?:\.[0-9a-zA-Z-]+)*))?$/;

const NUMERIC_ID_RE = /^(0|[1-9]\d*)$/;

/** Parses a strict SemVer 2.0.0 version string, returning `null` if invalid. */
export function parseSemver(input: string): ParsedSemver | null {
  const match = SEMVER_RE.exec(input.trim());
  if (!match) {
    return null;
  }
  const major = Number(match[1]);
  const minor = Number(match[2]);
  const patch = Number(match[3]);
  if (
    !Number.isSafeInteger(major) ||
    !Number.isSafeInteger(minor) ||
    !Number.isSafeInteger(patch)
  ) {
    return null;
  }
  const prerelease = match[4]
    ? match[4].split(".").map((id) => (NUMERIC_ID_RE.test(id) ? Number(id) : id))
    : [];
  const build = match[5] ? match[5].split(".") : [];
  return { major, minor, patch, prerelease, build, raw: input.trim() };
}

function requireSemver(input: string, field: string): ParsedSemver {
  const parsed = parseSemver(input);
  if (!parsed) {
    throw RnxError.create("CONFIG_INVALID", 1601, "config", `Invalid SemVer '${input}'`, {
      field,
      reason: `invalid SemVer '${input}'`,
    });
  }
  return parsed;
}

function compareParsed(a: ParsedSemver, b: ParsedSemver): number {
  if (a.major !== b.major) {
    return a.major < b.major ? -1 : 1;
  }
  if (a.minor !== b.minor) {
    return a.minor < b.minor ? -1 : 1;
  }
  if (a.patch !== b.patch) {
    return a.patch < b.patch ? -1 : 1;
  }
  if (a.prerelease.length === 0 && b.prerelease.length === 0) {
    return 0;
  }
  if (a.prerelease.length === 0) {
    return 1;
  }
  if (b.prerelease.length === 0) {
    return -1;
  }
  const count = Math.min(a.prerelease.length, b.prerelease.length);
  for (let i = 0; i < count; i += 1) {
    const left = a.prerelease[i]!;
    const right = b.prerelease[i]!;
    if (left === right) {
      continue;
    }
    const leftNum = typeof left === "number";
    const rightNum = typeof right === "number";
    if (leftNum && rightNum) {
      return left < right ? -1 : 1;
    }
    if (leftNum !== rightNum) {
      return leftNum ? -1 : 1;
    }
    return String(left) < String(right) ? -1 : 1;
  }
  if (a.prerelease.length === b.prerelease.length) {
    return 0;
  }
  return a.prerelease.length < b.prerelease.length ? -1 : 1;
}

/**
 * Compares two strict SemVer 2.0.0 strings returning `-1`, `0`, or `1`.
 * Throws `CONFIG_INVALID` if either argument is not valid SemVer.
 */
export function compareSemver(a: string, b: string): number {
  return compareParsed(requireSemver(a, "versionA"), requireSemver(b, "versionB"));
}

function makeVersion(major: number, minor: number, patch: number): ParsedSemver {
  return {
    major,
    minor,
    patch,
    prerelease: [],
    build: [],
    raw: `${major}.${minor}.${patch}`,
  };
}

function parsePart(part: string | undefined): number | null | "invalid" {
  if (part === undefined || part === "*" || part.toLowerCase() === "x") {
    return null;
  }
  if (!NUMERIC_ID_RE.test(part)) {
    return "invalid";
  }
  const n = Number(part);
  return Number.isSafeInteger(n) ? n : "invalid";
}

function parsePartialVersion(raw: string): {
  major: number | null;
  minor: number | null;
  patch: number | null;
  prerelease: Array<number | string>;
} | null {
  const cleaned = raw.trim().replace(/^v/i, "");
  if (cleaned === "" || cleaned === "*" || cleaned.toLowerCase() === "x") {
    return { major: null, minor: null, patch: null, prerelease: [] };
  }
  const plusIdx = cleaned.indexOf("+");
  const withoutBuild = plusIdx === -1 ? cleaned : cleaned.slice(0, plusIdx);
  const dashIdx = withoutBuild.indexOf("-");
  const core = dashIdx === -1 ? withoutBuild : withoutBuild.slice(0, dashIdx);
  const preRaw = dashIdx === -1 ? "" : withoutBuild.slice(dashIdx + 1);

  const parts = core.split(".");
  if (parts.length > 3) {
    return null;
  }
  const major = parsePart(parts[0]);
  const minor = parsePart(parts[1]);
  const patch = parsePart(parts[2]);
  if (major === "invalid" || minor === "invalid" || patch === "invalid") {
    return null;
  }
  const prerelease = preRaw
    ? preRaw.split(".").map((id) => (NUMERIC_ID_RE.test(id) ? Number(id) : id))
    : [];
  return { major, minor, patch, prerelease };
}

function matchComparator(ver: ParsedSemver, token: string): boolean {
  const t = token.trim();
  if (!t || t === "*" || t.toLowerCase() === "x") {
    return true;
  }

  let op = "";
  let rest = t;
  for (const candidate of [">=", "<=", ">", "<", "=", "^", "~"]) {
    if (t.startsWith(candidate)) {
      op = candidate;
      rest = t.slice(candidate.length).trim();
      break;
    }
  }

  const partial = parsePartialVersion(rest);
  if (!partial) {
    return false;
  }
  if (partial.major === null) {
    return true;
  }

  const low = {
    major: partial.major,
    minor: partial.minor ?? 0,
    patch: partial.patch ?? 0,
    prerelease: partial.prerelease,
    build: [],
    raw: rest,
  };

  if (op === "^") {
    if (compareParsed(ver, low) < 0) {
      return false;
    }
    let upper: ParsedSemver;
    if (low.major > 0) {
      upper = makeVersion(low.major + 1, 0, 0);
    } else if (partial.minor !== null && low.minor > 0) {
      upper = makeVersion(0, low.minor + 1, 0);
    } else if (partial.patch !== null) {
      upper = makeVersion(0, 0, low.patch + 1);
    } else if (partial.minor !== null) {
      upper = makeVersion(0, 1, 0);
    } else {
      upper = makeVersion(1, 0, 0);
    }
    return compareParsed(ver, upper) < 0;
  }

  if (op === "~") {
    if (compareParsed(ver, low) < 0) {
      return false;
    }
    const upper =
      partial.minor === null
        ? makeVersion(low.major + 1, 0, 0)
        : makeVersion(low.major, low.minor + 1, 0);
    return compareParsed(ver, upper) < 0;
  }

  if (op === ">=") {
    return compareParsed(ver, low) >= 0;
  }
  if (op === ">") {
    if (partial.minor === null) {
      return compareParsed(ver, makeVersion(low.major + 1, 0, 0)) >= 0;
    }
    if (partial.patch === null) {
      return compareParsed(ver, makeVersion(low.major, low.minor + 1, 0)) >= 0;
    }
    return compareParsed(ver, low) > 0;
  }
  if (op === "<=") {
    if (partial.minor === null) {
      return compareParsed(ver, makeVersion(low.major + 1, 0, 0)) < 0;
    }
    if (partial.patch === null) {
      return compareParsed(ver, makeVersion(low.major, low.minor + 1, 0)) < 0;
    }
    return compareParsed(ver, low) <= 0;
  }
  if (op === "<") {
    return compareParsed(ver, low) < 0;
  }

  // Exact match ("" or "=") supporting wildcard minor/patch (e.g. "1.2", "1.*").
  if (partial.minor === null) {
    return ver.major === low.major && ver.prerelease.length === 0;
  }
  if (partial.patch === null) {
    return ver.major === low.major && ver.minor === low.minor && ver.prerelease.length === 0;
  }
  return compareParsed(ver, low) === 0;
}

/**
 * Checks whether a strict SemVer 2.0.0 `version` satisfies a range expression supporting
 * `||`, comma/whitespace AND comparators, `*`/`x`, `=`, `>`, `>=`, `<`, `<=`, `^`, and `~`.
 */
export function satisfiesSemverRange(version: string, range: string): boolean {
  const parsed = parseSemver(version);
  if (!parsed) {
    return false;
  }
  const trimmed = range.trim();
  if (!trimmed) {
    return false;
  }

  const orGroups = trimmed.split("||");
  for (const group of orGroups) {
    const normalized = group
      .trim()
      .replaceAll(",", " ")
      .replaceAll(/([<>^~=]+)\s+/g, "$1");
    if (!normalized) {
      continue;
    }
    const tokens = normalized.split(/\s+/).filter(Boolean);
    if (tokens.length > 0 && tokens.every((token) => matchComparator(parsed, token))) {
      return true;
    }
  }
  return false;
}
