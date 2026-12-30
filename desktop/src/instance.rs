//! Single-instance guard for the desktop app.
//!
//! A lock file holds the PID of the running GUI. On startup a second launch
//! sees an existing live PID and exits without spawning another sidecar; a
//! stale lock file (dead PID) is removed and acquired.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcquireError {
    AlreadyRunning(u32),
    Io(String),
}

impl std::fmt::Display for AcquireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AcquireError::AlreadyRunning(pid) => {
                write!(f, "another EgoLite MCP desktop instance is already running (pid {pid})")
            }
            AcquireError::Io(msg) => write!(f, "single-instance lock error: {msg}"),
        }
    }
}

impl std::error::Error for AcquireError {}

/// Held for the lifetime of the desktop process; removes the lock file on drop.
#[derive(Debug)]
pub struct SingleInstance {
    path: PathBuf,
    pid: u32,
}

impl SingleInstance {
    pub fn default_lock_path() -> PathBuf {
        if let Ok(path) = std::env::var("EGOMCP_DESKTOP_LOCK") {
            if !path.trim().is_empty() {
                return PathBuf::from(path);
            }
        }
        if let Ok(dir) = std::env::var("EGOMCP_DATA_DIR") {
            if !dir.trim().is_empty() {
                return PathBuf::from(dir).join("desktop.lock");
            }
        }
        std::env::temp_dir().join("ego-lite-mcp-desktop.lock")
    }

    /// Acquire the lock at `path`. Stale locks whose PID is no longer alive are
    /// reclaimed automatically.
    pub fn acquire(path: impl AsRef<Path>) -> Result<Self, AcquireError> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| AcquireError::Io(format!("create lock directory: {e}")))?;
        }
        let pid = std::process::id();
        for _ in 0..2 {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    if let Err(err) = writeln!(file, "{pid}") {
                        let _ = fs::remove_file(&path);
                        return Err(AcquireError::Io(format!("write lock file: {err}")));
                    }
                    return Ok(Self { path, pid });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    let existing = fs::read_to_string(&path)
                        .ok()
                        .and_then(|s| s.trim().parse::<u32>().ok());
                    if let Some(existing_pid) = existing {
                        if existing_pid == pid || process_alive(existing_pid) {
                            return Err(AcquireError::AlreadyRunning(existing_pid));
                        }
                    }
                    let _ = fs::remove_file(&path);
                }
                Err(err) => return Err(AcquireError::Io(format!("create lock file: {err}"))),
            }
        }
        Err(AcquireError::Io("could not acquire single-instance lock".into()))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        let owned = fs::read_to_string(&self.path)
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            == Some(self.pid);
        if owned {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        if Path::new("/proc").is_dir() {
            return Path::new("/proc").join(pid.to_string()).exists();
        }
        std::process::Command::new("kill")
            .arg("-0")
            .arg(pid.to_string())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
    #[cfg(windows)]
    {
        windows_process_alive(pid)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        false
    }
}

/// Windows check for a live instance of *this* app.
///
/// A bare "PID exists" test misfires after a crash, blue screen or reboot:
/// the stale lock keeps the old PID on disk and Windows later reuses that PID
/// for an unrelated process, so every launch would exit as "already running".
/// Verify the process image name instead. Querying the image directly also
/// avoids spawning `tasklist`, which would flash a console window for the
/// GUI-subsystem desktop build.
#[cfg(windows)]
fn windows_process_alive(pid: u32) -> bool {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::Path;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };

    let Some(expected) = std::env::current_exe()
        .ok()
        .and_then(|path| path.file_name().map(|name| name.to_string_lossy().into_owned()))
    else {
        return false;
    };
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut buffer = vec![0u16; 1024];
        let mut length = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut length);
        let _ = CloseHandle(handle);
        if ok == 0 || length == 0 {
            return false;
        }
        let image = OsString::from_wide(&buffer[..length as usize]);
        Path::new(&image)
            .file_name()
            .map(|name| name.to_string_lossy().eq_ignore_ascii_case(&expected))
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_lock(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "egomcp-instance-test-{}-{}-{}.lock",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn second_instance_is_rejected_with_pid() {
        let path = temp_lock("second");
        let first = SingleInstance::acquire(&path).expect("first lock");
        assert_eq!(fs::read_to_string(&path).unwrap().trim(), std::process::id().to_string());
        match SingleInstance::acquire(&path) {
            Err(AcquireError::AlreadyRunning(pid)) => assert_eq!(pid, std::process::id()),
            other => panic!("expected AlreadyRunning, got {other:?}"),
        }
        drop(first);
        assert!(!path.exists(), "lock removed on drop");
        let again = SingleInstance::acquire(&path).expect("reacquire after drop");
        drop(again);
        assert!(!path.exists());
    }

    #[test]
    fn stale_lock_with_dead_pid_is_reclaimed() {
        let path = temp_lock("stale");
        // A very large PID that cannot be alive on supported platforms.
        fs::write(&path, "4000000\n").unwrap();
        let guard = SingleInstance::acquire(&path).expect("stale lock reclaimed");
        assert_eq!(fs::read_to_string(&path).unwrap().trim(), std::process::id().to_string());
        assert_eq!(guard.path(), path.as_path());
        drop(guard);
        assert!(!path.exists());
    }

    #[test]
    fn corrupt_lock_is_reclaimed() {
        let path = temp_lock("corrupt");
        fs::write(&path, "not-a-pid").unwrap();
        let guard = SingleInstance::acquire(&path).expect("corrupt lock reclaimed");
        drop(guard);
        assert!(!path.exists());
    }

    #[cfg(windows)]
    #[test]
    fn own_process_is_reported_alive() {
        assert!(process_alive(std::process::id()));
    }

    #[cfg(windows)]
    #[test]
    fn unrelated_live_pid_does_not_block_lock_acquire() {
        // PID reuse after a reboot/BSOD: the stale lock points at a live
        // process whose image is not EgoLiteMCP.exe. That must not count as
        // another running instance.
        let mut child = std::process::Command::new("ping")
            .args(["-n", "20", "127.0.0.1"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn helper process");
        let path = temp_lock("unrelated-pid");
        fs::write(&path, format!("{}\n", child.id())).unwrap();
        let guard =
            SingleInstance::acquire(&path).expect("unrelated PID must not block lock acquire");
        assert_eq!(
            fs::read_to_string(&path).unwrap().trim(),
            std::process::id().to_string()
        );
        drop(guard);
        let _ = child.kill();
        let _ = child.wait();
    }
}
