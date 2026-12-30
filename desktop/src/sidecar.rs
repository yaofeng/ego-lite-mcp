//! Parent-side manager for the Go `egomcp` sidecar process.
//!
//! The desktop GUI spawns the sidecar with piped stdin/stdout and speaks
//! NDJSON over those pipes. Stderr is inherited so sidecar logs stay visible
//! in the terminal / unified log. On Windows the sidecar is created with
//! `CREATE_NO_WINDOW`: the release GUI is a windows-subsystem executable, so
//! spawning the console `egomcp.exe` would otherwise pop up a command-line
//! window on every launch. When the GUI dies (even `SIGKILL`), the kernel
//! closes the stdin pipe; the sidecar notices EOF and exits on its own, which
//! is verified by the Go sidecar tests and the S1 retest script.

use crate::ipc::{self, Event, Incoming, IpcError, Request, Response};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// How long a single request waits for its response by default.
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// How long `profiles.create` waits for its response. The Go side runs the
/// runtime `createProfile` call with a 15s deadline, so the desktop must wait
/// longer than that (plus IPC/startup headroom) instead of timing out at the
/// 5s default and losing the late response.
pub const PROFILE_CREATE_REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone)]
pub struct SidecarConfig {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

impl SidecarConfig {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
        }
    }

    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }
}

/// Hide the console window the Go sidecar would otherwise open on Windows.
///
/// `CREATE_NO_WINDOW` still gives the sidecar an (invisible) console, so any
/// console children it launches — such as `ego-browser nodejs` — inherit that
/// hidden console instead of popping up their own windows.
#[cfg(windows)]
fn hide_sidecar_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_sidecar_console(_command: &mut Command) {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidecarState {
    Running,
    Stopped { reason: String },
}

#[derive(Debug, Clone, PartialEq)]
pub enum SidecarError {
    NotRunning,
    Io(String),
    Timeout,
    Remote(IpcError),
    Protocol(String),
}

impl fmt::Display for SidecarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SidecarError::NotRunning => write!(f, "sidecar is not running"),
            SidecarError::Io(msg) => write!(f, "sidecar IO error: {msg}"),
            SidecarError::Timeout => write!(f, "sidecar request timed out"),
            SidecarError::Remote(err) => write!(f, "{}: {}", err.code, err.message),
            SidecarError::Protocol(msg) => write!(f, "sidecar protocol error: {msg}"),
        }
    }
}

impl std::error::Error for SidecarError {}

/// Handle to one running sidecar child process.
pub struct Sidecar {
    child: Arc<Mutex<Option<Child>>>,
    stdin: Mutex<Option<ChildStdin>>,
    pending: Arc<Mutex<HashMap<u64, Sender<Result<Value, SidecarError>>>>>,
    next_id: AtomicU64,
    state: Arc<Mutex<SidecarState>>,
    events: Mutex<Option<Receiver<Event>>>,
    reader: Mutex<Option<JoinHandle<()>>>,
}

