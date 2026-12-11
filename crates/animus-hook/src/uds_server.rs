use std::fmt::Display;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::{thread, time::Duration};

use crate::policy_guard::{evaluate_sidecar_json, SidecarPolicyConfig, SidecarResponse};

pub const MAX_UDS_FRAME_BYTES: usize = 256 * 1024;
pub const DEFAULT_SERVER_IO_TIMEOUT_MS: u64 = 250;

#[derive(Debug, Clone)]
pub struct UdsServerConfig {
    pub max_frame_bytes: usize,
    pub io_timeout: Duration,
    pub policy: SidecarPolicyConfig,
}

impl Default for UdsServerConfig {
    fn default() -> Self {
        Self {
            max_frame_bytes: MAX_UDS_FRAME_BYTES,
            io_timeout: Duration::from_millis(DEFAULT_SERVER_IO_TIMEOUT_MS),
            policy: SidecarPolicyConfig::default(),
        }
    }
}

fn err_msg(ctx: &str, e: impl Display) -> String {
    format!("{ctx}: {e}")
}

pub fn write_frame<W: Write>(w: &mut W, payload: &[u8], max_bytes: usize) -> Result<(), String> {
    if payload.is_empty() || payload.len() > max_bytes {
        return Err(format!("frame payload out of bounds: {}", payload.len()));
    }
    let hdr = u32::try_from(payload.len())
        .map_err(|_| "frame length overflow".to_string())?
        .to_be_bytes();
    if payload.len() <= 4092 {
        let mut stack = [0u8; 4096];
        let total = 4 + payload.len();
        let (head, rest) = stack.split_at_mut(4);
        head.copy_from_slice(&hdr);
        if let Some(p) = rest.get_mut(..payload.len()) {
            p.copy_from_slice(payload);
        }
        if let Some(frame) = stack.get(..total) {
            w.write_all(frame).map_err(|e| err_msg("write frame", e))?;
        }
    } else {
        w.write_all(&hdr)
            .and_then(|()| w.write_all(payload))
            .map_err(|e| err_msg("write frame", e))?;
    }
    w.flush().map_err(|e| err_msg("flush frame", e))
}

fn read_frame_into<R: Read>(
    r: &mut R,
    max_bytes: usize,
    buf: &mut Vec<u8>,
) -> Result<bool, String> {
    let (mut hdr, mut nread) = ([0u8; 4], 0usize);
    while nread < 4 {
        let Some(dst) = hdr.get_mut(nread..) else {
            break;
        };
        match r.read(dst) {
            Ok(0) if nread == 0 => return Ok(false),
            Ok(0) => return Err("truncated frame length".into()),
            Ok(n) => nread += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(err_msg("read frame length", e)),
        }
    }
    let len = u32::from_be_bytes(hdr) as usize;
    if len == 0 || len > max_bytes {
        return Err(format!("frame length out of bounds: {len}"));
    }
    buf.resize(len, 0);
    r.read_exact(buf)
        .map_err(|e| err_msg("read frame payload", e))?;
    Ok(true)
}

pub fn read_frame<R: Read>(r: &mut R, max_bytes: usize) -> Result<Option<Vec<u8>>, String> {
    let mut buf = Vec::new();
    Ok(read_frame_into(r, max_bytes, &mut buf)?.then_some(buf))
}

pub fn bind_uds_listener(socket_path: &Path) -> Result<UnixListener, String> {
    match fs::symlink_metadata(socket_path) {
        Ok(m) if m.file_type().is_symlink() => return Err("refusing symlink socket path".into()),
        Ok(m) if m.file_type().is_socket() => {
            fs::remove_file(socket_path).map_err(|e| err_msg("remove stale socket", e))?;
        }
        Ok(_) => return Err("refusing non-socket path".into()),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(err_msg("inspect socket", e)),
    }
    let listener = UnixListener::bind(socket_path).map_err(|e| err_msg("bind uds", e))?;
    let perms = fs::Permissions::from_mode(0o600);
    fs::set_permissions(socket_path, perms).map_err(|e| err_msg("chmod uds", e))?;
    Ok(listener)
}

struct SocketCleanup<'a>(&'a Path);

impl Drop for SocketCleanup<'_> {
    fn drop(&mut self) {
        if fs::symlink_metadata(self.0).is_ok_and(|m| m.file_type().is_socket()) {
            let _ = fs::remove_file(self.0);
        }
    }
}

