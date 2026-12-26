//! Secure streaming PKZIP 2.0 reader with structural defenses and live anti-zip-bomb checks.

use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom, Write};

use crc32fast::Hasher as Crc32Hasher;
use flate2::read::DeflateDecoder;
use sha2::{Digest, Sha256};

use crate::config::ValidationLimits;
use crate::error::{ErrorCode, RnxError};
use crate::manifest::validate_archive_path;

/// Fixed streaming buffer size (16 KiB) used for bounded-memory decompression.
pub const STREAM_CHUNK_SIZE: usize = 16 * 1024;

const EOCD_SIGNATURE: u32 = 0x0605_4b50;
const CD_SIGNATURE: u32 = 0x0201_4b50;
const LFH_SIGNATURE: u32 = 0x0403_4b50;
const EOCD_MIN_LEN: u64 = 22;
const EOCD_MAX_COMMENT_LEN: u64 = 65_535;
const CD_FIXED_LEN: usize = 46;
const LFH_FIXED_LEN: usize = 30;
const FLAG_ENCRYPTED: u16 = 0x0001;
const FLAG_DATA_DESCRIPTOR: u16 = 0x0008;
const HOST_UNIX: u16 = 3;
const UNIX_FILE_TYPE_MASK: u32 = 0o170000;
const UNIX_TYPE_DIR: u32 = 0o040000;
const UNIX_TYPE_SYMLINK: u32 = 0o120000;
const UNIX_TYPE_FIFO: u32 = 0o010000;
const UNIX_TYPE_CHAR: u32 = 0o020000;
const UNIX_TYPE_BLOCK: u32 = 0o060000;
const UNIX_TYPE_SOCKET: u32 = 0o140000;

/// Allowed PKZIP compression methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressionMethod {
    /// Uncompressed (`Stored`, method `0`).
    Stored,
    /// Raw RFC 1951 `Deflate` (method `8`).
    Deflate,
}

impl CompressionMethod {
    fn from_code(code: u16, path: &str) -> Result<Self, RnxError> {
        match code {
            0 => Ok(Self::Stored),
            8 => Ok(Self::Deflate),
            other => Err(RnxError::new(
                ErrorCode::ZipUnsupportedCompression,
                format!("Unsupported compression method {other} for entry '{path}'"),
            )
            .with_detail("path", path)
            .with_detail("method", other)),
        }
    }

    const fn code(self) -> u16 {
        match self {
            Self::Stored => 0,
            Self::Deflate => 8,
        }
    }
}

/// Validated metadata for a single ZIP archive entry parsed from Central Directory and LFH.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipEntryInfo {
    /// Normalized relative POSIX path (trailing `/` stripped for directory entries).
    pub path: String,
    /// `true` if the entry represents a directory.
    pub is_dir: bool,
    /// Compression method (`Stored` or `Deflate`).
    pub method: CompressionMethod,
    /// General-purpose bit flags.
    pub flags: u16,
    /// Expected CRC-32 checksum from the Central Directory.
    pub crc32: u32,
    /// Compressed payload length in bytes.
    pub compressed_size: u64,
    /// Header-declared uncompressed payload length (never trusted without streaming checks).
    pub uncompressed_size: u64,
    /// Byte offset of the Local File Header.
    pub local_header_offset: u64,
    /// Byte offset of the compressed payload data.
    pub data_offset: u64,
    /// Unix file mode when the entry was created on Unix (`version_made_by >> 8 == 3`).
    pub unix_mode: Option<u32>,
}

/// Real statistics computed while streaming an entry's decompressed bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamEntryStats {
    /// Exact decompressed bytes read from the stream.
    pub uncompressed_bytes: u64,
    /// Compressed payload bytes declared by the archive.
    pub compressed_bytes: u64,
    /// Computed CRC-32 checksum of the decompressed bytes.
    pub crc32: u32,
    /// Lowercase hexadecimal SHA-256 digest of the decompressed bytes.
    pub sha256_hex: String,
}

