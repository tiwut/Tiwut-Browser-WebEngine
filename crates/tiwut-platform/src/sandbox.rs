use std::ffi::CStr;
use std::io;

unsafe extern "C" {
    fn tiwut_apply_rlimits(max_nofile: u64) -> i32;
    #[cfg(target_os = "macos")]
    fn tiwut_macos_enter_sandbox(err_buf: *mut std::ffi::c_char, err_cap: usize) -> i32;
}

#[derive(Debug, Clone)]
pub struct SandboxStatus {
    pub active: bool,
    pub mechanism: &'static str,
    pub detail: String,
}

/// Applies strict Unix process isolation to the current renderer worker process.
/// Must be called immediately on startup before parsing any untrusted web data.
pub fn enter_renderer_sandbox() -> io::Result<SandboxStatus> {
    unsafe {
        tiwut_apply_rlimits(256);
    }

    #[cfg(target_os = "macos")]
    {
        let mut err_buf = [0i8; 512];
        let rc = unsafe { tiwut_macos_enter_sandbox(err_buf.as_mut_ptr(), err_buf.len()) };
        if rc != 0 {
            let msg = unsafe { CStr::from_ptr(err_buf.as_ptr()) }
                .to_string_lossy()
                .into_owned();
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("Seatbelt sandbox_init failed: {msg}"),
            ));
        }
        return Ok(SandboxStatus {
            active: true,
            mechanism: "macOS Seatbelt (SBPL) + rlimit",
            detail: "no-network, no-file-write, no-exec, no-user-fs".to_string(),
        });
    }

    #[cfg(target_os = "linux")]
    {
        return crate::linux::enter_linux_sandbox();
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Ok(SandboxStatus {
            active: false,
            mechanism: "rlimit-only",
            detail: "generic unix fallback".to_string(),
        })
    }
}