fn write_response(
    s: &mut UnixStream,
    resp: &SidecarResponse,
    max_bytes: usize,
    buf: &mut Vec<u8>,
) -> Result<(), String> {
    buf.clear();
    buf.extend_from_slice(&[0u8; 4]);
    serde_json::to_writer(&mut *buf, resp).map_err(|e| err_msg("encode response", e))?;
    let plen = buf.len().saturating_sub(4);
    if plen == 0 || plen > max_bytes {
        return Err(format!("response out of bounds: {plen}"));
    }
    let len = u32::try_from(plen).map_err(|_| "response length overflow".to_string())?;
    if let Some(h) = buf.get_mut(..4) {
        h.copy_from_slice(&len.to_be_bytes());
    }
    s.write_all(buf)
        .and_then(|()| s.flush())
        .map_err(|e| err_msg("write response", e))
}

fn handle_connection(mut stream: UnixStream, cfg: &UdsServerConfig, shutdown: &AtomicBool) {
    if stream.set_nonblocking(false).is_err()
        || stream.set_read_timeout(Some(cfg.io_timeout)).is_err()
        || stream.set_write_timeout(Some(cfg.io_timeout)).is_err()
    {
        return;
    }
    let (mut req_buf, mut resp_buf) = (Vec::with_capacity(4096), Vec::with_capacity(1024));
    while !shutdown.load(Ordering::Acquire) {
        match read_frame_into(&mut stream, cfg.max_frame_bytes, &mut req_buf) {
            Ok(false) => break,
            Ok(true) => {
                let resp = evaluate_sidecar_json(&req_buf, &cfg.policy);
                if write_response(&mut stream, &resp, cfg.max_frame_bytes, &mut resp_buf).is_err() {
                    break;
                }
            }
            Err(_) => {
                let deny = evaluate_sidecar_json(b"", &cfg.policy);
                let _ = write_response(&mut stream, &deny, cfg.max_frame_bytes, &mut resp_buf);
                break;
            }
        }
    }
}

pub fn serve_uds_with_shutdown(
    socket_path: &Path,
    cfg: UdsServerConfig,
    shutdown: Arc<AtomicBool>,
) -> Result<(), String> {
    let listener = bind_uds_listener(socket_path)?;
    let _cleanup = SocketCleanup(socket_path);
    listener
        .set_nonblocking(true)
        .map_err(|e| err_msg("set nonblocking", e))?;
    let mut backoff_us = 200u64;
    while !shutdown.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _)) => {
                backoff_us = 200;
                handle_connection(stream, &cfg, &shutdown);
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_micros(backoff_us));
                backoff_us = backoff_us.saturating_mul(2).min(2000);
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(err_msg("accept uds", e)),
        }
    }
    Ok(())
}

pub fn serve_uds(socket_path: &Path, cfg: UdsServerConfig) -> Result<(), String> {
    serve_uds_with_shutdown(socket_path, cfg, Arc::new(AtomicBool::new(false)))
}

pub struct UdsSidecarClient {
    stream: UnixStream,
    max_frame_bytes: usize,
}

impl UdsSidecarClient {
    pub fn connect(
        socket_path: &Path,
        timeout: Duration,
        max_frame_bytes: usize,
    ) -> Result<Self, String> {
        let meta = fs::symlink_metadata(socket_path).map_err(|e| err_msg("inspect socket", e))?;
        if meta.file_type().is_symlink() {
            return Err("refusing symlink socket path".into());
        }
        if !meta.file_type().is_socket() {
            return Err("target path is not a unix socket".into());
        }
        let stream = UnixStream::connect(socket_path).map_err(|e| err_msg("connect uds", e))?;
        stream
            .set_nonblocking(false)
            .map_err(|e| err_msg("set blocking", e))?;
        stream
            .set_read_timeout(Some(timeout))
            .map_err(|e| err_msg("set read timeout", e))?;
        stream
            .set_write_timeout(Some(timeout))
            .map_err(|e| err_msg("set write timeout", e))?;
        Ok(Self {
            stream,
            max_frame_bytes,
        })
    }

    pub fn evaluate(&mut self, req: &serde_json::Value) -> Result<SidecarResponse, String> {
        let payload = serde_json::to_vec(req).map_err(|e| err_msg("encode request", e))?;
        self.evaluate_raw(&payload)
    }

    pub fn evaluate_raw(&mut self, raw: &[u8]) -> Result<SidecarResponse, String> {
        write_frame(&mut self.stream, raw, self.max_frame_bytes)?;
        let resp = read_frame(&mut self.stream, self.max_frame_bytes)?
            .ok_or_else(|| "sidecar closed connection".to_string())?;
        serde_json::from_slice(&resp).map_err(|e| err_msg("decode response", e))
    }
}
