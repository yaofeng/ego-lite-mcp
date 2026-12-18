//! Replaceable sidecar handle used by the desktop shell.
//!
//! The status poller and request actions always read the current sidecar from
//! the slot, so the "重新启动服务" action can spawn a fresh sidecar process with
//! the original config and swap it in atomically (old process is shut down
//! with the system.shutdown -> wait -> kill sequence).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::sidecar::{Sidecar, SidecarConfig, SidecarError};

pub struct SidecarSlot {
    config: SidecarConfig,
    current: Mutex<Arc<Sidecar>>,
    generation: AtomicU64,
}

impl SidecarSlot {
    pub fn new(config: SidecarConfig, initial: Arc<Sidecar>) -> Self {
        Self {
            config,
            current: Mutex::new(initial),
            generation: AtomicU64::new(1),
        }
    }

    pub fn config(&self) -> SidecarConfig {
        self.config.clone()
    }

    pub fn current(&self) -> Arc<Sidecar> {
        self.current.lock().unwrap().clone()
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Spawn a new sidecar with the saved config, swap it in (if spawn failed
    /// the previous sidecar remains current) and shut down the old process.
    pub fn restart(&self, grace: Duration) -> Result<(u64, Arc<Sidecar>), SidecarError> {
        // Retry briefly on transient ETXTBSY (common when re-executing a
        // script-based test double while the previous shell still has it open).
        let mut attempt = 0;
        let next = loop {
            match Sidecar::spawn(self.config.clone()) {
                Ok(sidecar) => break Arc::new(sidecar),
                Err(err)
                    if attempt < 10
                        && (err.raw_os_error() == Some(26)
                            || err.kind() == std::io::ErrorKind::ExecutableFileBusy) =>
                {
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(err) => return Err(SidecarError::Io(err.to_string())),
            }
        };
        let old = {
            let mut guard = self.current.lock().unwrap();
            std::mem::replace(&mut *guard, next.clone())
        };
        old.shutdown(grace);
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        Ok((generation, next))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicU64;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn fake_sidecar_script() -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "egomcp-slot-test-{}-{}.sh",
            std::process::id(),
            n
        ));
        let script = r#"#!/bin/sh
printf '%s\n' '{"v":1,"event":"service.started","seq":1,"data":{"version":"slot-test"}}'
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^.*"id":\([0-9][0-9]*\),"method".*$/\1/p')
  case "$line" in
    *'"method":"system.status"'*)
      printf '{"v":1,"id":%s,"ok":true,"result":{"version":"slot-test","pid":%s}}\n' "$id" "$$" ;;
    *'"method":"system.shutdown"'*)
      printf '{"v":1,"id":%s,"ok":true,"result":{"stopping":true}}\n' "$id"
      exit 0 ;;
    *) printf '{"v":1,"id":%s,"ok":true,"result":{}}\n' "$id" ;;
  esac
done
"#;
        fs::write(&path, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }

    #[test]
    fn restart_spawns_new_process_and_keeps_old_shut_down() {
        let script = fake_sidecar_script();
        let config = SidecarConfig::new("/bin/sh").arg(script.to_string_lossy().to_string());
        let initial = Arc::new(Sidecar::spawn(config.clone()).unwrap());
        let slot = SidecarSlot::new(config, initial);
        let old = slot.current();
        assert!(old.request("system.status", json!({})).is_ok());
        assert_eq!(slot.generation(), 1);

        let (generation, next) = slot.restart(Duration::from_millis(800)).expect("restart");
        assert_eq!(generation, 2);
        assert_eq!(slot.generation(), 2);
        assert!(Arc::ptr_eq(&slot.current(), &next));
        assert!(next.request("system.status", json!({})).is_ok());
        assert!(matches!(
            old.state(),
            crate::sidecar::SidecarState::Stopped { .. }
        ));
        // Old process handles are distinct.
        assert_ne!(old.pid(), next.pid());
        let _ = fs::remove_file(script);
    }

    #[test]
    fn failed_restart_keeps_current_sidecar() {
        let script = fake_sidecar_script();
        let good = SidecarConfig::new("/bin/sh").arg(script.to_string_lossy().to_string());
        let initial = Arc::new(Sidecar::spawn(good.clone()).unwrap());
        // Slot config points to a missing program to force spawn failure.
        let slot = SidecarSlot::new(
            SidecarConfig::new("/nonexistent/ego-lite-mcp-sidecar"),
            initial.clone(),
        );
        let err = match slot.restart(Duration::from_millis(100)) {
            Ok(_) => panic!("spawn should fail"),
            Err(err) => err,
        };
        assert!(matches!(err, SidecarError::Io(_)));
        assert_eq!(slot.generation(), 1);
        assert!(Arc::ptr_eq(&slot.current(), &initial));
        assert!(initial.request("system.status", json!({})).is_ok());
        let _ = fs::remove_file(script);
    }
}