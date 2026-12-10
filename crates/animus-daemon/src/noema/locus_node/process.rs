use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use animus_core::fs_util::{ensure_private_dir, write_private_file};
use animus_core::profile::ensure_outside_repo;
use animus_protocol::{Channel, LocusRole};
use chrono::Utc;
use tokio::net::TcpListener;
use tokio::process::{Child, Command};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::http::build_locus_router;
use super::{LocusNodeRuntime, LocusRuntimeInit};
use crate::error::DaemonError;

pub(super) const MAX_LOCUS_ID_SEGMENT_BYTES: usize = 128;

pub enum LocusProcessHandle {
    HostPrimary,
    InProcessListener {
        shutdown_tx: watch::Sender<bool>,
        task: JoinHandle<()>,
    },
    OsSubprocess {
        pid: u32,
        child: Box<Child>,
        profile_dir: PathBuf,
    },
}

pub(super) struct OwnedProcessHandle(Option<LocusProcessHandle>);

impl OwnedProcessHandle {
    pub(super) fn new(handle: LocusProcessHandle) -> Self {
        Self(Some(handle))
    }

    pub(super) fn replace(&mut self, next: LocusProcessHandle) -> LocusProcessHandle {
        self.0
            .replace(next)
            .unwrap_or(LocusProcessHandle::HostPrimary)
    }
}

impl Drop for OwnedProcessHandle {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            match handle {
                LocusProcessHandle::HostPrimary => {}
                LocusProcessHandle::InProcessListener { shutdown_tx, task } => {
                    let _ = shutdown_tx.send(true);
                    task.abort();
                }
                LocusProcessHandle::OsSubprocess { mut child, .. } => {
                    let _ = child.start_kill();
                }
            }
        }
    }
}

impl LocusNodeRuntime {
    pub async fn start_in_process(init: LocusRuntimeInit) -> Result<Arc<Self>, DaemonError> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let local_addr = listener.local_addr()?;

        let mut init = init;
        init.bind_addr = Some(local_addr.to_string());
        init.pid = Some(std::process::id());
        let node = Self::new_primary(init);

        let router = build_locus_router(Arc::clone(&node));
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let locus_id_log = node.locus_id.clone();

        let task = tokio::spawn(async move {
            let server = axum::serve(listener, router).with_graceful_shutdown(async move {
                let _ = shutdown_rx.wait_for(|v| *v).await;
            });
            if let Err(err) = server.await {
                tracing::debug!(
                    locus_id = %locus_id_log,
                    error = %err,
                    "NOEMA locus TCP listener stopped"
                );
            }
        });

