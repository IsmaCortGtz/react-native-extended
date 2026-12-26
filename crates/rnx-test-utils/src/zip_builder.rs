//! Deterministic PKZIP 2.0 fixture builder with adversarial header overrides.

use std::io::Write;

use flate2::Compression;
use flate2::write::DeflateEncoder;

/// Fixed MS-DOS modification time (`00:00:00`) for deterministic archive bytes.
const DOS_MOD_TIME: u16 = 0x0000;
/// Fixed MS-DOS modification date (`1980-01-01`) accepted by strict ZIP readers.
const DOS_MOD_DATE: u16 = 0x0021;
/// PKZIP version needed/made-by for DEFLATE on Unix (`host=3, ver=2.0`).
const UNIX_VERSION_MADE_BY: u16 = (3 << 8) | 20;
/// PKZIP version needed to extract.
const VERSION_NEEDED: u16 = 20;
/// General purpose bit flag indicating UTF-8 filenames and comments.
const FLAG_UTF8: u16 = 0x0800;
/// General purpose bit flag indicating encryption.
const FLAG_ENCRYPTED: u16 = 0x0001;
/// Default Unix mode for regular files (`-rw-r--r--`).
const DEFAULT_FILE_UNIX_MODE: u32 = 0o100644;
/// Default Unix mode for symbolic links (`lrwxrwxrwx`).
const SYMLINK_UNIX_MODE: u32 = 0o120777;

/// Compression method recorded in ZIP headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressionMethod {
    /// Stored uncompressed (method `0`).
    Stored,
    /// Raw RFC 1951 DEFLATE (method `8`).
    Deflate,
    /// Arbitrary compression method ID for testing unsupported-method rejections.
    Custom(u16),
}

impl CompressionMethod {
    /// Returns the PKZIP numeric compression method identifier.
    #[must_use]
    pub const fn code(self) -> u16 {
        match self {
            Self::Stored => 0,
            Self::Deflate => 8,
            Self::Custom(id) => id,
        }
    }
}

/// Specification for a single archive entry, supporting adversarial header spoofing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipEntrySpec {
    /// Entry path written to the Local File Header (and Central Directory unless spoofed).
    pub path: String,
    /// Uncompressed entry payload bytes.
    pub data: Vec<u8>,
    /// Compression method used to encode the entry.
    pub method: CompressionMethod,
    /// Optional Unix file mode stored in Central Directory external attributes.
    pub unix_mode: Option<u32>,
    /// Whether to set the PKZIP encrypted bit (`0x0001`).
    pub encrypted_flag: bool,
    /// Optional spoofed `uncompressed_size` written only to the Local File Header.
    pub spoofed_lfh_uncompressed_size: Option<u32>,
    /// Optional spoofed `uncompressed_size` written only to the Central Directory.
    pub spoofed_cd_uncompressed_size: Option<u32>,
    /// Optional spoofed path written only to the Central Directory.
    pub spoofed_cd_path: Option<String>,
    /// Optional spoofed CRC-32 written only to the Central Directory.
    pub spoofed_cd_crc32: Option<u32>,
    /// Optional spoofed compression method written only to the Central Directory.
    pub spoofed_cd_compression: Option<u16>,
}

impl ZipEntrySpec {
    /// Creates an uncompressed (`Stored`) regular-file entry.
    #[must_use]
    pub fn stored(path: impl Into<String>, data: impl Into<Vec<u8>>) -> Self {
        Self {
            path: path.into(),
            data: data.into(),
            method: CompressionMethod::Stored,
            unix_mode: None,
            encrypted_flag: false,
            spoofed_lfh_uncompressed_size: None,
            spoofed_cd_uncompressed_size: None,
            spoofed_cd_path: None,
            spoofed_cd_crc32: None,
            spoofed_cd_compression: None,
        }
    }

    /// Creates a raw-DEFLATE regular-file entry.
    #[must_use]
    pub fn deflated(path: impl Into<String>, data: impl Into<Vec<u8>>) -> Self {
        Self {
            method: CompressionMethod::Deflate,
            ..Self::stored(path, data)
        }
    }

    /// Creates a regular-file entry using the requested compression method.
    #[must_use]
    pub fn with_method(
        path: impl Into<String>,
        data: impl Into<Vec<u8>>,
        method: CompressionMethod,
    ) -> Self {
        Self {
            method,
            ..Self::stored(path, data)
        }
    }

