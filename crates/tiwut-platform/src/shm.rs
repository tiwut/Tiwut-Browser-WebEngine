use std::ffi::CString;
use std::io;
use std::os::fd::RawFd;
use std::ptr::NonNull;
use std::slice;
use std::sync::atomic::{AtomicU64, Ordering};

unsafe extern "C" {
    fn tiwut_shm_create(
        name: *const std::ffi::c_char,
        size: usize,
        out_fd: *mut i32,
        out_ptr: *mut *mut std::ffi::c_void,
    ) -> i32;
    fn tiwut_shm_map_fd(
        fd: i32,
        size: usize,
        out_ptr: *mut *mut std::ffi::c_void,
    ) -> i32;
    fn tiwut_shm_fd_size(fd: i32) -> usize;
    fn tiwut_shm_unmap(ptr: *mut std::ffi::c_void, size: usize);
    fn tiwut_close_fd(fd: i32);
    fn tiwut_getpid() -> i32;
}

static SHM_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Cross-process POSIX shared memory region backed by an anonymous unlinked FD.
/// The FD can be passed over an `AF_UNIX` socket via `SCM_RIGHTS` so sandboxed
/// renderer processes do not need global SHM filesystem/namespace permissions.
pub struct SharedMemory {
    fd: RawFd,
    ptr: NonNull<u8>,
    size: usize,
}

unsafe impl Send for SharedMemory {}

impl SharedMemory {
    pub fn create(size: usize) -> io::Result<Self> {
        if size == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "zero-size shm"));
        }
        let pid = unsafe { tiwut_getpid() };
        let seq = SHM_COUNTER.fetch_add(1, Ordering::Relaxed);
        // macOS shm_open limits names to 31 bytes including leading '/'.
        let name = format!("/tw_{}_{}", pid & 0xffff, seq & 0xffff_ffff);
        let c_name = CString::new(name).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;

        let mut fd: i32 = -1;
        let mut raw_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let rc = unsafe { tiwut_shm_create(c_name.as_ptr(), size, &mut fd, &mut raw_ptr) };
        if rc != 0 || fd < 0 || raw_ptr.is_null() {
            return Err(io::Error::last_os_error());
        }
        let ptr = NonNull::new(raw_ptr.cast::<u8>())
            .ok_or_else(|| io::Error::other("null shm mapping"))?;
        Ok(Self { fd, ptr, size })
    }

    pub fn from_raw_fd(fd: RawFd, size: usize) -> io::Result<Self> {
        if fd < 0 || size == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid shm fd/size"));
        }
        let mut raw_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let rc = unsafe { tiwut_shm_map_fd(fd, size, &mut raw_ptr) };
        if rc != 0 || raw_ptr.is_null() {
            return Err(io::Error::last_os_error());
        }
        let ptr = NonNull::new(raw_ptr.cast::<u8>())
            .ok_or_else(|| io::Error::other("null shm mapping"))?;
        Ok(Self { fd, ptr, size })
    }

    /// Map `fd` with double-buffer size when the backing SHM object holds at least `2 * min_size` bytes.
    pub fn from_raw_fd_auto(fd: RawFd, min_size: usize) -> io::Result<Self> {
        let actual = unsafe { tiwut_shm_fd_size(fd) };
        let map_size = if min_size > 0 && actual >= min_size.saturating_mul(2) {
            min_size.saturating_mul(2)
        } else {
            min_size
        };
        Self::from_raw_fd(fd, map_size)
    }

    #[inline]
    pub fn fd(&self) -> RawFd {
        self.fd
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.size
    }

    #[inline]
    pub fn as_slice(&self) -> &[u8] {
        unsafe { slice::from_raw_parts(self.ptr.as_ptr(), self.size) }
    }

    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        unsafe { slice::from_raw_parts_mut(self.ptr.as_ptr(), self.size) }
    }
}

impl Drop for SharedMemory {
    fn drop(&mut self) {
        unsafe {
            tiwut_shm_unmap(self.ptr.as_ptr().cast(), self.size);
            tiwut_close_fd(self.fd);
        }
    }
}