impl Sidecar {
    /// Spawn the sidecar process and start the stdout reader thread.
    pub fn spawn(config: SidecarConfig) -> std::io::Result<Self> {
        let mut command = Command::new(&config.program);
        command.args(&config.args);
        for (key, value) in &config.env {
            command.env(key, value);
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        hide_sidecar_console(&mut command);
        let mut child = command.spawn()?;
        let stdin = child.stdin.take().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::Other, "sidecar stdin was not piped")
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::Other, "sidecar stdout was not piped")
        })?;

        let child = Arc::new(Mutex::new(Some(child)));
        let pending: Arc<Mutex<HashMap<u64, Sender<Result<Value, SidecarError>>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let state = Arc::new(Mutex::new(SidecarState::Running));
        let (event_tx, event_rx) = mpsc::channel::<Event>();

        let reader = {
            let child = child.clone();
            let pending = pending.clone();
            let state = state.clone();
            thread::spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut buffer = String::new();
                loop {
                    buffer.clear();
                    match reader.read_line(&mut buffer) {
                        Ok(0) => break,
                        Ok(_) => {
                            let line = buffer.trim();
                            if line.is_empty() {
                                continue;
                            }
                            match ipc::parse_line(line) {
                                Ok(Incoming::Response(response)) => {
                                    let waiter = pending.lock().unwrap().remove(&response.id);
                                    if let Some(tx) = waiter {
                                        let _ = tx.send(response_into_result(response));
                                    }
                                }
                                Ok(Incoming::Event(event)) => {
                                    let _ = event_tx.send(event);
                                }
                                Err(err) => {
                                    eprintln!("sidecar: ignored malformed frame: {err}; line={line}");
                                }
                            }
                        }
                        Err(err) => {
                            eprintln!("sidecar: stdout read error: {err}");
                            break;
                        }
                    }
                }
                // stdout closed: the sidecar is gone (clean exit, crash, or kill).
                let reason = {
                    let mut guard = child.lock().unwrap();
                    match guard.as_mut() {
                        Some(child) => match child.try_wait() {
                            Ok(Some(status)) => format!("sidecar exited ({status})"),
                            Ok(None) => "sidecar stdout closed".to_string(),
                            Err(err) => format!("sidecar wait error ({err})"),
                        },
                        None => "sidecar exited".to_string(),
                    }
                };
                mark_stopped(&state, reason);
                let waiters: Vec<_> = pending
                    .lock()
                    .unwrap()
                    .drain()
                    .map(|(_, tx)| tx)
                    .collect();
                for tx in waiters {
                    let _ = tx.send(Err(SidecarError::NotRunning));
                }
            })
        };

        Ok(Sidecar {
            child,
            stdin: Mutex::new(Some(stdin)),
            pending,
            next_id: AtomicU64::new(0),
            state,
            events: Mutex::new(Some(event_rx)),
            reader: Mutex::new(Some(reader)),
        })
    }

    /// Take the single event receiver. Only the first call returns `Some`.
    pub fn take_events(&self) -> Option<Receiver<Event>> {
        self.events.lock().unwrap().take()
    }

    /// Current lifecycle state.
    pub fn state(&self) -> SidecarState {
        self.state.lock().unwrap().clone()
    }

    /// True while the sidecar child has not been observed exiting.
    pub fn is_running(&self) -> bool {
        matches!(self.state(), SidecarState::Running)
    }

    /// OS process id of the sidecar, if still known.
    pub fn pid(&self) -> Option<u32> {
        let guard = self.child.lock().unwrap();
        guard.as_ref().map(|child| child.id())
    }

    /// Send a request and wait up to [`DEFAULT_REQUEST_TIMEOUT`].
    pub fn request(&self, method: &str, params: Value) -> Result<Value, SidecarError> {
        self.request_timeout(method, params, DEFAULT_REQUEST_TIMEOUT)
    }

    /// Send a request and wait up to `timeout` for the matching response.
    pub fn request_timeout(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, SidecarError> {
        if !self.is_running() {
            return Err(SidecarError::NotRunning);
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = mpsc::channel();
        self.pending.lock().unwrap().insert(id, tx);

        let request = Request {
            v: ipc::IPC_VERSION,
            id,
            method: method.to_string(),
            params,
        };
        let line = match ipc::encode_request_line(&request) {
            Ok(line) => line,
            Err(err) => {
                self.pending.lock().unwrap().remove(&id);
                return Err(SidecarError::Protocol(err.to_string()));
            }
        };

        {
            let mut guard = self.stdin.lock().unwrap();
            let Some(stdin) = guard.as_mut() else {
                self.pending.lock().unwrap().remove(&id);
                return Err(SidecarError::NotRunning);
            };
            if let Err(err) = stdin
                .write_all(line.as_bytes())
                .and_then(|_| stdin.flush())
            {
                self.pending.lock().unwrap().remove(&id);
                return Err(SidecarError::Io(err.to_string()));
            }
        }

        match rx.recv_timeout(timeout) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.pending.lock().unwrap().remove(&id);
                Err(SidecarError::Timeout)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(SidecarError::NotRunning),
        }
    }

    /// Ask the sidecar to stop, wait up to `grace`, then kill it if needed.
    /// Closing stdin happens last so a hung sidecar still sees EOF.
    pub fn shutdown(&self, grace: Duration) {
        if self.is_running() {
            let request_grace = Duration::from_secs(2).min(grace);
            let _ = self.request_timeout("system.shutdown", Value::Object(Default::default()), request_grace);
            let deadline = Instant::now() + grace;
            loop {
                let exited = {
                    let mut guard = self.child.lock().unwrap();
                    match guard.as_mut() {
                        Some(child) => match child.try_wait() {
                            Ok(Some(_)) => true,
                            Ok(None) => false,
                            Err(_) => true,
                        },
                        None => true,
                    }
                };
                if exited || Instant::now() >= deadline {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
            {
                let mut guard = self.child.lock().unwrap();
                if let Some(child) = guard.as_mut() {
                    if matches!(child.try_wait(), Ok(None)) {
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                }
            }
        }
        // Drop the stdin handle so a lingering sidecar still receives EOF.
        self.stdin.lock().unwrap().take();
        mark_stopped(&self.state, "shutdown requested by desktop".to_string());
    }

    /// Wait until the state becomes Stopped or `timeout` elapses.
    pub fn wait_stopped(&self, timeout: Duration) -> Option<SidecarState> {
        let deadline = Instant::now() + timeout;
        loop {
            let state = self.state();
            if matches!(state, SidecarState::Stopped { .. }) {
                return Some(state);
            }
            if Instant::now() >= deadline {
                return None;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Sidecar {
    fn drop(&mut self) {
        self.shutdown(Duration::from_millis(800));
        if let Some(reader) = self.reader.lock().unwrap().take() {
            let _ = reader.join();
        }
    }
}

fn mark_stopped(state: &Arc<Mutex<SidecarState>>, reason: String) {
    let mut guard = state.lock().unwrap();
    if matches!(*guard, SidecarState::Running) {
        *guard = SidecarState::Stopped { reason };
    }
}

fn response_into_result(response: Response) -> Result<Value, SidecarError> {
    if response.ok {
        Ok(response.result.unwrap_or(Value::Null))
    } else {
        Err(SidecarError::Remote(response.error.unwrap_or_else(|| IpcError {
            field: None,
            code: "unknown_error".to_string(),
            message: "sidecar returned ok=false without an error object".to_string(),
        })))
    }
}

// The test doubles below are POSIX shell scripts driven through /bin/sh, so
// they only run on Unix. On Windows the sidecar request/response, exit and
// shutdown paths are exercised against the real Go backend by
// tests/real_sidecar_workspaces.rs, and app.rs has cmd.exe-based root tests.
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use std::path::PathBuf;

    static SCRIPT_COUNTER: AtomicU64 = AtomicU64::new(0);
    // Windows mock scripts run under Windows PowerShell, which has a
    // noticeably slower cold start than /bin/sh.
    const START_EVENT_TIMEOUT: Duration = Duration::from_secs(10);

    fn write_script(contents: &str) -> PathBuf {
        let n = SCRIPT_COUNTER.fetch_add(1, Ordering::SeqCst);
        let extension = if cfg!(windows) { "ps1" } else { "sh" };
        let path = std::env::temp_dir().join(format!(
            "egomcp-sidecar-test-{}-{}.{}",
            std::process::id(),
            n,
            extension
        ));
        fs::write(&path, contents).expect("write fake sidecar script");
        path
    }

    /// Spawn a mock sidecar script with a host-native interpreter.
    #[cfg(not(windows))]
    fn spawn_script(script: &std::path::Path) -> Sidecar {
        Sidecar::spawn(SidecarConfig::new("/bin/sh").arg(script.to_string_lossy().into_owned()))
            .expect("spawn fake sidecar")
    }

    /// Windows has no `/bin/sh`; drive the mock with the in-box Windows
    /// PowerShell so spawn/request/response/timeout/shutdown stay covered on
    /// Windows without extra binaries or crates.
    #[cfg(windows)]
    fn spawn_script(script: &std::path::Path) -> Sidecar {
        Sidecar::spawn(
            SidecarConfig::new("powershell.exe")
                .arg("-NoLogo")
                .arg("-NoProfile")
                .arg("-NonInteractive")
                .arg("-ExecutionPolicy")
                .arg("Bypass")
                .arg("-File")
                .arg(script.to_string_lossy().into_owned()),
        )
        .expect("spawn fake sidecar")
    }

    #[cfg(not(windows))]
    const ECHO_SIDECAR: &str = r#"#!/bin/sh
printf '%s\n' '{"v":1,"event":"service.started","seq":1,"data":{"version":"test-0.1"}}'
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^.*"id":\([0-9][0-9]*\),"method".*$/\1/p')
  case "$line" in
    *'"method":"system.status"'*)
      printf '{"v":1,"id":%s,"ok":true,"result":{"version":"test-0.1","pid":1}}\n' "$id" ;;
    *'"method":"system.fail"'*)
      printf '{"v":1,"id":%s,"ok":false,"error":{"code":"boom","message":"simulated failure"}}\n' "$id" ;;
    *'"method":"system.shutdown"'*)
      printf '{"v":1,"id":%s,"ok":true,"result":{"stopping":true}}\n' "$id"
      exit 0 ;;
    *)
      printf '{"v":1,"id":%s,"ok":true,"result":{"echoed":true}}\n' "$id" ;;
  esac
done
"#;

    #[cfg(windows)]
    const ECHO_SIDECAR: &str = r#"$out = [Console]::Out
$out.WriteLine('{"v":1,"event":"service.started","seq":1,"data":{"version":"test-0.1"}}')
$out.Flush()
while ($true) {
    $line = [Console]::In.ReadLine()
    if ($null -eq $line) { break }
    if ([string]::IsNullOrWhiteSpace($line)) { continue }
    try { $req = $line | ConvertFrom-Json } catch { continue }
    $id = $req.id
    switch ($req.method) {
        'system.status' {
            $out.WriteLine('{"v":1,"id":' + $id + ',"ok":true,"result":{"version":"test-0.1","pid":1}}')
        }
        'system.fail' {
            $out.WriteLine('{"v":1,"id":' + $id + ',"ok":false,"error":{"code":"boom","message":"simulated failure"}}')
        }
        'system.shutdown' {
            $out.WriteLine('{"v":1,"id":' + $id + ',"ok":true,"result":{"stopping":true}}')
            $out.Flush()
            exit 0
        }
        default {
            $out.WriteLine('{"v":1,"id":' + $id + ',"ok":true,"result":{"echoed":true}}')
        }
    }
    $out.Flush()
}
"#;

    #[cfg(not(windows))]
    const STUBBORN_SIDECAR: &str = r#"#!/bin/sh
printf '%s\n' '{"v":1,"event":"service.started","seq":1,"data":{}}'
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^.*"id":\([0-9][0-9]*\),"method".*$/\1/p')
  case "$line" in
    *'"method":"system.shutdown"'*)
      printf '{"v":1,"id":%s,"ok":true,"result":{"stopping":true}}\n' "$id" ;;
    *)
      printf '{"v":1,"id":%s,"ok":true,"result":{}}\n' "$id" ;;
  esac
done
while :; do sleep 1; done
"#;

    #[cfg(windows)]
    const STUBBORN_SIDECAR: &str = r#"$out = [Console]::Out
$out.WriteLine('{"v":1,"event":"service.started","seq":1,"data":{}}')
$out.Flush()
while ($true) {
    $line = [Console]::In.ReadLine()
    if ($null -eq $line) { break }
    if ([string]::IsNullOrWhiteSpace($line)) { continue }
    try { $req = $line | ConvertFrom-Json } catch { continue }
    $id = $req.id
    if ($req.method -eq 'system.shutdown') {
        $out.WriteLine('{"v":1,"id":' + $id + ',"ok":true,"result":{"stopping":true}}')
    } else {
        $out.WriteLine('{"v":1,"id":' + $id + ',"ok":true,"result":{}}')
    }
    $out.Flush()
}
while ($true) { Start-Sleep -Seconds 1 }
"#;

    #[cfg(not(windows))]
    const EXIT_EARLY_SIDECAR: &str = r#"#!/bin/sh
printf '%s\n' '{"v":1,"event":"service.started","seq":1,"data":{}}'
sleep 0.2
exit 3
"#;

    #[cfg(windows)]
    const EXIT_EARLY_SIDECAR: &str = r#"$out = [Console]::Out
$out.WriteLine('{"v":1,"event":"service.started","seq":1,"data":{}}')
$out.Flush()
Start-Sleep -Milliseconds 200
exit 3
"#;

    #[cfg(not(windows))]
    const SILENT_SIDECAR: &str = r#"#!/bin/sh
printf '%s\n' '{"v":1,"event":"service.started","seq":1,"data":{}}'
while IFS= read -r line; do
  : # ignore every request and never reply
done
"#;

    #[cfg(windows)]
    const SILENT_SIDECAR: &str = r#"$out = [Console]::Out
$out.WriteLine('{"v":1,"event":"service.started","seq":1,"data":{}}')
$out.Flush()
while ($null -ne [Console]::In.ReadLine()) {
    # ignore every request and never reply
}
"#;

    #[test]
    fn request_response_event_and_shutdown() {
        let script = write_script(ECHO_SIDECAR);
        let sidecar = spawn_script(&script);
        let events = sidecar.take_events().expect("event receiver");
        let started = events.recv_timeout(START_EVENT_TIMEOUT).expect("started event");
        assert_eq!(started.event, "service.started");
        assert_eq!(started.seq, 1);
        assert_eq!(started.data.unwrap()["version"], "test-0.1");

        let status = sidecar
            .request("system.status", json!({}))
            .expect("status ok");
        assert_eq!(status["version"], "test-0.1");

        let echoed = sidecar
            .request("system.echo", json!({"x": 1}))
            .expect("echo ok");
        assert_eq!(echoed["echoed"], true);

        let err = sidecar
            .request("system.fail", json!({}))
            .expect_err("system.fail must fail");
        match err {
            SidecarError::Remote(remote) => {
                assert_eq!(remote.code, "boom");
                assert_eq!(remote.message, "simulated failure");
            }
            other => panic!("expected Remote error, got {other:?}"),
        }

        let shutdown = sidecar
            .request("system.shutdown", json!({}))
            .expect("shutdown ok");
        assert_eq!(shutdown["stopping"], true);
        let state = sidecar
            .wait_stopped(Duration::from_secs(2))
            .expect("sidecar should stop");
        assert!(matches!(state, SidecarState::Stopped { .. }));
        assert!(!sidecar.is_running());
        assert!(sidecar.request("system.status", json!({})).is_err());
        let _ = fs::remove_file(script);
    }

    #[test]
    fn exit_detection_marks_stopped_and_resolves_pending() {
        let script = write_script(EXIT_EARLY_SIDECAR);
        let sidecar = spawn_script(&script);
        let events = sidecar.take_events().expect("event receiver");
        let started = events.recv_timeout(START_EVENT_TIMEOUT).expect("started event");
        assert_eq!(started.event, "service.started");

        let result = sidecar.request_timeout("system.status", json!({}), Duration::from_secs(3));
        assert!(
            matches!(result, Err(SidecarError::NotRunning)),
            "expected NotRunning after sidecar exit, got {result:?}"
        );
        let state = sidecar
            .wait_stopped(Duration::from_secs(2))
            .expect("state should become Stopped");
        match state {
            SidecarState::Stopped { reason } => assert!(!reason.is_empty()),
            other => panic!("expected Stopped, got {other:?}"),
        }
        let _ = fs::remove_file(script);
    }

    #[test]
    fn request_timeout_is_reported() {
        let script = write_script(SILENT_SIDECAR);
        let sidecar = spawn_script(&script);
        let events = sidecar.take_events().expect("event receiver");
        let _ = events.recv_timeout(START_EVENT_TIMEOUT).expect("started event");

        let result = sidecar.request_timeout("system.status", json!({}), Duration::from_millis(150));
        assert_eq!(result, Err(SidecarError::Timeout));
        assert!(sidecar.is_running());

        sidecar.shutdown(Duration::from_millis(250));
        assert!(!sidecar.is_running());
        let _ = fs::remove_file(script);
    }

    #[test]
    fn shutdown_force_kills_stubborn_sidecar() {
        let script = write_script(STUBBORN_SIDECAR);
        let sidecar = spawn_script(&script);
        let events = sidecar.take_events().expect("event receiver");
        let _ = events.recv_timeout(START_EVENT_TIMEOUT).expect("started event");

        let start = Instant::now();
        sidecar.shutdown(Duration::from_millis(400));
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_secs(3),
            "shutdown took too long: {elapsed:?}"
        );
        assert!(!sidecar.is_running());
        // The child was reaped by the force-kill path.
        let mut guard = sidecar.child.lock().unwrap();
        let child = guard.as_mut().expect("child handle");
        assert!(matches!(child.try_wait(), Ok(Some(_))));
        let _ = fs::remove_file(script);
    }
}