        node.process
            .lock()
            .await
            .replace(LocusProcessHandle::InProcessListener { shutdown_tx, task });
        Ok(node)
    }

    pub async fn start_os_subprocess(
        init: LocusRuntimeInit,
        parent_profile_dir: &Path,
        channel: Channel,
    ) -> Result<Arc<Self>, DaemonError> {
        let safe_locus_id = validate_locus_id_segment(&init.locus_id)?;
        let locus_profile = parent_profile_dir
            .join("noema")
            .join("loci")
            .join(safe_locus_id);
        ensure_outside_repo(&locus_profile, None)?;
        ensure_private_dir(&locus_profile)?;
        let run_dir = locus_profile.join("run");
        ensure_private_dir(&run_dir)?;
        let uds_path = run_dir.join("animus-daemon.sock");

        let bind_addr = allocate_free_loopback_addr().await?;
        let child_cfg = format!(
            "[channel]\nmode = \"{}\"\n\n[daemon]\nbind_addr = \"{}\"\n\n[a2a]\nenabled = false\n",
            channel.as_str(),
            bind_addr
        );
        let cfg_path = locus_profile.join("config.toml");
        if !cfg_path.exists() {
            write_private_file(&cfg_path, &child_cfg)?;
        }
        let (exe_path, is_multicall) = resolve_daemon_executable()?;

        let mut cmd = Command::new(&exe_path);
        if is_multicall {
            cmd.arg("daemon");
        }
        cmd.arg("--channel")
            .arg(channel.as_str())
            .arg("--profile-dir")
            .arg(&locus_profile)
            .arg("--bind-addr")
            .arg(bind_addr.to_string())
            .env("ANIMUS_NOEMA_LOCUS_ID", &init.locus_id)
            .env("ANIMUS_NOEMA_FIELD_ROOT_ID", &init.field_root_id)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        let child = cmd.spawn().map_err(|err| {
            DaemonError::Internal(format!(
                "failed to spawn OS locus subprocess '{}' ({}): {err}",
                init.locus_id,
                exe_path.display()
            ))
        })?;
        let pid = child.id().ok_or_else(|| {
            DaemonError::Internal(format!(
                "OS locus subprocess '{}' exited immediately before obtaining PID",
                init.locus_id
            ))
        })?;

        let mut init = init;
        init.bind_addr = Some(bind_addr.to_string());
        init.uds_path = Some(uds_path.to_string_lossy().into_owned());
        init.pid = Some(pid);
        let node = Self::new_primary(init);

        node.process
            .lock()
            .await
            .replace(LocusProcessHandle::OsSubprocess {
                pid,
                child: Box::new(child),
                profile_dir: locus_profile,
            });
        Ok(node)
    }

    pub async fn shutdown(&self) {
        let handle = self
            .process
            .lock()
            .await
            .replace(LocusProcessHandle::HostPrimary);

        match handle {
            LocusProcessHandle::HostPrimary => {}
            LocusProcessHandle::InProcessListener { shutdown_tx, task } => {
                let _ = shutdown_tx.send(true);
                let abort_handle = task.abort_handle();
                let drain = Duration::from_millis(750);
                if tokio::time::timeout(drain, task).await.is_err() {
                    abort_handle.abort();
                    tracing::debug!(
                        locus_id = %self.locus_id,
                        "in-process locus TCP shutdown drain elapsed"
                    );
                }
            }
            LocusProcessHandle::OsSubprocess {
                pid,
                mut child,
                profile_dir,
            } => {
                send_sigterm_safe(pid).await;
                let exited = tokio::time::timeout(Duration::from_millis(1500), child.wait()).await;
                if exited.is_err() {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                }
                let sock = profile_dir.join("run").join("animus-daemon.sock");
                let _ = tokio::fs::remove_file(&sock).await;
            }
        }

        {
            let mut st = self.state.write().await;
            st.role = LocusRole::Retired;
            st.healthy = false;
            st.last_heartbeat_at = Utc::now().to_rfc3339();
        }
        self.sessions.write().await.clear();
        self.session_order.lock().await.clear();
    }
}

pub(super) fn validate_locus_id_segment(locus_id: &str) -> Result<&str, DaemonError> {
    if locus_id.is_empty()
        || locus_id.len() > MAX_LOCUS_ID_SEGMENT_BYTES
        || matches!(locus_id, "." | "..")
        || locus_id.contains(['/', '\\', '%'])
        || locus_id.chars().any(char::is_control)
    {
        return Err(DaemonError::BadRequest(format!(
            "invalid locus_id path segment: '{locus_id}'"
        )));
    }
    Ok(locus_id)
}

pub(super) fn is_safe_signal_pid(pid: u32) -> bool {
    pid > 1 && pid <= i32::MAX as u32
}

async fn allocate_free_loopback_addr() -> Result<SocketAddr, DaemonError> {
    let probe = TcpListener::bind("127.0.0.1:0").await?;
    let addr = probe.local_addr()?;
    drop(probe);
    Ok(addr)
}

fn resolve_daemon_executable() -> Result<(PathBuf, bool), DaemonError> {
    if let Ok(explicit) = std::env::var("ANIMUS_DAEMON_BIN") {
        let path = PathBuf::from(explicit.trim());
        if path.is_file() {
            let is_multi = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n == "animus" || n == "animus.exe");
            return Ok((path, is_multi));
        }
    }

    let current = std::env::current_exe().map_err(|err| {
        DaemonError::Internal(format!("unable to resolve current executable: {err}"))
    })?;
    let name = current
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();

    if name == "animus" || name == "animus.exe" {
        return Ok((current, true));
    }
    if name == "animus-daemon" || name == "animus-daemon.exe" {
        return Ok((current, false));
    }

    let mut cursor = current.parent();
    for _ in 0..5 {
        let Some(dir) = cursor else { break };
        for (bin, is_multi) in [("animus-daemon", false), ("animus", true)] {
            let candidate = dir.join(bin);
            if candidate.is_file() {
                return Ok((candidate, is_multi));
            }
        }
        cursor = dir.parent();
    }

    Ok((current, false))
}

#[cfg(unix)]
async fn send_sigterm_safe(pid: u32) {
    if !is_safe_signal_pid(pid) {
        return;
    }
    let mut cmd = Command::new("kill");
    cmd.arg("-TERM")
        .arg("--")
        .arg(pid.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let _ = tokio::time::timeout(Duration::from_secs(2), cmd.status()).await;
}

#[cfg(not(unix))]
async fn send_sigterm_safe(pid: u32) {
    let _ = is_safe_signal_pid(pid);
}
