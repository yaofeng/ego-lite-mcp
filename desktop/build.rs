//! Embed release metadata into the desktop binary.
//!
//! Release workflows build with `EGOMCP_VERSION`, `EGOMCP_COMMIT` and
//! `EGOMCP_BUILD_TIME` derived from the pushed `vX.Y.Z` tag. Internal/local
//! builds fall back to the Cargo package version so the GUI never shows an
//! empty version.
//!
//! On Windows targets the confirmed EgoLite MCP app icon
//! (`packaging/icons/EgoLiteMCP.ico`) is compiled into an `.rc` resource and
//! linked into the executable, so Explorer, the taskbar and shortcuts show the
//! same icon as the macOS `.icns` bundle.
use std::env;
use std::fs;
use std::path::PathBuf;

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

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_windows_icon();
    }
}

fn embed_windows_icon() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let icon = manifest_dir.join("../packaging/icons/EgoLiteMCP.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    assert!(
        icon.is_file(),
        "missing Windows icon resource: {}",
        icon.display()
    );

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let resource_rc = out_dir.join("egolite-mcp-icon.rc");
    // embed-resource invokes rc/llvm-rc from the package root; forward slashes
    // keep the quoted path portable across MSVC rc.exe and llvm-rc.
    let icon_path = icon
        .to_string_lossy()
        .replace('\\', "/")
        .replace('"', "\\\"");
    fs::write(
        &resource_rc,
        format!("IDI_APP_ICON ICON \"{icon_path}\"\n"),
    )
    .expect("write Windows icon resource script");
    println!("cargo:rerun-if-changed={}", resource_rc.display());

    if let Err(err) = embed_resource::compile(&resource_rc, embed_resource::NONE).manifest_optional() {
        panic!("embed Windows icon resource failed: {err}");
    }
}
