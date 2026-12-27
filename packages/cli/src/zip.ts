import zlib from "node:zlib";

export interface ZipFileEntry {
  path: string;
  data: Uint8Array;
  store?: boolean;
}

const LFH_SIG = 0x04034b50;
const CD_SIG = 0x02014b50;
const EOCD_SIG = 0x06054b50;
const FIXED_TIME = 0;
const FIXED_DATE = 0x5421;
const UNIX_REGULAR_FILE_ATTR = (0o100644 << 16) >>> 0;

/** Validates a relative POSIX archive path against Zip Slip and control characters. */
export function validateArchivePath(rawPath: string): string {
  if (!rawPath || rawPath.length > 256) {
    throw new Error(`Invalid archive path length: '${rawPath}'`);
  }
  if (rawPath.startsWith("/") || rawPath.includes("\\") || rawPath.includes("\0")) {
    throw new Error(`Rejected unsafe archive path: '${rawPath}'`);
  }
  const segments = rawPath.split("/");
  for (const seg of segments) {
    if (!seg || seg === "." || seg === "..") {
      throw new Error(`Rejected invalid archive path segment in '${rawPath}'`);
    }
  }
  return rawPath;
}

function compareAscii(a: string, b: string): number {
  if (a < b) {
    return -1;
  }
  if (a > b) {
    return 1;
  }
  return 0;
}

function sortEntries(entries: ZipFileEntry[]): ZipFileEntry[] {
  const out: ZipFileEntry[] = [];
  for (const entry of entries) {
    let idx = out.length;
    while (idx > 0 && compareAscii(out[idx - 1]!.path, entry.path) > 0) {
      idx -= 1;
    }
    out.splice(idx, 0, entry);
  }
  return out;
}

/** Builds a deterministic PKZIP 2.0 archive from validated relative POSIX entries. */
export function buildDeterministicZip(entries: ZipFileEntry[]): Uint8Array {
  const seen = new Set<string>();
  const normalized: ZipFileEntry[] = [];
  for (const entry of entries) {
    const path = validateArchivePath(entry.path);
    const key = path.toLowerCase();
    if (seen.has(key)) {
      throw new Error(`Duplicate archive entry: '${path}'`);
    }
    seen.add(key);
    normalized.push({ path, data: entry.data, store: entry.store });
  }

  const ordered = sortEntries(normalized);
  const localParts: Buffer[] = [];
  const centralParts: Buffer[] = [];
  let offset = 0;

  for (const entry of ordered) {
    const nameBytes = Buffer.from(entry.path, "utf8");
    const raw = Buffer.from(entry.data);
    const crc = zlib.crc32(raw) >>> 0;
    const deflated = entry.store ? raw : zlib.deflateRawSync(raw, { level: 9 });
    const useStore = entry.store || deflated.byteLength >= raw.byteLength;
    const method = useStore ? 0 : 8;
    const body = useStore ? raw : deflated;

    const lfh = Buffer.alloc(30);
    lfh.writeUInt32LE(LFH_SIG, 0);
    lfh.writeUInt16LE(20, 4);
    lfh.writeUInt16LE(0, 6);
    lfh.writeUInt16LE(method, 8);
    lfh.writeUInt16LE(FIXED_TIME, 10);
    lfh.writeUInt16LE(FIXED_DATE, 12);
    lfh.writeUInt32LE(crc, 14);
    lfh.writeUInt32LE(body.byteLength, 18);
    lfh.writeUInt32LE(raw.byteLength, 22);
    lfh.writeUInt16LE(nameBytes.byteLength, 26);
    lfh.writeUInt16LE(0, 28);

    const cd = Buffer.alloc(46);
    cd.writeUInt32LE(CD_SIG, 0);
    cd.writeUInt16LE(0x0314, 4);
    cd.writeUInt16LE(20, 6);
    cd.writeUInt16LE(0, 8);
    cd.writeUInt16LE(method, 10);
    cd.writeUInt16LE(FIXED_TIME, 12);
    cd.writeUInt16LE(FIXED_DATE, 14);
    cd.writeUInt32LE(crc, 16);
    cd.writeUInt32LE(body.byteLength, 20);
    cd.writeUInt32LE(raw.byteLength, 24);
    cd.writeUInt16LE(nameBytes.byteLength, 28);
    cd.writeUInt16LE(0, 30);
    cd.writeUInt16LE(0, 32);
    cd.writeUInt16LE(0, 34);
    cd.writeUInt16LE(0, 36);
    cd.writeUInt32LE(UNIX_REGULAR_FILE_ATTR, 38);
    cd.writeUInt32LE(offset, 42);

    localParts.push(lfh, nameBytes, body);
    centralParts.push(cd, nameBytes);
    offset += lfh.byteLength + nameBytes.byteLength + body.byteLength;
  }

  const cdBuf = Buffer.concat(centralParts);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(EOCD_SIG, 0);
  eocd.writeUInt16LE(0, 4);
  eocd.writeUInt16LE(0, 6);
  eocd.writeUInt16LE(ordered.length, 8);
  eocd.writeUInt16LE(ordered.length, 10);
  eocd.writeUInt32LE(cdBuf.byteLength, 12);
  eocd.writeUInt32LE(offset, 16);
  eocd.writeUInt16LE(0, 20);

  return new Uint8Array(Buffer.concat([...localParts, cdBuf, eocd]));
}