/// Per-entry streaming limit context passed to [`ZipArchiveReader::stream_entry`].
#[derive(Debug, Clone, Copy)]
pub struct StreamContext<'a> {
    /// Maximum allowed decompressed byte size for this specific entry.
    pub max_entry_bytes: u64,
    /// Error code returned if `max_entry_bytes` is exceeded.
    pub max_entry_error: ErrorCode,
    /// Archive-wide validation limits.
    pub limits: &'a ValidationLimits,
}

/// Streaming PKZIP 2.0 reader usable on native and `wasm32` targets without `std::fs`.
pub struct ZipArchiveReader<R> {
    reader: R,
    entries: Vec<ZipEntryInfo>,
}

impl<R: Read + Seek> ZipArchiveReader<R> {
    /// Opens an archive, enforces structural security checks, and cross-validates every Local
    /// File Header against the Central Directory.
    ///
    /// # Errors
    ///
    /// Returns a `zip`-category [`RnxError`] if the archive is malformed, oversized, encrypted,
    /// contains Zip Slip paths, symlinks, duplicates, unsupported compression methods, header
    /// discrepancies, or overlapping entry byte spans.
    pub fn open(mut reader: R, limits: &ValidationLimits) -> Result<Self, RnxError> {
        let archive_size = reader
            .seek(SeekFrom::End(0))
            .map_err(|err| invalid_archive(format!("failed to seek archive end: {err}")))?;
        if archive_size < EOCD_MIN_LEN {
            return Err(invalid_archive("archive smaller than 22-byte EOCD record"));
        }
        if archive_size > limits.max_zip_size {
            return Err(RnxError::new(
                ErrorCode::ZipArchiveSizeLimitExceeded,
                format!(
                    "Archive size {archive_size} exceeds maxZipSize limit {}",
                    limits.max_zip_size
                ),
            )
            .with_detail("limit", limits.max_zip_size)
            .with_detail("actual", archive_size));
        }

        let (eocd_offset, total_entries, cd_size, cd_offset) =
            read_eocd(&mut reader, archive_size, limits.max_entries)?;

        let cd_end = cd_offset
            .checked_add(cd_size)
            .ok_or_else(|| invalid_archive("central directory offset overflow"))?;
        if cd_end > eocd_offset {
            return Err(invalid_archive(
                "central directory extends past end of central directory record",
            ));
        }

        let mut entries = Vec::with_capacity(total_entries);
        let mut seen_paths_lower = HashSet::with_capacity(total_entries);
        let mut spans = Vec::with_capacity(total_entries);

        let mut cd_cursor = cd_offset;
        for _ in 0..total_entries {
            if cd_cursor
                .checked_add(CD_FIXED_LEN as u64)
                .is_none_or(|end| end > cd_end)
            {
                return Err(invalid_archive("truncated central directory file header"));
            }
            reader
                .seek(SeekFrom::Start(cd_cursor))
                .map_err(|err| invalid_archive(format!("failed to seek CD entry: {err}")))?;
            let mut header = [0u8; CD_FIXED_LEN];
            read_exact_zip(&mut reader, &mut header, "central directory header")?;
            if read_u32_le(&header, 0) != CD_SIGNATURE {
                return Err(invalid_archive("invalid central directory signature"));
            }

            let version_made_by = read_u16_le(&header, 4);
            let flags = read_u16_le(&header, 8);
            let method_code = read_u16_le(&header, 10);
            let crc32 = read_u32_le(&header, 16);
            let compressed_size = u64::from(read_u32_le(&header, 20));
            let uncompressed_size = u64::from(read_u32_le(&header, 24));
            let name_len = usize::from(read_u16_le(&header, 28));
            let extra_len = usize::from(read_u16_le(&header, 30));
            let comment_len = usize::from(read_u16_le(&header, 32));
            let disk_start = read_u16_le(&header, 34);
            let external_attrs = read_u32_le(&header, 38);
            let local_header_offset = u64::from(read_u32_le(&header, 42));

            if disk_start != 0 {
                return Err(invalid_archive("multi-disk ZIP entries are not supported"));
            }

            let var_len = (name_len as u64)
                .checked_add(extra_len as u64)
                .and_then(|v| v.checked_add(comment_len as u64))
                .ok_or_else(|| invalid_archive("central directory variable field overflow"))?;
            let next_cd_cursor = cd_cursor
                .checked_add(CD_FIXED_LEN as u64)
                .and_then(|v| v.checked_add(var_len))
                .ok_or_else(|| invalid_archive("central directory cursor overflow"))?;
            if next_cd_cursor > cd_end {
                return Err(invalid_archive("truncated central directory entry data"));
            }

            if name_len > limits.max_path_length {
                let mut preview = vec![0u8; name_len.min(limits.max_path_length + 1)];
                read_exact_zip(&mut reader, &mut preview, "entry path")?;
                let path_preview = String::from_utf8_lossy(&preview).into_owned();
                return Err(RnxError::new(
                    ErrorCode::ZipPathLengthLimitExceeded,
                    format!(
                        "Entry path length {name_len} exceeds maxPathLength {}",
                        limits.max_path_length
                    ),
                )
                .with_detail("path", path_preview)
                .with_detail("limit", limits.max_path_length)
                .with_detail("actual", name_len));
            }

            let mut name_bytes = vec![0u8; name_len];
            read_exact_zip(&mut reader, &mut name_bytes, "entry path")?;
            let raw_path = std::str::from_utf8(&name_bytes)
                .map_err(|_| invalid_archive("entry path is not valid UTF-8"))?;

            if (flags & FLAG_ENCRYPTED) != 0 {
                return Err(RnxError::new(
                    ErrorCode::ZipEncryptedNotAllowed,
                    format!("Encrypted entry '{raw_path}' is not allowed"),
                )
                .with_detail("path", raw_path));
            }

            let is_dir = raw_path.ends_with('/');
            let normalized_path = if is_dir {
                raw_path.strip_suffix('/').unwrap_or(raw_path)
            } else {
                raw_path
            };
            validate_archive_path(normalized_path)?;

            let unix_mode = if (version_made_by >> 8) == HOST_UNIX {
                let mode = external_attrs >> 16;
                match mode & UNIX_FILE_TYPE_MASK {
                    UNIX_TYPE_SYMLINK => {
                        return Err(RnxError::new(
                            ErrorCode::ZipSymlinkRejected,
                            format!("Symbolic link entry '{raw_path}' is not allowed"),
                        )
                        .with_detail("path", raw_path)
                        .with_detail("mode", format!("{mode:#o}")));
                    }
                    UNIX_TYPE_FIFO | UNIX_TYPE_CHAR | UNIX_TYPE_BLOCK | UNIX_TYPE_SOCKET => {
                        return Err(invalid_archive_with_path(
                            raw_path,
                            "special Unix file types are not allowed",
                        ));
                    }
                    UNIX_TYPE_DIR if !is_dir => {
                        return Err(invalid_archive_with_path(
                            raw_path,
                            "Unix directory mode without trailing slash",
                        ));
                    }
                    _ => {}
                }
                Some(mode)
            } else {
                None
            };

            let dedup_key = normalized_path.to_ascii_lowercase();
            if !seen_paths_lower.insert(dedup_key) {
                return Err(RnxError::new(
                    ErrorCode::ZipDuplicateEntry,
                    format!("Duplicate archive entry '{normalized_path}'"),
                )
                .with_detail("path", normalized_path));
            }

            let method = CompressionMethod::from_code(method_code, raw_path)?;
            if is_dir && (compressed_size != 0 || uncompressed_size != 0) {
                return Err(invalid_archive_with_path(
                    raw_path,
                    "directory entry must have zero size",
                ));
            }

            let data_offset = verify_local_file_header(
                &mut reader,
                cd_offset,
                raw_path,
                flags,
                method,
                crc32,
                compressed_size,
                uncompressed_size,
                local_header_offset,
            )?;

            let data_end = data_offset
                .checked_add(compressed_size)
                .ok_or_else(|| invalid_archive("entry payload offset overflow"))?;
            if data_end > cd_offset {
                return Err(invalid_archive_with_path(
                    raw_path,
                    "entry payload extends into central directory",
                ));
            }

            spans.push((local_header_offset, data_end));
            entries.push(ZipEntryInfo {
                path: normalized_path.to_owned(),
                is_dir,
                method,
                flags,
                crc32,
                compressed_size,
                uncompressed_size,
                local_header_offset,
                data_offset,
                unix_mode,
            });
            cd_cursor = next_cd_cursor;
        }

        spans.sort_unstable_by_key(|span| span.0);
        for window in spans.windows(2) {
            if window[0].1 > window[1].0 {
                return Err(invalid_archive("overlapping archive entries"));
            }
        }

        Ok(Self { reader, entries })
    }

