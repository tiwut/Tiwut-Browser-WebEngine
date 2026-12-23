//! Linux porting module for `tiwut-platform`.
//!
//! Porting Tiwut Browser to Linux (Wayland / X11 / GTK4 + FreeType + seccomp/Landlock)
//! requires implementing these functions in `linux.rs`:
//! 1. `enter_linux_sandbox()`: Apply `prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0)`,
//!    Landlock read-only rules for `/usr/share/fonts` & `/etc/fonts`, and a `seccomp-bpf`
//!    whitelist denying `socket`, `connect`, `bind`, `execve`, `openat(O_WRONLY|O_CREAT)`.
//! 2. Font functions: Wire `fontconfig` + `freetype2` (and `harfbuzz` if desired).
//! 3. Windowing: Wire `wayland-client` / `x11rb` / `gtk4` presenting the BGRA framebuffer.

use std::io;

use crate::fonts::{FontHandle, FontMetrics, GlyphBitmap, ShapedGlyph};
use crate::sandbox::SandboxStatus;

pub fn enter_linux_sandbox() -> io::Result<SandboxStatus> {
    // Placeholder scaffold for Linux seccomp-bpf + Landlock integration.
    Ok(SandboxStatus {
        active: false,
        mechanism: "Linux seccomp/Landlock (port stub)",
        detail: "rlimit applied; add seccomp-bpf/Landlock filter for Linux deployment".to_string(),
    })
}

pub fn create_font(_family: &str, _size_px: f32, _weight: i32, _italic: bool) -> FontHandle {
    FontHandle(1)
}

pub fn font_metrics(_handle: FontHandle) -> FontMetrics {
    FontMetrics {
        ascent: 12.0,
        descent: 3.0,
        leading: 2.0,
        line_height: 17.0,
    }
}

pub fn shape_text(_handle: FontHandle, text: &str) -> (Vec<ShapedGlyph>, f32) {
    (Vec::new(), text.chars().count() as f32 * 8.0)
}

pub fn rasterize_glyph(_handle: FontHandle, _glyph_id: u16, _scale: f32) -> Option<GlyphBitmap> {
    None
}
