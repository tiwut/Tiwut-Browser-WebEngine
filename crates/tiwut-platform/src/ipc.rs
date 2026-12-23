use std::collections::VecDeque;
use std::io;
use std::os::fd::RawFd;

const FRAME_MAGIC: u32 = 0x5457_4950; // "TWIP"
const MAX_FRAME_LEN: usize = 32 * 1024 * 1024;

unsafe extern "C" {
    fn tiwut_socketpair(fds: *mut i32) -> i32;
    fn tiwut_prepare_child_fd(src_fd: i32, target_fd: i32) -> i32;
    fn tiwut_set_nonblocking(fd: i32, nonblocking: i32) -> i32;
    fn tiwut_send_bytes_with_fd(sock_fd: i32, buf: *const u8, len: usize, attach_fd: i32) -> i32;
    fn tiwut_recv_bytes_with_fd(
        sock_fd: i32,
        buf: *mut u8,
        cap: usize,
        out_fd: *mut i32,
    ) -> isize;
    fn tiwut_poll_fds(
        fds: *const i32,
        count: usize,
        timeout_ms: i32,
        ready_mask: *mut u8,
    ) -> i32;
    fn tiwut_close_fd(fd: i32);
    fn tiwut_create_pipe(fds: *mut i32) -> i32;
    fn tiwut_write_byte(fd: i32, b: u8);
    fn tiwut_drain_pipe(fd: i32);
}

#[derive(Debug)]
pub struct ReceivedFrame {
    pub payload: Vec<u8>,
    pub attached_fd: Option<RawFd>,
}

/// Length-framed Unix domain stream socket with `SCM_RIGHTS` FD passing.
pub struct UnixIpcSocket {
    fd: RawFd,
    recv_buf: Vec<u8>,
    pending_fds: VecDeque<RawFd>,
}

impl UnixIpcSocket {
    pub fn socketpair() -> io::Result<(Self, RawFd)> {
        let mut fds = [-1i32; 2];
        let rc = unsafe { tiwut_socketpair(fds.as_mut_ptr()) };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((Self::from_raw_fd(fds[0]), fds[1]))
    }

    pub fn from_raw_fd(fd: RawFd) -> Self {
        Self {
            fd,
            recv_buf: Vec::with_capacity(8192),
            pending_fds: VecDeque::new(),
        }
    }

    #[inline]
    pub fn raw_fd(&self) -> RawFd {
        self.fd
    }

    pub fn set_nonblocking(&self, nb: bool) -> io::Result<()> {
        let rc = unsafe { tiwut_set_nonblocking(self.fd, if nb { 1 } else { 0 }) };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Prepares a child socket FD in `CommandExt::pre_exec` to become `target_fd` (e.g. FD 3).
    pub unsafe fn prepare_child_fd(src_fd: RawFd, target_fd: RawFd) -> io::Result<()> {
        let rc = unsafe { tiwut_prepare_child_fd(src_fd, target_fd) };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn send_frame(&self, payload: &[u8], attach_fd: Option<RawFd>) -> io::Result<()> {
        if payload.len() > MAX_FRAME_LEN {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "IPC frame exceeds max size",
            ));
        }
        let has_fd: u32 = if attach_fd.is_some() { 1 } else { 0 };
        let mut packet = Vec::with_capacity(12 + payload.len());
        packet.extend_from_slice(&FRAME_MAGIC.to_le_bytes());
        packet.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        packet.extend_from_slice(&has_fd.to_le_bytes());
        packet.extend_from_slice(payload);

        let mut offset = 0usize;
        let mut fd_to_send = attach_fd.unwrap_or(-1);
        while offset < packet.len() {
            let chunk = &packet[offset..];
            let rc = unsafe {
                tiwut_send_bytes_with_fd(self.fd, chunk.as_ptr(), chunk.len(), fd_to_send)
            };
            if rc > 0 {
                offset += rc as usize;
                fd_to_send = -1; // Attach FD only on the first sendmsg call.
            } else if rc == -2 {
                // Socket temporarily full under nonblocking; brief poll until writable.
                std::thread::yield_now();
            } else {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    /// Reads any available bytes and yields complete frames (non-blocking if configured).
    pub fn try_recv_frame(&mut self) -> io::Result<Option<ReceivedFrame>> {
        if let Some(frame) = self.pop_buffered_frame()? {
            return Ok(Some(frame));
        }
        let mut tmp = [0u8; 65536];
        loop {
            let mut rfd: i32 = -1;
            let n = unsafe {
                tiwut_recv_bytes_with_fd(self.fd, tmp.as_mut_ptr(), tmp.len(), &mut rfd)
            };
            if rfd >= 0 {
                self.pending_fds.push_back(rfd);
            }
            if n > 0 {
                self.recv_buf.extend_from_slice(&tmp[..n as usize]);
                if let Some(frame) = self.pop_buffered_frame()? {
                    return Ok(Some(frame));
                }
            } else if n == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "peer closed"));
            } else if n == -2 {
                return Ok(None);
            } else {
                return Err(io::Error::last_os_error());
            }
        }
    }

