//! Extraction sinks for validated extension packages (in-memory and atomic temp directory).

use std::collections::BTreeMap;
use std::io::Write;

use crate::error::RnxError;

#[cfg(not(target_arch = "wasm32"))]
use std::fs::{self, File, OpenOptions};
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(not(target_arch = "wasm32"))]
use crate::error::ErrorCode;
#[cfg(not(target_arch = "wasm32"))]
use crate::manifest::validate_archive_path;

/// Destination for validated archive entries during streaming extraction.
pub trait ExtractionSink {
    /// Writer receiving streamed bytes for a single entry.
    type EntryWriter: Write;

    /// Opens a writer for the validated relative POSIX `path`.
    ///
    /// # Errors
    ///
    /// Returns an [`RnxError`] if creating the destination entry fails.
    fn create_entry(&mut self, path: &str) -> Result<Self::EntryWriter, RnxError>;

    /// Finalizes and persists an entry after streaming and hash verification succeed.
    ///
    /// # Errors
    ///
    /// Returns an [`RnxError`] if flushing or committing the entry fails.
    fn finish_entry(&mut self, path: &str, writer: Self::EntryWriter) -> Result<(), RnxError>;

    /// Removes all partially extracted artifacts after validation failure or cancellation.
    fn cleanup(&mut self);
}

/// Pure in-memory [`ExtractionSink`] usable on all targets including `wasm32`.
#[derive(Debug, Clone, Default)]
pub struct MemorySink {
    entries: BTreeMap<String, Vec<u8>>,
}

impl MemorySink {
    /// Creates an empty in-memory extraction sink.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Borrows all extracted entries keyed by normalized archive path.
    #[must_use]
    pub const fn entries(&self) -> &BTreeMap<String, Vec<u8>> {
        &self.entries
    }

    /// Consumes the sink and returns all extracted entries.
    #[must_use]
    pub fn into_entries(self) -> BTreeMap<String, Vec<u8>> {
        self.entries
    }
}

impl ExtractionSink for MemorySink {
    type EntryWriter = Vec<u8>;

    fn create_entry(&mut self, _path: &str) -> Result<Self::EntryWriter, RnxError> {
        Ok(Vec::new())
    }

    fn finish_entry(&mut self, path: &str, writer: Self::EntryWriter) -> Result<(), RnxError> {
        self.entries.insert(path.to_owned(), writer);
        Ok(())
    }

    fn cleanup(&mut self) {
        self.entries.clear();
    }
}

/// Atomic filesystem extraction sink that writes into a unique temporary directory under
/// `staging_root` and automatically removes it on error, abort, or drop unless committed.
#[cfg(not(target_arch = "wasm32"))]
pub struct TempDirSink {
    staging_dir: PathBuf,
    committed: bool,
}

#[cfg(not(target_arch = "wasm32"))]
static TEMP_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

#[cfg(not(target_arch = "wasm32"))]
impl TempDirSink {
    /// Creates a unique staging directory inside `staging_root`.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorCode::StorageIoError`] if `staging_root` or the staging directory cannot
    /// be created.
    pub fn new(staging_root: impl AsRef<Path>) -> Result<Self, RnxError> {
        let root = staging_root.as_ref();
        fs::create_dir_all(root).map_err(|err| {
            RnxError::new(
                ErrorCode::StorageIoError,
                format!("Failed to create staging root '{}': {err}", root.display()),
            )
            .with_detail("reason", err.to_string())
        })?;

        let pid = std::process::id();
        for _ in 0..64 {
            let seq = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
            let candidate = root.join(format!(".rnx-stage-{pid}-{seq}"));
            match fs::create_dir(&candidate) {
                Ok(()) => {
                    return Ok(Self {
                        staging_dir: candidate,
                        committed: false,
                    });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => {
                    return Err(RnxError::new(
                        ErrorCode::StorageIoError,
                        format!(
                            "Failed to create staging directory '{}': {err}",
                            candidate.display()
                        ),
                    )
                    .with_detail("reason", err.to_string()));
                }
            }
        }

        Err(RnxError::new(
            ErrorCode::StorageIoError,
            "Failed to allocate unique staging directory after repeated collisions",
        )
        .with_detail("reason", "staging directory collision limit reached"))
    }

    /// Returns the path of the temporary staging directory.
    #[must_use]
    pub fn staging_dir(&self) -> &Path {
        &self.staging_dir
    }

    /// Atomically renames the staging directory to `dest_dir` and disables drop cleanup.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorCode::StorageIoError`] if creating parent directories or renaming fails.
    pub fn commit_to(&mut self, dest_dir: impl AsRef<Path>) -> Result<(), RnxError> {
        let dest = dest_dir.as_ref();
        if let Some(parent) = dest.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|err| {
                RnxError::new(
                    ErrorCode::StorageIoError,
                    format!(
                        "Failed to create destination parent '{}': {err}",
                        parent.display()
                    ),
                )
                .with_detail("reason", err.to_string())
            })?;
        }
        fs::rename(&self.staging_dir, dest).map_err(|err| {
            RnxError::new(
                ErrorCode::StorageIoError,
                format!(
                    "Failed to promote staging directory '{}' to '{}': {err}",
                    self.staging_dir.display(),
                    dest.display()
                ),
            )
            .with_detail("reason", err.to_string())
        })?;
        self.committed = true;
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl ExtractionSink for TempDirSink {
    type EntryWriter = File;

    fn create_entry(&mut self, path: &str) -> Result<Self::EntryWriter, RnxError> {
        validate_archive_path(path)?;
        let full_path = self.staging_dir.join(path);
        if let Some(parent) = full_path.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                RnxError::new(
                    ErrorCode::StorageIoError,
                    format!("Failed to create directory '{}': {err}", parent.display()),
                )
                .with_detail("reason", err.to_string())
            })?;
        }
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&full_path)
            .map_err(|err| {
                RnxError::new(
                    ErrorCode::StorageIoError,
                    format!("Failed to create file '{}': {err}", full_path.display()),
                )
                .with_detail("reason", err.to_string())
            })
    }

    fn finish_entry(&mut self, path: &str, mut writer: Self::EntryWriter) -> Result<(), RnxError> {
        writer.flush().map_err(|err| {
            RnxError::new(
                ErrorCode::StorageIoError,
                format!("Failed to flush file '{path}': {err}"),
            )
            .with_detail("reason", err.to_string())
        })
    }

    fn cleanup(&mut self) {
        if self.committed {
            return;
        }
        let _ = fs::remove_dir_all(&self.staging_dir);
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for TempDirSink {
    fn drop(&mut self) {
        self.cleanup();
    }
}
