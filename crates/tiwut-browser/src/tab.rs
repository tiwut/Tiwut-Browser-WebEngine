use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tiwut_gfx::DecodedImage;
use tiwut_ipc::BrowserToRenderer;
use tiwut_platform::ipc::UnixIpcSocket;
use tiwut_platform::paths::renderer_binary_path;
use tiwut_platform::shm::SharedMemory;

unsafe extern "C" {
    fn tiwut_send_bytes_with_fd(sock_fd: i32, buf: *const u8, len: usize, attach_fd: i32) -> i32;
}

const FRAME_MAGIC: u32 = 0x5457_4950;

/// Thread-safe outbound IPC sender to a sandboxed `tiwut-renderer` worker.
#[derive(Clone)]
pub struct IpcSender {
    fd: RawFd,
    lock: Arc<Mutex<()>>,
    closed: Arc<AtomicBool>,
}

impl IpcSender {
    pub fn new(fd: RawFd) -> Self {
        Self {
            fd,
            lock: Arc::new(Mutex::new(())),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn mark_closed(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    pub fn send(&self, msg: &BrowserToRenderer, attach_fd: Option<RawFd>) {
        if self.closed.load(Ordering::SeqCst) {
            return;
        }
        let payload = msg.encode();
        let has_fd: u32 = if attach_fd.is_some() { 1 } else { 0 };
        let mut packet = Vec::with_capacity(12 + payload.len());
        packet.extend_from_slice(&FRAME_MAGIC.to_le_bytes());
        packet.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        packet.extend_from_slice(&has_fd.to_le_bytes());
        packet.extend_from_slice(&payload);

        let _guard = self.lock.lock().unwrap();
        if self.closed.load(Ordering::SeqCst) {
            return;
        }
        let mut offset = 0usize;
        let mut fd_to_send = attach_fd.unwrap_or(-1);
        while offset < packet.len() {
            let chunk = &packet[offset..];
            let rc = unsafe {
                tiwut_send_bytes_with_fd(self.fd, chunk.as_ptr(), chunk.len(), fd_to_send)
            };
            if rc > 0 {
                offset += rc as usize;
                fd_to_send = -1;
            } else if rc == -2 {
                std::thread::yield_now();
            } else {
                break;
            }
        }
    }
}

pub struct Tab {
    pub id: u64,
    pub child: Child,
    pub sender: IpcSender,
    pub shm: Option<SharedMemory>,
    pub frame_copy: Vec<u8>,
    pub fb_w: u32,
    pub fb_h: u32,

    pub title: String,
    pub url: String,
    pub is_tls: bool,
    pub tls_verified: bool,
    pub loading: bool,
    pub progress: f32,
    pub hover_link: Option<String>,
    pub favicon: Option<DecodedImage>,

    pub history: Vec<String>,
    pub history_idx: usize,
    pub sandbox_pid: u32,
    pub sandbox_active: bool,
    pub sandbox_mechanism: String,
    pub next_nav_req_id: u64,
}

impl Tab {
    pub fn spawn(
        id: u64,
        initial_url: &str,
        fb_w: u32,
        fb_h: u32,
        scale: f32,
        dark_mode: bool,
        js_enabled: bool,
    ) -> Result<(Self, UnixIpcSocket), String> {
        let (parent_sock, child_fd) =
            UnixIpcSocket::socketpair().map_err(|e| format!("socketpair failed: {e}"))?;
        let _ = parent_sock.set_nonblocking(true);

        let renderer_bin = renderer_binary_path();
        let mut cmd = Command::new(&renderer_bin);
        cmd.arg("--ipc-fd").arg("3");
        unsafe {
            cmd.pre_exec(move || UnixIpcSocket::prepare_child_fd(child_fd, 3));
        }
        let child = cmd
            .spawn()
            .map_err(|e| format!("failed spawning {:?}: {e}", renderer_bin))?;
        // Close parent's copy of child_fd via temporary UnixIpcSocket drop? No, child_fd is RawFd; close directly.
        unsafe {
            unsafe extern "C" {
                fn tiwut_close_fd(fd: i32);
            }
            tiwut_close_fd(child_fd);
        }

        let sender = IpcSender::new(parent_sock.raw_fd());
        let mut tab = Self {
            id,
            child,
            sender,
            shm: None,
            frame_copy: Vec::new(),
            fb_w: fb_w.max(1),
            fb_h: fb_h.max(1),
            title: "New Tab".to_string(),
            url: initial_url.to_string(),
            is_tls: true,
            tls_verified: true,
            loading: true,
            progress: 0.1,
            hover_link: None,
            favicon: None,
            history: vec![initial_url.to_string()],
            history_idx: 0,
            sandbox_pid: 0,
            sandbox_active: false,
            sandbox_mechanism: String::from("starting..."),
            next_nav_req_id: 1,
        };

        tab.resize_framebuffer(fb_w, fb_h, scale);
        tab.sender.send(&BrowserToRenderer::SetTheme { dark_mode }, None);
        tab.sender.send(&BrowserToRenderer::SetJsEnabled { enabled: js_enabled }, None);
        tab.navigate_internal(initial_url, false);

        Ok((tab, parent_sock))
    }

    pub fn resize_framebuffer(&mut self, width: u32, height: u32, scale: f32) {
        let w = width.max(1);
        let h = height.max(1);
        let bytes = (w as usize) * (h as usize) * 4;
        // Double-buffer SHM so the renderer never overwrites the frame the browser is currently snapshotting.
        let shm_res = SharedMemory::create(bytes.saturating_mul(2)).or_else(|_| SharedMemory::create(bytes));
        if let Ok(shm) = shm_res {
            let fd = shm.fd().as_raw_fd();
            self.sender.send(
                &BrowserToRenderer::SetFramebuffer {
                    width: w,
                    height: h,
                    scale,
                },
                Some(fd),
            );
            self.shm = Some(shm);
            self.fb_w = w;
            self.fb_h = h;
            self.frame_copy.resize(bytes, 0);
        }
    }

    pub fn navigate(&mut self, url: &str) {
        if self.history.get(self.history_idx).map(String::as_str) != Some(url) {
            self.history.truncate(self.history_idx + 1);
            self.history.push(url.to_string());
            self.history_idx = self.history.len() - 1;
        }
        self.navigate_internal(url, false);
    }

    pub fn navigate_form(&mut self, url: &str, method: &str, content_type: &str, body: Vec<u8>) {
        if self.history.get(self.history_idx).map(String::as_str) != Some(url) {
            self.history.truncate(self.history_idx + 1);
            self.history.push(url.to_string());
            self.history_idx = self.history.len() - 1;
        }
        self.url = url.to_string();
        self.loading = true;
        self.progress = 0.15;
        self.favicon = None;
        let req_id = self.next_nav_req_id;
        self.next_nav_req_id += 1;
        self.sender.send(
            &BrowserToRenderer::NavigateForm {
                req_id,
                url: url.to_string(),
                method: method.to_string(),
                content_type: content_type.to_string(),
                body,
            },
            None,
        );
    }

    fn navigate_internal(&mut self, url: &str, _is_reload: bool) {
        self.url = url.to_string();
        self.loading = true;
        self.progress = 0.15;
        self.favicon = None;
        let req_id = self.next_nav_req_id;
        self.next_nav_req_id += 1;
        self.sender.send(
            &BrowserToRenderer::Navigate {
                req_id,
                url: url.to_string(),
            },
            None,
        );
    }

    pub fn can_go_back(&self) -> bool {
        self.history_idx > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.history_idx + 1 < self.history.len()
    }

    pub fn go_back(&mut self) {
        if self.can_go_back() {
            self.history_idx -= 1;
            let u = self.history[self.history_idx].clone();
            self.navigate_internal(&u, false);
        }
    }

    pub fn go_forward(&mut self) {
        if self.can_go_forward() {
            self.history_idx += 1;
            let u = self.history[self.history_idx].clone();
            self.navigate_internal(&u, false);
        }
    }

    pub fn reload(&mut self) {
        self.loading = true;
        self.progress = 0.15;
        self.sender.send(&BrowserToRenderer::Reload, None);
    }

    pub fn snapshot_shm(&mut self, w: u32, h: u32, seq: u64) {
        if w == self.fb_w && h == self.fb_h {
            if let Some(ref shm) = self.shm {
                let len = (w as usize) * (h as usize) * 4;
                let slot = ((seq.saturating_sub(1)) % 2) as usize;
                let off = if shm.len() >= len.saturating_mul(2) { slot * len } else { 0 };
                if shm.len() >= off + len {
                    self.frame_copy.resize(len, 0);
                    self.frame_copy.copy_from_slice(&shm.as_slice()[off..off + len]);
                }
            }
        }
    }
}

impl Drop for Tab {
    fn drop(&mut self) {
        self.sender.send(&BrowserToRenderer::Shutdown, None);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
