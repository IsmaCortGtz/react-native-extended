//! Host callback hooks and cooperative cancellation handle for streaming package validation.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;

use crate::manifest::Manifest;
use crate::validator::SignatureVerification;

/// Thread-safe cooperative cancellation flag shared between the validator and host callbacks.
#[derive(Debug, Clone, Default)]
pub struct AbortHandle {
    aborted: Arc<AtomicBool>,
}

impl AbortHandle {
    /// Creates a new non-aborted handle.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Signals immediate cancellation of the active validation operation.
    pub fn abort(&self) {
        self.aborted.store(true, Ordering::Release);
    }

    /// Returns `true` if cancellation has been requested.
    #[must_use]
    pub fn is_aborted(&self) -> bool {
        self.aborted.load(Ordering::Acquire)
    }
}

/// Metadata emitted before streaming a declared payload entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryEvent {
    /// Normalized relative POSIX path of the entry.
    pub path: String,
    /// Declared uncompressed byte size from `manifest.json`.
    pub declared_size: u64,
    /// Compressed byte size inside the archive.
    pub compressed_size: u64,
    /// 1-based index of this declared payload entry.
    pub entry_index: usize,
    /// Total number of declared payload entries.
    pub total_entries: usize,
}

/// Streaming progress snapshot emitted per chunk and upon entry completion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressEvent {
    /// Number of completely extracted files so far.
    pub processed_entries: usize,
    /// Total number of files expected in the package (including manifest and optional signature).
    pub total_entries: usize,
    /// Cumulative decompressed bytes streamed across the package so far.
    pub total_bytes: u64,
    /// Path of the entry currently being streamed, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_entry: Option<String>,
    /// Decompressed bytes streamed so far for `current_entry`.
    pub current_entry_bytes: u64,
}

/// Severity classification for suspicious package warnings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WarningSeverity {
    /// Informational or minor anomaly.
    Low,
    /// Notable heuristic approaching configured safety ceilings.
    Medium,
    /// Severe anomaly warranting immediate host review or abort.
    High,
}

/// Machine-readable warning codes emitted to [`ValidationCallbacks::on_suspicious`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SuspiciousCode {
    /// Live entry compression ratio reached at least 50% of `maxCompressionRatio`.
    HighCompressionRatio,
    /// Cumulative decompressed bytes reached at least 80% of `maxTotalUncompressedSize`.
    LargeArchiveUsage,
    /// Package is unsigned under `optional` or first-use `tofu` policy.
    UnsignedPackage,
    /// Archive entry contains a path segment starting with `.`.
    HiddenFilePath,
    /// Archive entry count reached at least 80% of `maxEntries`.
    ManyEntries,
}

/// Warning payload delivered to [`ValidationCallbacks::on_suspicious`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuspiciousWarning {
    /// Stable warning identifier.
    pub code: SuspiciousCode,
    /// Severity level.
    pub severity: WarningSeverity,
    /// Related archive entry path, if applicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Human-readable English explanation.
    pub detail: String,
}

/// Host observer invoked during streaming package validation.
///
/// Any callback may invoke [`AbortHandle::abort`] to immediately cancel validation and trigger
/// complete temporary-artifact cleanup.
pub trait ValidationCallbacks {
    /// Called after `manifest.json` (and optional `manifest.sig`) passes validation and before
    /// payload extraction starts.
    fn on_manifest(
        &mut self,
        _manifest: &Manifest,
        _signature: &SignatureVerification,
        _abort: &AbortHandle,
    ) {
    }

    /// Called immediately before streaming a declared asset or `.wasm` entry.
    fn on_entry(&mut self, _entry: &EntryEvent, _abort: &AbortHandle) {}

    /// Called during chunk streaming and after each entry finishes extraction.
    fn on_progress(&mut self, _progress: &ProgressEvent, _abort: &AbortHandle) {}

    /// Called when a non-fatal security heuristic fires during validation.
    fn on_suspicious(&mut self, _warning: &SuspiciousWarning, _abort: &AbortHandle) {}
}

/// Default no-op implementation of [`ValidationCallbacks`].
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopCallbacks;

impl ValidationCallbacks for NoopCallbacks {}