    /// Returns all validated entries in Central Directory order.
    #[must_use]
    pub fn entries(&self) -> &[ZipEntryInfo] {
        &self.entries
    }

    /// Looks up a validated non-directory entry by exact normalized path.
    #[must_use]
    pub fn find_entry(&self, path: &str) -> Option<&ZipEntryInfo> {
        self.entries
            .iter()
            .find(|entry| !entry.is_dir && entry.path == path)
    }

    /// Streams and verifies an entry into `writer` using a fixed 16 KiB buffer, enforcing size,
    /// total-size, compression-ratio, CRC-32, and chunk-level abort checks live.
    ///
    /// # Errors
    ///
    /// Returns a `zip`-category [`RnxError`] on limit violations, corruption, CRC-32 mismatch, or
    /// size discrepancy; [`ErrorCode::StorageIoError`] on sink write errors; or whatever error
    /// `on_chunk` returns (e.g., [`ErrorCode::OperationAborted`]).
    pub fn stream_entry<W, F>(
        &mut self,
        entry: &ZipEntryInfo,
        ctx: StreamContext<'_>,
        total_uncompressed: &mut u64,
        writer: &mut W,
        mut on_chunk: F,
    ) -> Result<StreamEntryStats, RnxError>
    where
        W: Write,
        F: FnMut(u64, u64) -> Result<(), RnxError>,
    {
        if entry.method == CompressionMethod::Stored
            && entry.compressed_size != entry.uncompressed_size
        {
            return Err(header_discrepancy(
                &entry.path,
                "uncompressedSize",
                entry.compressed_size.to_string(),
                entry.uncompressed_size.to_string(),
            ));
        }

        self.reader
            .seek(SeekFrom::Start(entry.data_offset))
            .map_err(|err| invalid_archive_with_path(&entry.path, &err.to_string()))?;

        let mut buf = [0u8; STREAM_CHUNK_SIZE];
        let mut crc_hasher = Crc32Hasher::new();
        let mut sha_hasher = Sha256::new();
        let mut entry_bytes = 0u64;

        let limited = (&mut self.reader).take(entry.compressed_size);
        match entry.method {
            CompressionMethod::Stored => {
                let mut reader = limited;
                stream_loop(
                    &mut reader,
                    entry,
                    ctx,
                    total_uncompressed,
                    &mut entry_bytes,
                    &mut crc_hasher,
                    &mut sha_hasher,
                    &mut buf,
                    writer,
                    &mut on_chunk,
                )?;
            }
            CompressionMethod::Deflate => {
                let mut decoder = DeflateDecoder::new(limited);
                stream_loop(
                    &mut decoder,
                    entry,
                    ctx,
                    total_uncompressed,
                    &mut entry_bytes,
                    &mut crc_hasher,
                    &mut sha_hasher,
                    &mut buf,
                    writer,
                    &mut on_chunk,
                )?;
            }
        }

        let computed_crc = crc_hasher.finalize();
        if computed_crc != entry.crc32 {
            return Err(invalid_archive_with_path(
                &entry.path,
                &format!(
                    "CRC-32 mismatch (expected {:#010x}, actual {computed_crc:#010x})",
                    entry.crc32
                ),
            ));
        }

        if entry_bytes != entry.uncompressed_size {
            return Err(header_discrepancy(
                &entry.path,
                "uncompressedSize",
                entry_bytes.to_string(),
                entry.uncompressed_size.to_string(),
            ));
        }

        let digest = sha_hasher.finalize();
        Ok(StreamEntryStats {
            uncompressed_bytes: entry_bytes,
            compressed_bytes: entry.compressed_size,
            crc32: computed_crc,
            sha256_hex: encode_hex_lower(&digest),
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn stream_loop<R, W, F>(
    reader: &mut R,
    entry: &ZipEntryInfo,
    ctx: StreamContext<'_>,
    total_uncompressed: &mut u64,
    entry_bytes: &mut u64,
    crc_hasher: &mut Crc32Hasher,
    sha_hasher: &mut Sha256,
    buf: &mut [u8; STREAM_CHUNK_SIZE],
    writer: &mut W,
    on_chunk: &mut F,
) -> Result<(), RnxError>
where
    R: Read,
    W: Write,
    F: FnMut(u64, u64) -> Result<(), RnxError>,
{
    loop {
        let read_len = reader
            .read(buf)
            .map_err(|err| invalid_archive_with_path(&entry.path, &err.to_string()))?;
        if read_len == 0 {
            break;
        }
        let chunk = &buf[..read_len];
        let chunk_len = read_len as u64;

        *entry_bytes = entry_bytes.checked_add(chunk_len).ok_or_else(|| {
            RnxError::new(
                ctx.max_entry_error,
                format!("Entry '{}' size overflowed u64", entry.path),
            )
            .with_detail("path", entry.path.as_str())
            .with_detail("limit", ctx.max_entry_bytes)
        })?;
        if *entry_bytes > ctx.max_entry_bytes {
            return Err(RnxError::new(
                ctx.max_entry_error,
                format!(
                    "Entry '{}' exceeded size limit {} (read {})",
                    entry.path, ctx.max_entry_bytes, *entry_bytes
                ),
            )
            .with_detail("path", entry.path.as_str())
            .with_detail("limit", ctx.max_entry_bytes)
            .with_detail("actual", *entry_bytes));
        }

        *total_uncompressed = total_uncompressed.checked_add(chunk_len).ok_or_else(|| {
            RnxError::new(
                ErrorCode::ZipTotalSizeLimitExceeded,
                "Cumulative decompressed size overflowed u64",
            )
            .with_detail("limit", ctx.limits.max_total_uncompressed_size)
        })?;
        if *total_uncompressed > ctx.limits.max_total_uncompressed_size {
            return Err(RnxError::new(
                ErrorCode::ZipTotalSizeLimitExceeded,
                format!(
                    "Total decompressed size {} exceeded limit {}",
                    *total_uncompressed, ctx.limits.max_total_uncompressed_size
                ),
            )
            .with_detail("limit", ctx.limits.max_total_uncompressed_size)
            .with_detail("actual", *total_uncompressed));
        }

        if *entry_bytes >= ctx.limits.min_bytes_for_ratio_check {
            let ratio = (*entry_bytes as f64) / (entry.compressed_size.max(1) as f64);
            if ratio > ctx.limits.max_compression_ratio {
                return Err(RnxError::new(
                    ErrorCode::ZipCompressionRatioExceeded,
                    format!(
                        "Entry '{}' compression ratio {ratio:.2} exceeds limit {:.2}",
                        entry.path, ctx.limits.max_compression_ratio
                    ),
                )
                .with_detail("path", entry.path.as_str())
                .with_detail("limit", ctx.limits.max_compression_ratio)
                .with_detail("actual", ratio));
            }
        }

        crc_hasher.update(chunk);
        sha_hasher.update(chunk);
        writer.write_all(chunk).map_err(|err| {
            RnxError::new(
                ErrorCode::StorageIoError,
                format!("Failed writing extracted entry '{}': {err}", entry.path),
            )
            .with_detail("reason", err.to_string())
        })?;
        on_chunk(*entry_bytes, *total_uncompressed)?;
    }

    Ok(())
}

fn read_eocd<R: Read + Seek>(
    reader: &mut R,
    archive_size: u64,
    max_entries: usize,
) -> Result<(u64, usize, u64, u64), RnxError> {
    let tail_len = archive_size.min(EOCD_MIN_LEN + EOCD_MAX_COMMENT_LEN);
    let tail_start = archive_size - tail_len;
    reader
        .seek(SeekFrom::Start(tail_start))
        .map_err(|err| invalid_archive(format!("failed to seek EOCD window: {err}")))?;
    let mut tail = vec![0u8; tail_len as usize];
    read_exact_zip(reader, &mut tail, "EOCD search window")?;

    let last_candidate = tail.len() - EOCD_MIN_LEN as usize;
    for idx in (0..=last_candidate).rev() {
        if read_u32_le(&tail, idx) != EOCD_SIGNATURE {
            continue;
        }
        let comment_len = usize::from(read_u16_le(&tail, idx + 20));
        if idx + EOCD_MIN_LEN as usize + comment_len != tail.len() {
            continue;
        }

        let disk_num = read_u16_le(&tail, idx + 4);
        let cd_disk = read_u16_le(&tail, idx + 6);
        let disk_entries = read_u16_le(&tail, idx + 8);
        let total_entries = read_u16_le(&tail, idx + 10);
        let cd_size = read_u32_le(&tail, idx + 12);
        let cd_offset = read_u32_le(&tail, idx + 16);

        if disk_num != 0 || cd_disk != 0 || disk_entries != total_entries {
            return Err(invalid_archive("multi-disk ZIP archives are not supported"));
        }
        if total_entries == u16::MAX || cd_size == u32::MAX || cd_offset == u32::MAX {
            return Err(invalid_archive("ZIP64 archives are not supported"));
        }
        if usize::from(total_entries) > max_entries {
            return Err(RnxError::new(
                ErrorCode::ZipEntryCountLimitExceeded,
                format!("Archive entry count {total_entries} exceeds maxEntries {max_entries}"),
            )
            .with_detail("limit", max_entries)
            .with_detail("actual", total_entries));
        }

        let eocd_offset = tail_start + idx as u64;
        return Ok((
            eocd_offset,
            usize::from(total_entries),
            u64::from(cd_size),
            u64::from(cd_offset),
        ));
    }

    Err(invalid_archive("end of central directory record not found"))
}

#[allow(clippy::too_many_arguments)]
fn verify_local_file_header<R: Read + Seek>(
    reader: &mut R,
    cd_offset: u64,
    cd_path: &str,
    cd_flags: u16,
    cd_method: CompressionMethod,
    cd_crc32: u32,
    cd_compressed_size: u64,
    cd_uncompressed_size: u64,
    lfh_offset: u64,
) -> Result<u64, RnxError> {
    if lfh_offset
        .checked_add(LFH_FIXED_LEN as u64)
        .is_none_or(|end| end > cd_offset)
    {
        return Err(invalid_archive_with_path(
            cd_path,
            "local file header offset out of bounds",
        ));
    }
    reader
        .seek(SeekFrom::Start(lfh_offset))
        .map_err(|err| invalid_archive_with_path(cd_path, &err.to_string()))?;

    let mut lfh = [0u8; LFH_FIXED_LEN];
    read_exact_zip(reader, &mut lfh, "local file header")?;
    if read_u32_le(&lfh, 0) != LFH_SIGNATURE {
        return Err(invalid_archive_with_path(
            cd_path,
            "invalid local file header signature",
        ));
    }

    let lfh_flags = read_u16_le(&lfh, 6);
    let lfh_method = read_u16_le(&lfh, 8);
    let lfh_crc32 = read_u32_le(&lfh, 14);
    let lfh_compressed_size = u64::from(read_u32_le(&lfh, 18));
    let lfh_uncompressed_size = u64::from(read_u32_le(&lfh, 22));
    let lfh_name_len = usize::from(read_u16_le(&lfh, 26));
    let lfh_extra_len = usize::from(read_u16_le(&lfh, 28));

    if lfh_flags != cd_flags {
        return Err(header_discrepancy(
            cd_path,
            "flags",
            lfh_flags.to_string(),
            cd_flags.to_string(),
        ));
    }
    if lfh_method != cd_method.code() {
        return Err(header_discrepancy(
            cd_path,
            "compressionMethod",
            lfh_method.to_string(),
            cd_method.code().to_string(),
        ));
    }
    if (cd_flags & FLAG_DATA_DESCRIPTOR) == 0 {
        if lfh_crc32 != cd_crc32 {
            return Err(header_discrepancy(
                cd_path,
                "crc32",
                format!("{lfh_crc32:#010x}"),
                format!("{cd_crc32:#010x}"),
            ));
        }
        if lfh_compressed_size != cd_compressed_size {
            return Err(header_discrepancy(
                cd_path,
                "compressedSize",
                lfh_compressed_size.to_string(),
                cd_compressed_size.to_string(),
            ));
        }
        if lfh_uncompressed_size != cd_uncompressed_size {
            return Err(header_discrepancy(
                cd_path,
                "uncompressedSize",
                lfh_uncompressed_size.to_string(),
                cd_uncompressed_size.to_string(),
            ));
        }
    }

    let data_offset = lfh_offset
        .checked_add(LFH_FIXED_LEN as u64)
        .and_then(|v| v.checked_add(lfh_name_len as u64))
        .and_then(|v| v.checked_add(lfh_extra_len as u64))
        .ok_or_else(|| invalid_archive_with_path(cd_path, "LFH data offset overflow"))?;
    if data_offset > cd_offset {
        return Err(invalid_archive_with_path(
            cd_path,
            "local file header extends past central directory",
        ));
    }

    let mut lfh_name = vec![0u8; lfh_name_len];
    read_exact_zip(reader, &mut lfh_name, "local file header path")?;
    let lfh_path = std::str::from_utf8(&lfh_name)
        .map_err(|_| invalid_archive_with_path(cd_path, "LFH path is not valid UTF-8"))?;
    if lfh_path != cd_path {
        return Err(header_discrepancy(cd_path, "path", lfh_path, cd_path));
    }

    Ok(data_offset)
}

fn read_exact_zip<R: Read>(reader: &mut R, buf: &mut [u8], context: &str) -> Result<(), RnxError> {
    reader
        .read_exact(buf)
        .map_err(|err| invalid_archive(format!("failed to read {context}: {err}")))
}

const fn read_u16_le(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

const fn read_u32_le(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn invalid_archive(reason: impl Into<String>) -> RnxError {
    let reason = reason.into();
    RnxError::new(
        ErrorCode::ZipInvalidArchive,
        format!("Invalid ZIP archive: {reason}"),
    )
    .with_detail("reason", reason)
}

fn invalid_archive_with_path(path: &str, reason: &str) -> RnxError {
    RnxError::new(
        ErrorCode::ZipInvalidArchive,
        format!("Invalid ZIP archive entry '{path}': {reason}"),
    )
    .with_detail("path", path)
    .with_detail("reason", reason)
}

fn header_discrepancy(
    path: &str,
    field: &str,
    lfh_value: impl Into<String>,
    cd_value: impl Into<String>,
) -> RnxError {
    let lfh_value = lfh_value.into();
    let cd_value = cd_value.into();
    RnxError::new(
        ErrorCode::ZipHeaderDiscrepancy,
        format!("Header discrepancy for '{path}' on '{field}': LFH={lfh_value}, CD={cd_value}"),
    )
    .with_detail("path", path)
    .with_detail("field", field)
    .with_detail("lfhValue", lfh_value)
    .with_detail("cdValue", cd_value)
}

pub(crate) fn encode_hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        write!(&mut out, "{byte:02x}").expect("writing to String cannot fail");
    }
    out
}

#[cfg(test)]
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    encode_hex_lower(&Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use rnx_test_utils::zip_builder::{
        CompressionMethod as FixtureMethod, ZipEntrySpec, ZipFixtureBuilder,
    };

    use super::*;

    #[test]
    fn streams_valid_stored_and_deflated_entries() {
        let mut builder = ZipFixtureBuilder::new();
        builder
            .add_stored("a.txt", b"hello".to_vec())
            .add_deflated("dir/b.txt", b"repeat!".repeat(200));
        let archive = builder.build();

        let limits = ValidationLimits::default();
        let mut reader = ZipArchiveReader::open(Cursor::new(archive), &limits).expect("open zip");
        assert_eq!(reader.entries().len(), 2);

        let mut total = 0u64;
        let mut sink = Vec::new();
        let entry = reader.find_entry("dir/b.txt").unwrap().clone();
        let stats = reader
            .stream_entry(
                &entry,
                StreamContext {
                    max_entry_bytes: limits.max_file_size,
                    max_entry_error: ErrorCode::ZipEntrySizeLimitExceeded,
                    limits: &limits,
                },
                &mut total,
                &mut sink,
                |_, _| Ok(()),
            )
            .expect("stream entry");
        assert_eq!(sink, b"repeat!".repeat(200));
        assert_eq!(stats.uncompressed_bytes, sink.len() as u64);
        assert_eq!(stats.sha256_hex, sha256_hex(&sink));
        assert_eq!(total, sink.len() as u64);
    }

    #[test]
    fn rejects_zip_bomb_ratio_and_size_limits_live() {
        let mut builder = ZipFixtureBuilder::new();
        builder.add_deflated("bomb.bin", vec![0u8; 256 * 1024]);
        let archive = builder.build();

        let limits = ValidationLimits {
            max_compression_ratio: 10.0,
            min_bytes_for_ratio_check: 32 * 1024,
            ..Default::default()
        };
        let mut reader = ZipArchiveReader::open(Cursor::new(&archive), &limits).expect("open");
        let entry = reader.find_entry("bomb.bin").unwrap().clone();
        let mut total = 0u64;
        let mut sink = Vec::new();
        let err = reader
            .stream_entry(
                &entry,
                StreamContext {
                    max_entry_bytes: limits.max_file_size,
                    max_entry_error: ErrorCode::ZipEntrySizeLimitExceeded,
                    limits: &limits,
                },
                &mut total,
                &mut sink,
                |_, _| Ok(()),
            )
            .unwrap_err();
        assert_eq!(err.code(), ErrorCode::ZipCompressionRatioExceeded);
        assert!(sink.len() < 256 * 1024);

        let size_limits = ValidationLimits {
            max_compression_ratio: 10_000.0,
            max_file_size: 40_000,
            ..Default::default()
        };
        let mut reader =
            ZipArchiveReader::open(Cursor::new(archive), &size_limits).expect("open size");
        let entry = reader.find_entry("bomb.bin").unwrap().clone();
        let mut total = 0u64;
        let mut sink = Vec::new();
        let err = reader
            .stream_entry(
                &entry,
                StreamContext {
                    max_entry_bytes: size_limits.max_file_size,
                    max_entry_error: ErrorCode::ZipEntrySizeLimitExceeded,
                    limits: &size_limits,
                },
                &mut total,
                &mut sink,
                |_, _| Ok(()),
            )
            .unwrap_err();
        assert_eq!(err.code(), ErrorCode::ZipEntrySizeLimitExceeded);
    }

    #[test]
    fn rejects_all_structural_attack_vectors() {
        let limits = ValidationLimits::default();
        let cases: Vec<(ZipEntrySpec, ErrorCode)> = vec![
            (
                ZipEntrySpec::stored("../escape.txt", b"x"),
                ErrorCode::ZipSlipPathRejected,
            ),
            (
                ZipEntrySpec::symlink("link", "/etc/passwd"),
                ErrorCode::ZipSymlinkRejected,
            ),
            (
                ZipEntrySpec::stored("enc.txt", b"x").with_encrypted_flag(true),
                ErrorCode::ZipEncryptedNotAllowed,
            ),
            (
                ZipEntrySpec::with_method("bz.txt", b"x", FixtureMethod::Custom(12)),
                ErrorCode::ZipUnsupportedCompression,
            ),
            (
                ZipEntrySpec::stored("a.txt", b"data").with_spoofed_lfh_uncompressed_size(99),
                ErrorCode::ZipHeaderDiscrepancy,
            ),
            (
                ZipEntrySpec::stored("a.txt", b"data").with_spoofed_cd_path("b.txt"),
                ErrorCode::ZipHeaderDiscrepancy,
            ),
            (
                ZipEntrySpec::stored("a.txt", b"data").with_spoofed_cd_crc32(0x1234),
                ErrorCode::ZipHeaderDiscrepancy,
            ),
        ];

        for (spec, expected) in cases {
            let mut b = ZipFixtureBuilder::new();
            b.add_entry(spec);
            let err = ZipArchiveReader::open(Cursor::new(b.build()), &limits)
                .err()
                .expect("expected archive rejection");
            assert_eq!(err.code(), expected);
        }

        // Duplicate entry (case-insensitive collision)
        let mut dup = ZipFixtureBuilder::new();
        dup.add_stored("assets/Icon.png", b"a")
            .add_stored("assets/icon.png", b"b");
        assert_eq!(
            ZipArchiveReader::open(Cursor::new(dup.build()), &limits)
                .err()
                .unwrap()
                .code(),
            ErrorCode::ZipDuplicateEntry
        );
    }
}
