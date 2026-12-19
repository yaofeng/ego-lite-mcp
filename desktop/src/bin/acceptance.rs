//! Offscreen GPUI acceptance driver (built with `--features acceptance`; see
//! `scripts/offscreen-driver/README.md`). It drives the real desktop `AppView`
//! via GPUI's `VisualTestAppContext` for fixture screenshots, appearance/theme
//! switching and client-smoke approval flows.
fn main() {
    #[cfg(target_os = "macos")]
    {
        ego_lite_mcp_desktop::acceptance::run_cli();
    }
    #[cfg(not(target_os = "macos"))]
    {
        eprintln!("acceptance driver is only supported on macOS desktop targets");
        std::process::exit(2);
    }
}
