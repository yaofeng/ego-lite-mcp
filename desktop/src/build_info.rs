//! Desktop build metadata injected at compile time by `desktop/build.rs`.
//!
//! Release builds set `EGOMCP_VERSION` / `EGOMCP_COMMIT` /
//! `EGOMCP_BUILD_TIME` from the pushed `vX.Y.Z` tag (for example `0.1.0`), so
//! the sidebar, `--version`, and packaged `build-info.txt` all show the tag
//! version instead of the internal default. Local builds fall back to
//! `CARGO_PKG_VERSION`.

/// Release version derived from the tag (without leading `v`), or the Cargo
/// package version for local/internal builds.
pub const VERSION: &str = env!("EGOMCP_BUILD_VERSION");
/// Git commit passed by the build scripts/workflow.
pub const COMMIT: &str = env!("EGOMCP_BUILD_COMMIT");
/// UTC build timestamp passed by the build scripts/workflow.
pub const BUILD_TIME: &str = env!("EGOMCP_BUILD_TIMESTAMP");

/// Human-readable `--version` line shared by CLI and smoke verification.
pub fn version_line() -> String {
    format!("EgoLiteMCP {VERSION} (commit {COMMIT}, built {BUILD_TIME})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_info_has_version_and_line() {
        assert!(!VERSION.is_empty(), "desktop version must not be empty");
        assert_ne!(VERSION, "unknown");
        let line = version_line();
        assert!(line.starts_with("EgoLiteMCP "), "{line}");
        assert!(line.contains(VERSION), "{line}");
        assert!(line.contains(COMMIT), "{line}");
        assert!(line.contains(BUILD_TIME), "{line}");
    }

    #[test]
    fn build_info_matches_expected_release_version() {
        // The release workflow sets EGOMCP_EXPECT_BUILD_VERSION alongside
        // EGOMCP_VERSION so a tag-version injection mismatch fails tests.
        if let Ok(expected) = std::env::var("EGOMCP_EXPECT_BUILD_VERSION") {
            let expected = expected.trim();
            if !expected.is_empty() {
                assert_eq!(VERSION, expected, "desktop build version mismatch");
            }
        }
    }
}