    pub fn recv_frame_blocking(&mut self) -> io::Result<ReceivedFrame> {
        loop {
            if let Some(frame) = self.try_recv_frame()? {
                return Ok(frame);
            }
            let ready = poll_fds(&[self.fd], 500)?;
            let _ = ready;
        }
    }

    fn pop_buffered_frame(&mut self) -> io::Result<Option<ReceivedFrame>> {
        if self.recv_buf.len() < 12 {
            return Ok(None);
        }
        let magic = u32::from_le_bytes(self.recv_buf[0..4].try_into().unwrap());
        if magic != FRAME_MAGIC {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "corrupt IPC frame magic",
            ));
        }
        let len = u32::from_le_bytes(self.recv_buf[4..8].try_into().unwrap()) as usize;
        let has_fd = u32::from_le_bytes(self.recv_buf[8..12].try_into().unwrap());
        if len > MAX_FRAME_LEN {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "oversized IPC frame",
            ));
        }
        let total = 12 + len;
        if self.recv_buf.len() < total {
            return Ok(None);
        }
        let payload = self.recv_buf[12..total].to_vec();
        self.recv_buf.drain(0..total);
        let attached_fd = if has_fd != 0 {
            self.pending_fds.pop_front()
        } else {
            None
        };
        Ok(Some(ReceivedFrame {
            payload,
            attached_fd,
        }))
    }
}

impl Drop for UnixIpcSocket {
    fn drop(&mut self) {
        unsafe {
            tiwut_close_fd(self.fd);
            while let Some(fd) = self.pending_fds.pop_front() {
                tiwut_close_fd(fd);
            }
        }
    }
}

pub fn poll_fds(fds: &[RawFd], timeout_ms: i32) -> io::Result<Vec<bool>> {
    if fds.is_empty() {
        let mut dummy = [0u8; 1];
        unsafe {
            tiwut_poll_fds(std::ptr::null(), 0, timeout_ms, dummy.as_mut_ptr());
        }
        return Ok(Vec::new());
    }
    let mut ready = vec![0u8; fds.len()];
    let rc = unsafe { tiwut_poll_fds(fds.as_ptr(), fds.len(), timeout_ms, ready.as_mut_ptr()) };
    if rc < 0 {
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::Interrupted {
            return Ok(vec![false; fds.len()]);
        }
        return Err(err);
    }
    Ok(ready.into_iter().map(|b| b != 0).collect())
}

/// Self-pipe used to interrupt blocking `poll()` immediately on UI shutdown or outbound message.
pub struct WakePipe {
    read_fd: RawFd,
    write_fd: RawFd,
}

impl WakePipe {
    pub fn new() -> io::Result<Self> {
        let mut fds = [-1i32; 2];
        let rc = unsafe { tiwut_create_pipe(fds.as_mut_ptr()) };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            read_fd: fds[0],
            write_fd: fds[1],
        })
    }

    pub fn read_fd(&self) -> RawFd {
        self.read_fd
    }

    pub fn wake(&self) {
        unsafe {
            tiwut_write_byte(self.write_fd, 1);
        }
    }

    pub fn drain(&self) {
        unsafe {
            tiwut_drain_pipe(self.read_fd);
        }
    }
}

impl Drop for WakePipe {
    fn drop(&mut self) {
        unsafe {
            tiwut_close_fd(self.read_fd);
            tiwut_close_fd(self.write_fd);
        }
    }
}
