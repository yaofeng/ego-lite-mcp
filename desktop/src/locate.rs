//! Installed-layout path resolution for the desktop app.
//!
//! Used both at runtime (to spawn the embedded Go sidecar and pass the local
//! ego-browser CLI path) and by `--print-resolution` so packaging smoke tests
//! can verify the installed directory layout without opening a window.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub sidecar_program: PathBuf,
    pub sidecar_found: bool,
    pub sidecar_source: &'static str,
    pub ego_browser: Option<PathBuf>,
    pub ego_source: &'static str,
}

fn exe_file_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_string()
    }
}

fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

fn look_in_path(name: &str, path_env: Option<&str>) -> Option<PathBuf> {
    let path_env = path_env?;
    for dir in std::env::split_paths(path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(name);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// macOS common install locations for the official ego-browser CLI.
#[cfg(target_os = "macos")]
fn platform_ego_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for app in [
        "ego-browser.app",
        "Ego Lite.app",
        "EgoLite.app",
        "ego-lite.app",
        "ego-lite-browser.app",
    ] {
        out.push(PathBuf::from("/Applications").join(app).join("Contents/MacOS/ego-browser"));
        if let Ok(home) = std::env::var("HOME") {
            out.push(
                PathBuf::from(&home)
                    .join("Applications")
                    .join(app)
                    .join("Contents/MacOS/ego-browser"),
            );
        }
    }
    for p in [
        "/usr/local/bin/ego-browser",
        "/opt/homebrew/bin/ego-browser",
    ] {
        out.push(PathBuf::from(p));
    }
    if let Ok(home) = std::env::var("HOME") {
        out.push(PathBuf::from(&home).join(".local/bin/ego-browser"));
        out.push(PathBuf::from(&home).join("bin/ego-browser"));
        out.push(PathBuf::from(&home).join(".volta/bin/ego-browser"));
        // nvm-installed global CLIs (common npm global location).
        let nvm = PathBuf::from(&home).join(".nvm/versions/node");
        if let Ok(entries) = std::fs::read_dir(&nvm) {
            let mut versions: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
            versions.sort();
            for dir in versions.into_iter().rev() {
                out.push(dir.join("bin/ego-browser"));
            }
        }
    }
    out
}

#[cfg(target_os = "windows")]
fn windows_ego_candidates(
    local: Option<&Path>,
    program_files: Option<&Path>,
    program_files_x86: Option<&Path>,
    appdata: Option<&Path>,
    home: Option<&Path>,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let names = ["ego-browser.exe"];
    if let Some(local) = local {
        for app in ["ego-browser", "EgoLite", "Ego Lite"] {
            for n in names {
                out.push(local.join("Programs").join(app).join(n));
            }
        }
        out.push(local.join("ego-browser").join("ego-browser.exe"));
    }
    for pf in [program_files, program_files_x86].into_iter().flatten() {
        for app in ["ego-browser", "EgoLite", "Ego Lite"] {
            for n in names {
                out.push(pf.join(app).join(n));
            }
        }
        // ego lite ships the CLI under its own application directory; Current
        // is a junction to the active version.
        out.push(
            pf.join("Citro Labs")
                .join("ego lite")
                .join("Application")
                .join("Current")
                .join("ego-browser.exe"),
        );
    }
    if let Some(appdata) = appdata {
        for n in names {
            out.push(appdata.join("npm").join(n));
        }
    }
    if let Some(home) = home {
        out.push(ego_lite_active_cli(&home));
        out.push(home.join(".local/bin/ego-browser.exe"));
    }
    out
}

#[cfg(target_os = "windows")]
fn platform_ego_candidates() -> Vec<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let program_files = std::env::var_os("ProgramFiles").map(PathBuf::from);
    let program_files_x86 = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from);
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    windows_ego_candidates(
        local.as_deref(),
        program_files.as_deref(),
        program_files_x86.as_deref(),
        appdata.as_deref(),
        home.as_deref(),
    )
}

/// Stable CLI shim shipped by ego lite on Windows. It is a reparse-point
/// directory that ego lite repoints to the active installed version, and it
/// is what ego lite adds to the user PATH.
#[cfg(target_os = "windows")]
fn ego_lite_active_cli(home: &Path) -> PathBuf {
    home.join(".local")
        .join("share")
        .join("ego")
        .join("active_version_dir")
        .join(exe_file_name("ego-browser"))
}