/** Reads and validates a PKZIP 2.0 archive into a map of POSIX paths -> raw file bytes. */
export function readAndValidateZip(bytes: Uint8Array): Map<string, Uint8Array> {
  const buf = Buffer.from(bytes);
  if (buf.byteLength < 22) {
    throw new Error("Invalid ZIP archive: shorter than 22 bytes");
  }

  const minOffset = Math.max(0, buf.byteLength - 65_557);
  let eocdOffset = -1;
  for (let i = buf.byteLength - 22; i >= minOffset; i -= 1) {
    if (buf.readUInt32LE(i) === EOCD_SIG) {
      eocdOffset = i;
      break;
    }
  }
  if (eocdOffset === -1) {
    throw new Error("Invalid ZIP archive: missing End of Central Directory");
  }

  const totalEntries = buf.readUInt16LE(eocdOffset + 10);
  const cdSize = buf.readUInt32LE(eocdOffset + 12);
  const cdOffset = buf.readUInt32LE(eocdOffset + 16);
  if (cdOffset + cdSize > eocdOffset) {
    throw new Error("Invalid ZIP archive: Central Directory out of bounds");
  }

  const files = new Map<string, Uint8Array>();
  const seenLower = new Set<string>();
  let cursor = cdOffset;

  for (let idx = 0; idx < totalEntries; idx += 1) {
    if (cursor + 46 > buf.byteLength || buf.readUInt32LE(cursor) !== CD_SIG) {
      throw new Error("Invalid ZIP archive: malformed Central Directory entry");
    }
    const flags = buf.readUInt16LE(cursor + 8);
    if ((flags & 1) !== 0) {
      throw new Error("Encrypted ZIP entries are not allowed");
    }
    const method = buf.readUInt16LE(cursor + 10);
    if (method !== 0 && method !== 8) {
      throw new Error(`Unsupported ZIP compression method: ${method}`);
    }
    const cdCrc = buf.readUInt32LE(cursor + 16);
    const cdCompSize = buf.readUInt32LE(cursor + 20);
    const cdUncompSize = buf.readUInt32LE(cursor + 24);
    const nameLen = buf.readUInt16LE(cursor + 28);
    const extraLen = buf.readUInt16LE(cursor + 30);
    const commentLen = buf.readUInt16LE(cursor + 32);
    const extAttr = buf.readUInt32LE(cursor + 38);
    const lfhOffset = buf.readUInt32LE(cursor + 42);

    const unixType = (extAttr >>> 16) & 0o170000;
    if (unixType === 0o120000) {
      throw new Error("Symbolic link entries are rejected");
    }

    const name = buf.subarray(cursor + 46, cursor + 46 + nameLen).toString("utf8");
    cursor += 46 + nameLen + extraLen + commentLen;
    if (name.endsWith("/")) {
      continue;
    }

    validateArchivePath(name);
    const lower = name.toLowerCase();
    if (seenLower.has(lower)) {
      throw new Error(`Duplicate archive entry '${name}'`);
    }
    seenLower.add(lower);

    if (lfhOffset + 30 > buf.byteLength || buf.readUInt32LE(lfhOffset) !== LFH_SIG) {
      throw new Error(`Missing Local File Header for '${name}'`);
    }
    const lfhFlags = buf.readUInt16LE(lfhOffset + 6);
    const lfhMethod = buf.readUInt16LE(lfhOffset + 8);
    const lfhCrc = buf.readUInt32LE(lfhOffset + 14);
    const lfhCompSize = buf.readUInt32LE(lfhOffset + 18);
    const lfhUncompSize = buf.readUInt32LE(lfhOffset + 22);
    const lfhNameLen = buf.readUInt16LE(lfhOffset + 26);
    const lfhExtraLen = buf.readUInt16LE(lfhOffset + 28);
    const lfhName = buf.subarray(lfhOffset + 30, lfhOffset + 30 + lfhNameLen).toString("utf8");

    if (
      lfhFlags !== flags ||
      lfhMethod !== method ||
      lfhCrc !== cdCrc ||
      lfhCompSize !== cdCompSize ||
      lfhUncompSize !== cdUncompSize ||
      lfhName !== name
    ) {
      throw new Error(`Header discrepancy between LFH and CD for '${name}'`);
    }

    const dataStart = lfhOffset + 30 + lfhNameLen + lfhExtraLen;
    const dataEnd = dataStart + cdCompSize;
    if (dataEnd > cdOffset) {
      throw new Error(`Entry data out of bounds for '${name}'`);
    }
    const compressed = buf.subarray(dataStart, dataEnd);
    const raw = method === 0 ? compressed : zlib.inflateRawSync(compressed);
    if (raw.byteLength !== cdUncompSize) {
      throw new Error(`Size mismatch for '${name}'`);
    }
    if (zlib.crc32(raw) >>> 0 !== cdCrc) {
      throw new Error(`CRC-32 mismatch for '${name}'`);
    }
    files.set(name, new Uint8Array(raw));
  }

  return files;
}
