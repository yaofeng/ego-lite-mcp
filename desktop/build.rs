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
    let version = clean_env("EGOMCP_VERSION")
        .or_else(|| clean_env("CARGO_PKG_VERSION"))
        .unwrap_or_else(|| "0.0.0".to_string());
    let commit = clean_env("EGOMCP_COMMIT").unwrap_or_else(|| "unknown".to_string());
    let (v1, v2, v3, v4) = numeric_version(&version);
    let file_version = format!("{v1}.{v2}.{v3}.{v4}");
    let product_version = rc_value(&version);
    let commit = rc_value(&commit);
    // Keep the icon and add a VERSIONINFO block: the CLI/--version output is
    // not visible in Explorer or Windows event logs, which read these fields.
    let rc = format!(
        "IDI_APP_ICON ICON \"{icon_path}\"\n\
1 VERSIONINFO\n\
FILEVERSION {v1},{v2},{v3},{v4}\n\
PRODUCTVERSION {v1},{v2},{v3},{v4}\n\
FILEFLAGSMASK 0x3fL\n\
FILEFLAGS 0x0L\n\
FILEOS 0x40004L\n\
FILETYPE 0x1L\n\
FILESUBTYPE 0x0L\n\
BEGIN\n\
  BLOCK \"StringFileInfo\"\n\
  BEGIN\n\
    BLOCK \"040904b0\"\n\
    BEGIN\n\
      VALUE \"CompanyName\", \"EgoLite MCP\"\n\
      VALUE \"FileDescription\", \"EgoLite MCP Desktop Control Panel\"\n\
      VALUE \"FileVersion\", \"{file_version}\"\n\
      VALUE \"InternalName\", \"EgoLiteMCP\"\n\
      VALUE \"OriginalFilename\", \"EgoLiteMCP.exe\"\n\
      VALUE \"ProductName\", \"EgoLite MCP\"\n\
      VALUE \"ProductVersion\", \"{product_version}\"\n\
      VALUE \"Comments\", \"commit {commit}\"\n\
    END\n\
  END\n\
  BLOCK \"VarFileInfo\"\n\
  BEGIN\n\
    VALUE \"Translation\", 0x409, 1200\n\
  END\n\
END\n"
    );
    fs::write(&resource_rc, rc).expect("write Windows resource script");
    println!("cargo:rerun-if-changed={}", resource_rc.display());

    if let Err(err) = embed_resource::compile(&resource_rc, embed_resource::NONE).manifest_optional() {
        panic!("embed Windows icon resource failed: {err}");
    }
}

fn clean_env(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Parse the leading dotted numeric components of a release version. Pre-release
/// suffixes such as `-internal.2` are ignored for the numeric PE fields.
fn numeric_version(version: &str) -> (u16, u16, u16, u16) {
    let core = version.split(['-', '+']).next().unwrap_or("");
    let mut parts = [0u16; 4];
    for (slot, piece) in parts.iter_mut().zip(core.split('.')) {
        *slot = piece.trim().parse::<u16>().unwrap_or(0);
    }
    (parts[0], parts[1], parts[2], parts[3])
}

/// Restrict resource string values to characters that need no RC escaping;
/// release versions and commit ids never contain anything else.
fn rc_value(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+' | '(' | ')' | ' ') {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .trim()
        .to_string()
}