#[cfg(target_os = "windows")]
mod windows_path {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ,
        RRF_RT_REG_SZ,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Read one `Path` value straight from the registry. `RegGetValueW`
    /// expands REG_EXPAND_SZ (`%USERPROFILE%` etc.) when RRF_NOEXPAND is not
    /// set, so the result can be split with `std::env::split_paths`.
    fn read_registry_path(root: HKEY, subkey: &str) -> Option<String> {
        let subkey_w = wide(subkey);
        let value_w = wide("Path");
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
        let mut kind: u32 = 0;
        let mut bytes: u32 = 0;
        // First call asks for the required buffer size.
        let status = unsafe {
            RegGetValueW(
                root,
                subkey_w.as_ptr(),
                value_w.as_ptr(),
                flags,
                &mut kind,
                std::ptr::null_mut(),
                &mut bytes,
            )
        };
        if (status != ERROR_SUCCESS && status != ERROR_MORE_DATA) || bytes < 2 {
            return None;
        }
        let mut buffer = vec![0u16; (bytes as usize + 1) / 2];
        let mut bytes2 = (buffer.len() * 2) as u32;
        let status = unsafe {
            RegGetValueW(
                root,
                subkey_w.as_ptr(),
                value_w.as_ptr(),
                flags,
                &mut kind,
                buffer.as_mut_ptr().cast(),
                &mut bytes2,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let text = OsString::from_wide(&buffer);
        let text = text.to_string_lossy();
        let text = text.trim_end_matches('\0').trim();
        (!text.is_empty()).then(|| text.to_string())
    }

    /// The PATH a freshly started Explorer would hand to this app, even if
    /// the process that launched it (installer, long-lived Explorer, old
    /// terminal) still carries a stale environment.
    pub fn inherited_path_env() -> Option<String> {
        let mut parts = Vec::new();
        if let Ok(inherited) = std::env::var("PATH") {
            parts.push(inherited);
        }
        if let Some(user) = read_registry_path(HKEY_CURRENT_USER, "Environment") {
            parts.push(user);
        }
        if let Some(machine) = read_registry_path(
            HKEY_LOCAL_MACHINE,
            r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
        ) {
            parts.push(machine);
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(";"))
        }
    }
}

/// Process PATH, plus on Windows the registry PATH values so a stale
/// inherited environment cannot hide a freshly installed ego-browser CLI.
fn inherited_path_env() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        windows_path::inherited_path_env()
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::env::var("PATH").ok()
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn platform_ego_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        out.push(PathBuf::from(&home).join(".local/bin/ego-browser"));
        out.push(PathBuf::from(&home).join("bin/ego-browser"));
    }
    out
}

/// Resolve paths given an explicit executable path and environment values.
/// Kept pure so unit tests can exercise installed layouts on any host.
pub fn resolve_for_exe(
    exe: &Path,
    env_bin: Option<&str>,
    env_ego: Option<&str>,
    path_env: Option<&str>,
    extra_ego: &[PathBuf],
) -> Resolution {
    let exe_dir = exe.parent().unwrap_or_else(|| Path::new("."));
    let mut sidecar_program = exe_dir.join(exe_file_name("egomcp"));
    let mut sidecar_found = false;
    let mut sidecar_source = "sibling";

    if let Some(bin) = env_bin.map(str::trim).filter(|s| !s.is_empty()) {
        sidecar_program = PathBuf::from(bin);
        sidecar_found = is_executable_file(&sidecar_program);
        sidecar_source = "env";
    } else {
        let mut candidates: Vec<(PathBuf, &'static str)> = Vec::new();
        candidates.push((exe_dir.join(exe_file_name("egomcp")), "sibling"));
        // macOS .app bundle: Contents/MacOS/EgoLiteMCP -> Contents/Resources/egomcp
        if let Some(contents) = exe_dir.parent() {
            candidates.push((contents.join("Resources").join(exe_file_name("egomcp")), "bundle_resources"));
        }
        candidates.push((exe_dir.join("Resources").join(exe_file_name("egomcp")), "local_resources"));
        if let Some(found) = look_in_path(&exe_file_name("egomcp"), path_env) {
            candidates.push((found, "path"));
        }
        if let Some((path, source)) = candidates.into_iter().find(|(p, _)| is_executable_file(p)) {
            sidecar_program = path;
            sidecar_found = true;
            sidecar_source = source;
        }
    }

    let mut ego_browser: Option<PathBuf> = None;
    let mut ego_source = "not_found";
    if let Some(raw) = env_ego.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(raw);
        let resolved = if raw.contains('/') || raw.contains('\\') {
            p
        } else {
            look_in_path(raw, path_env).unwrap_or(p)
        };
        if is_executable_file(&resolved) || !resolved.is_absolute() {
            ego_browser = Some(resolved);
            ego_source = "env";
        }
    }
    if ego_browser.is_none() {
        let mut candidates: Vec<(PathBuf, &'static str)> = Vec::new();
        for p in extra_ego {
            candidates.push((p.clone(), "extra"));
        }
        candidates.push((exe_dir.join(exe_file_name("ego-browser")), "sibling"));
        if let Some(contents) = exe_dir.parent() {
            candidates.push((contents.join("Resources").join(exe_file_name("ego-browser")), "bundle_resources"));
        }
        if let Some(found) = look_in_path(&exe_file_name("ego-browser"), path_env) {
            candidates.push((found, "path"));
        }
        for p in platform_ego_candidates() {
            candidates.push((p, "platform"));
        }
        if let Some((path, source)) = candidates.into_iter().find(|(p, _)| is_executable_file(p)) {
            ego_browser = Some(path);
            ego_source = source;
        }
    }

    Resolution {
        sidecar_program,
        sidecar_found,
        sidecar_source,
        ego_browser,
        ego_source,
    }
}

/// Resolve using the current executable and process environment.
pub fn resolve_paths() -> Resolution {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("ego-lite-mcp-desktop"));
    let env_bin = std::env::var("EGOMCP_BIN").ok();
    let env_ego = std::env::var("EGOMCP_EGO_BROWSER_PATH").ok();
    let path_env = inherited_path_env();
    resolve_for_exe(
        &exe,
        env_bin.as_deref(),
        env_ego.as_deref(),
        path_env.as_deref(),
        &[],
    )
}

