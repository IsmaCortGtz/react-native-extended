//! WebAssembly target exposing rnx-core validation and resumable fallback for Web.

/// Returns the underlying `rnx-core` crate version.
pub fn core_version() -> &'static str {
    rnx_core::CRATE_VERSION
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_core_version() {
        assert_eq!(core_version(), rnx_core::CRATE_VERSION);
    }
}
