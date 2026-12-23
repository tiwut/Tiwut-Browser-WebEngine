pub mod fonts;
pub mod ipc;
pub mod paths;
pub mod sandbox;
pub mod shm;
pub mod window;

#[cfg(target_os = "linux")]
pub mod linux;

/// Decodes OS-supported image formats (WebP, AVIF, HEIC, TIFF, etc.) to straight RGBA8888.
pub fn decode_native_image(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    #[cfg(target_os = "macos")]
    {
        window::decode_macos_image(bytes)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = bytes;
        None
    }
}