/// Print machine-readable resolution lines for packaging smoke tests.
pub fn print_resolution() {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("ego-lite-mcp-desktop"));
    let env_bin = std::env::var("EGOMCP_BIN").ok();
    let env_ego = std::env::var("EGOMCP_EGO_BROWSER_PATH").ok();
    let path_env = inherited_path_env();
    let r = resolve_for_exe(
        &exe,
        env_bin.as_deref(),
        env_ego.as_deref(),
        path_env.as_deref(),
        &[],
    );
    println!("exe={}", exe.display());
    println!("sidecar={}", r.sidecar_program.display());
    println!("sidecar_found={}", r.sidecar_found);
    println!("sidecar_source={}", r.sidecar_source);
    match &r.ego_browser {
        Some(p) => println!("ego_browser={}", p.display()),
        None => println!("ego_browser="),
    }
    println!("ego_browser_found={}", r.ego_browser.is_some());
    println!("ego_browser_source={}", r.ego_source);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn tmp_dir(name: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "egomcp-locate-{name}-{}-{}-{n}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, b"#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    // The real macOS `.app` layout has no `.exe` suffix on its inner
    // executables; only macOS can resolve that scenario as written.
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_app_bundle_and_path_ego_browser_resolution() {
        let base = tmp_dir("bundle");
        let app = base.join("Installed").join("EgoLiteMCP.app");
        let exe = app.join("Contents/MacOS").join(exe_file_name("EgoLiteMCP"));
        let embedded = app.join("Contents/Resources").join(exe_file_name("egomcp"));
        touch(&exe);
        touch(&embedded);
        let bindir = base.join("usr-local-bin");
        let ego = bindir.join(exe_file_name("ego-browser"));
        touch(&ego);

        let res = resolve_for_exe(
            &exe,
            None,
            None,
            Some(bindir.to_string_lossy().as_ref()),
            &[],
        );
        assert_eq!(res.sidecar_program, embedded);
        assert!(res.sidecar_found);
        assert_eq!(res.sidecar_source, "bundle_resources");
        assert_eq!(res.ego_browser.as_deref(), Some(ego.as_path()));
        assert_eq!(res.ego_source, "path");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn env_overrides_win_and_path_lookup_uses_platform_exe_names() {
        let base = tmp_dir("env-overrides");
        let pkg = base.join("EgoLiteMCP");
        let exe = pkg.join(exe_file_name("EgoLiteMCP"));
        touch(&exe);

        // A sibling sidecar and a PATH ego-browser exist, but explicit env
        // paths must win on every platform.
        let sibling_sidecar = pkg.join(exe_file_name("egomcp"));
        touch(&sibling_sidecar);
        let bindir = base.join("usr-local-bin");
        let path_ego = bindir.join(exe_file_name("ego-browser"));
        touch(&path_ego);

        let custom_side = base.join(exe_file_name("custom-egomcp"));
        let custom_ego = base.join(exe_file_name("custom-ego-browser"));
        touch(&custom_side);
        touch(&custom_ego);
        let res = resolve_for_exe(
            &exe,
            Some(custom_side.to_string_lossy().as_ref()),
            Some(custom_ego.to_string_lossy().as_ref()),
            Some(bindir.to_string_lossy().as_ref()),
            &[],
        );
        assert_eq!(res.sidecar_program, custom_side);
        assert!(res.sidecar_found);
        assert_eq!(res.sidecar_source, "env");
        assert_eq!(res.ego_browser.as_deref(), Some(custom_ego.as_path()));
        assert_eq!(res.ego_source, "env");

        // Without env overrides, the sibling sidecar wins and a bare
        // ego-browser name resolves via PATH.
        let res = resolve_for_exe(
            &exe,
            None,
            None,
            Some(bindir.to_string_lossy().as_ref()),
            &[],
        );
        assert_eq!(res.sidecar_program, sibling_sidecar);
        assert_eq!(res.sidecar_source, "sibling");
        assert_eq!(res.ego_browser.as_deref(), Some(path_ego.as_path()));
        assert_eq!(res.ego_source, "path");
        let _ = fs::remove_dir_all(&base);
    }

    // The pure resolver probes the macOS-style bundle resources location on
    // every host; use host-native executable names so the branch stays
    // covered on Windows/Linux too.
    #[test]
    fn bundle_resources_layout_resolves_platform_sidecar_name() {
        let base = tmp_dir("bundle-generic");
        let app = base.join("Installed").join("EgoLiteMCP.app");
        let exe = app
            .join("Contents")
            .join("MacOS")
            .join(exe_file_name("EgoLiteMCP"));
        let embedded = app
            .join("Contents")
            .join("Resources")
            .join(exe_file_name("egomcp"));
        touch(&exe);
        touch(&embedded);
        let res = resolve_for_exe(&exe, None, None, Some(""), &[]);
        assert_eq!(res.sidecar_program, embedded);
        assert!(res.sidecar_found);
        assert_eq!(res.sidecar_source, "bundle_resources");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn windows_package_dir_resolves_sibling_sidecar_and_path_ego() {
        let base = tmp_dir("winlayout");
        let pkg = base.join("EgoLiteMCP");
        let exe_name = if cfg!(windows) { "EgoLiteMCP.exe" } else { "EgoLiteMCP" };
        let egomcp_name = if cfg!(windows) { "egomcp.exe" } else { "egomcp" };
        let ego_name = if cfg!(windows) { "ego-browser.exe" } else { "ego-browser" };
        let exe = pkg.join(exe_name);
        let sidecar = pkg.join(egomcp_name);
        touch(&exe);
        touch(&sidecar);
        // Same-dir ego-browser is found as a sibling executable.
        let ego = pkg.join(ego_name);
        touch(&ego);
        let res = resolve_for_exe(&exe, None, None, Some(""), &[]);
        assert_eq!(res.sidecar_program, sidecar);
        assert_eq!(res.sidecar_source, "sibling");
        assert_eq!(res.ego_browser.as_deref(), Some(ego.as_path()));
        assert_eq!(res.ego_source, "sibling");
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_ego_lite_candidates_resolve_active_version_dir_and_current_app() {
        let base = tmp_dir("egolite");
        let exe = base.join("EgoLiteMCP").join("EgoLiteMCP.exe");
        touch(&exe);
        let home = base.join("home");
        let pf = base.join("pf");
        let active = ego_lite_active_cli(&home);
        touch(&active);
        let candidates = windows_ego_candidates(None, Some(&pf), None, None, Some(&home));
        assert!(candidates.contains(&active));
        assert!(
            candidates.contains(
                &pf.join("Citro Labs")
                    .join("ego lite")
                    .join("Application")
                    .join("Current")
                    .join("ego-browser.exe")
            )
        );
        let res = resolve_for_exe(&exe, None, None, Some(""), &candidates);
        assert_eq!(res.ego_browser.as_deref(), Some(active.as_path()));
        assert_eq!(res.ego_source, "extra");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn missing_ego_browser_is_reported_as_not_found() {
        let base = tmp_dir("empty");
        let exe = base.join(if cfg!(windows) { "EgoLiteMCP.exe" } else { "EgoLiteMCP" });
        touch(&exe);
        let res = resolve_for_exe(&exe, None, None, Some(""), &[]);
        assert!(!res.sidecar_found);
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            assert!(res.ego_browser.is_none());
            assert_eq!(res.ego_source, "not_found");
        }
        let _ = fs::remove_dir_all(&base);
    }
}
