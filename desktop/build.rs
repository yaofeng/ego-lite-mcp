//! Embed release metadata into the desktop binary.
//!
//! Release workflows build with `EGOMCP_VERSION`, `EGOMCP_COMMIT` and
//! `EGOMCP_BUILD_TIME` derived from the pushed `vX.Y.Z` tag. Internal/local
//! builds fall back to the Cargo package version so the GUI never shows an
//! empty version.
use std::env;

fn main() {
    for var in ["EGOMCP_VERSION", "EGOMCP_COMMIT", "EGOMCP_BUILD_TIME"] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    let clean = |name: &str| {
        env::var(name)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let version = clean("EGOMCP_VERSION")
        .or_else(|| clean("CARGO_PKG_VERSION"))
        .unwrap_or_else(|| "unknown".to_string());
    let commit = clean("EGOMCP_COMMIT").unwrap_or_else(|| "unknown".to_string());
    let build_time = clean("EGOMCP_BUILD_TIME").unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=EGOMCP_BUILD_VERSION={version}");
    println!("cargo:rustc-env=EGOMCP_BUILD_COMMIT={commit}");
    println!("cargo:rustc-env=EGOMCP_BUILD_TIMESTAMP={build_time}");
}