    /// Creates a symbolic link entry (`0o120777`) pointing to `target`.
    #[must_use]
    pub fn symlink(path: impl Into<String>, target: impl Into<String>) -> Self {
        Self::stored(path, target.into().into_bytes()).with_unix_mode(SYMLINK_UNIX_MODE)
    }

    /// Sets the Unix file mode in Central Directory external attributes.
    #[must_use]
    pub const fn with_unix_mode(mut self, mode: u32) -> Self {
        self.unix_mode = Some(mode);
        self
    }

    /// Sets whether the PKZIP encrypted general-purpose bit flag is enabled.
    #[must_use]
    pub const fn with_encrypted_flag(mut self, encrypted: bool) -> Self {
        self.encrypted_flag = encrypted;
        self
    }

    /// Overrides the `uncompressed_size` field in the Local File Header only.
    #[must_use]
    pub const fn with_spoofed_lfh_uncompressed_size(mut self, size: u32) -> Self {
        self.spoofed_lfh_uncompressed_size = Some(size);
        self
    }

    /// Overrides the `uncompressed_size` field in the Central Directory only.
    #[must_use]
    pub const fn with_spoofed_cd_uncompressed_size(mut self, size: u32) -> Self {
        self.spoofed_cd_uncompressed_size = Some(size);
        self
    }

    /// Overrides the entry path in the Central Directory only.
    #[must_use]
    pub fn with_spoofed_cd_path(mut self, path: impl Into<String>) -> Self {
        self.spoofed_cd_path = Some(path.into());
        self
    }

    /// Overrides the CRC-32 checksum in the Central Directory only.
    #[must_use]
    pub const fn with_spoofed_cd_crc32(mut self, crc32: u32) -> Self {
        self.spoofed_cd_crc32 = Some(crc32);
        self
    }

    /// Overrides the compression method ID in the Central Directory only.
    #[must_use]
    pub const fn with_spoofed_cd_compression(mut self, method: u16) -> Self {
        self.spoofed_cd_compression = Some(method);
        self
    }
}

/// Builder that serializes deterministic PKZIP 2.0 archives in memory.
#[derive(Debug, Clone, Default)]
pub struct ZipFixtureBuilder {
    entries: Vec<ZipEntrySpec>,
}

struct CentralDirectoryRecord {
    local_header_offset: u32,
    flags: u16,
    method_code: u16,
    crc32: u32,
    compressed_size: u32,
    uncompressed_size: u32,
    path_bytes: Vec<u8>,
    external_attrs: u32,
}

impl ZipFixtureBuilder {
    /// Creates an empty ZIP fixture builder.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends an entry specification to the archive.
    pub fn add_entry(&mut self, entry: ZipEntrySpec) -> &mut Self {
        self.entries.push(entry);
        self
    }

    /// Convenience helper to append a `Stored` entry.
    pub fn add_stored(&mut self, path: impl Into<String>, data: impl Into<Vec<u8>>) -> &mut Self {
        self.add_entry(ZipEntrySpec::stored(path, data))
    }

    /// Convenience helper to append a raw-`Deflate` entry.
    pub fn add_deflated(&mut self, path: impl Into<String>, data: impl Into<Vec<u8>>) -> &mut Self {
        self.add_entry(ZipEntrySpec::deflated(path, data))
    }

