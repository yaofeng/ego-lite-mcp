// Keep debug builds attached to the console for diagnostics, but ship the
// release desktop app as a Windows GUI-subsystem executable so double-clicking
// it does not open an extra console window.
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

//! Desktop entry point. The GPUI shell only builds on macOS and Windows; on
//! other hosts `cargo test` still exercises the IPC and sidecar modules.

fn main() {
    if std::env::args().any(|arg| arg == "--version" || arg == "-V") {
        println!("{}", ego_lite_mcp_desktop::build_info::version_line());
        return;
    }
    if std::env::args().any(|arg| arg == "--print-resolution") {
        ego_lite_mcp_desktop::locate::print_resolution();
        return;
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        ego_lite_mcp_desktop::app::run();
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        eprintln!(
            "ego-lite-mcp-desktop builds its GUI for macOS and Windows; \
             run `cargo test --manifest-path desktop/Cargo.toml` on this host."
        );
        std::process::exit(2);
    }
}