    /// Serializes all configured entries into a deterministic PKZIP 2.0 byte buffer.
    ///
    /// # Panics
    ///
    /// Panics if entry count or byte offsets exceed 32-bit PKZIP non-ZIP64 limits or if
    /// raw DEFLATE encoding fails.
    #[must_use]
    pub fn build(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd_records = Vec::with_capacity(self.entries.len());

        for entry in &self.entries {
            let local_header_offset =
                u32::try_from(out.len()).expect("ZIP fixture offset exceeds u32");
            let crc32 = crc32fast::hash(&entry.data);
            let compressed = encode_payload(&entry.data, entry.method);
            let compressed_size =
                u32::try_from(compressed.len()).expect("compressed entry exceeds u32");
            let actual_uncompressed =
                u32::try_from(entry.data.len()).expect("uncompressed entry exceeds u32");

            let flags = if entry.encrypted_flag {
                FLAG_UTF8 | FLAG_ENCRYPTED
            } else {
                FLAG_UTF8
            };
            let lfh_method = entry.method.code();
            let lfh_uncompressed = entry
                .spoofed_lfh_uncompressed_size
                .unwrap_or(actual_uncompressed);
            let lfh_path = entry.path.as_bytes();
            let lfh_path_len = u16::try_from(lfh_path.len()).expect("LFH path length exceeds u16");

            // Local File Header (30 bytes + path)
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&VERSION_NEEDED.to_le_bytes());
            out.extend_from_slice(&flags.to_le_bytes());
            out.extend_from_slice(&lfh_method.to_le_bytes());
            out.extend_from_slice(&DOS_MOD_TIME.to_le_bytes());
            out.extend_from_slice(&DOS_MOD_DATE.to_le_bytes());
            out.extend_from_slice(&crc32.to_le_bytes());
            out.extend_from_slice(&compressed_size.to_le_bytes());
            out.extend_from_slice(&lfh_uncompressed.to_le_bytes());
            out.extend_from_slice(&lfh_path_len.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // extra field length
            out.extend_from_slice(lfh_path);
            out.extend_from_slice(&compressed);

            let cd_path = entry
                .spoofed_cd_path
                .as_deref()
                .unwrap_or(&entry.path)
                .as_bytes()
                .to_vec();
            let unix_mode = entry.unix_mode.unwrap_or(DEFAULT_FILE_UNIX_MODE);
            cd_records.push(CentralDirectoryRecord {
                local_header_offset,
                flags,
                method_code: entry.spoofed_cd_compression.unwrap_or(lfh_method),
                crc32: entry.spoofed_cd_crc32.unwrap_or(crc32),
                compressed_size,
                uncompressed_size: entry
                    .spoofed_cd_uncompressed_size
                    .unwrap_or(actual_uncompressed),
                path_bytes: cd_path,
                external_attrs: unix_mode << 16,
            });
        }

        let cd_offset = u32::try_from(out.len()).expect("CD offset exceeds u32");
        for record in &cd_records {
            let path_len = u16::try_from(record.path_bytes.len()).expect("CD path exceeds u16");
            // Central Directory File Header (46 bytes + path)
            out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            out.extend_from_slice(&UNIX_VERSION_MADE_BY.to_le_bytes());
            out.extend_from_slice(&VERSION_NEEDED.to_le_bytes());
            out.extend_from_slice(&record.flags.to_le_bytes());
            out.extend_from_slice(&record.method_code.to_le_bytes());
            out.extend_from_slice(&DOS_MOD_TIME.to_le_bytes());
            out.extend_from_slice(&DOS_MOD_DATE.to_le_bytes());
            out.extend_from_slice(&record.crc32.to_le_bytes());
            out.extend_from_slice(&record.compressed_size.to_le_bytes());
            out.extend_from_slice(&record.uncompressed_size.to_le_bytes());
            out.extend_from_slice(&path_len.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // extra field length
            out.extend_from_slice(&0u16.to_le_bytes()); // file comment length
            out.extend_from_slice(&0u16.to_le_bytes()); // disk number start
            out.extend_from_slice(&0u16.to_le_bytes()); // internal file attributes
            out.extend_from_slice(&record.external_attrs.to_le_bytes());
            out.extend_from_slice(&record.local_header_offset.to_le_bytes());
            out.extend_from_slice(&record.path_bytes);
        }

        let cd_size = u32::try_from(out.len()).expect("archive exceeds u32") - cd_offset;
        let entry_count = u16::try_from(cd_records.len()).expect("entry count exceeds u16");

        // End of Central Directory Record (22 bytes)
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // disk number
        out.extend_from_slice(&0u16.to_le_bytes()); // disk with CD start
        out.extend_from_slice(&entry_count.to_le_bytes());
        out.extend_from_slice(&entry_count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // archive comment length

        out
    }
}

fn encode_payload(data: &[u8], method: CompressionMethod) -> Vec<u8> {
    match method {
        CompressionMethod::Stored | CompressionMethod::Custom(_) => data.to_vec(),
        CompressionMethod::Deflate => {
            let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
            encoder
                .write_all(data)
                .expect("writing to in-memory DeflateEncoder cannot fail");
            encoder
                .finish()
                .expect("finishing in-memory DeflateEncoder cannot fail")
        }
    }
}
