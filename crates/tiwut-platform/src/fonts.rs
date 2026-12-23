use std::ffi::CString;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ShapedGlyph {
    pub font_handle: u32,
    pub glyph_id: u16,
    pub _pad: u16,
    pub x: f32,
    pub y: f32,
    pub advance: f32,
    pub utf8_byte_offset: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct FontMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub leading: f32,
    pub line_height: f32,
}

#[repr(C)]
struct NativeGlyphBitmap {
    width: u32,
    height: u32,
    bearing_x: i32,
    bearing_y: i32,
    is_color: u8,
    _pad: [u8; 3],
    pixels: *mut u8,
    pixels_len: usize,
}

#[derive(Debug, Clone)]
pub struct GlyphBitmap {
    pub width: u32,
    pub height: u32,
    pub bearing_x: i32,
    pub bearing_y: i32,
    pub is_color: bool,
    pub pixels: Vec<u8>,
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn tiwut_font_create(
        family: *const std::ffi::c_char,
        size_px: f32,
        weight: i32,
        italic: i32,
    ) -> u32;
    fn tiwut_font_metrics(font_handle: u32, out: *mut FontMetrics);
    fn tiwut_shape_text(
        font_handle: u32,
        utf8: *const u8,
        len: usize,
        out_glyphs: *mut ShapedGlyph,
        cap: usize,
        out_total_advance: *mut f32,
    ) -> usize;
    fn tiwut_rasterize_glyph(
        font_handle: u32,
        glyph_id: u16,
        scale: f32,
        out: *mut NativeGlyphBitmap,
    ) -> i32;
    fn tiwut_free_glyph_bitmap(pixels: *mut u8);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FontHandle(pub u32);

pub fn create_font(family: &str, size_px: f32, weight: i32, italic: bool) -> FontHandle {
    #[cfg(target_os = "macos")]
    {
        let c_fam = CString::new(family).unwrap_or_else(|_| CString::new("system-ui").unwrap());
        let h = unsafe {
            tiwut_font_create(
                c_fam.as_ptr(),
                size_px.max(1.0),
                weight,
                if italic { 1 } else { 0 },
            )
        };
        return FontHandle(h);
    }

    #[cfg(target_os = "linux")]
    {
        return crate::linux::create_font(family, size_px, weight, italic);
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (family, size_px, weight, italic);
        FontHandle(1)
    }
}

pub fn font_metrics(handle: FontHandle) -> FontMetrics {
    #[cfg(target_os = "macos")]
    {
        let mut out = FontMetrics::default();
        unsafe { tiwut_font_metrics(handle.0, &mut out) };
        return out;
    }

    #[cfg(target_os = "linux")]
    {
        return crate::linux::font_metrics(handle);
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = handle;
        FontMetrics {
            ascent: 12.0,
            descent: 3.0,
            leading: 2.0,
            line_height: 17.0,
        }
    }
}

pub fn shape_text(handle: FontHandle, text: &str) -> (Vec<ShapedGlyph>, f32) {
    if text.is_empty() {
        return (Vec::new(), 0.0);
    }

    #[cfg(target_os = "macos")]
    {
        let bytes = text.as_bytes();
        let est = text.chars().count().saturating_mul(2).max(16);
        let mut glyphs = vec![ShapedGlyph::default(); est];
        let mut total_adv = 0.0f32;
        let needed = unsafe {
            tiwut_shape_text(
                handle.0,
                bytes.as_ptr(),
                bytes.len(),
                glyphs.as_mut_ptr(),
                glyphs.len(),
                &mut total_adv,
            )
        };
        if needed > glyphs.len() {
            glyphs.resize(needed, ShapedGlyph::default());
            unsafe {
                tiwut_shape_text(
                    handle.0,
                    bytes.as_ptr(),
                    bytes.len(),
                    glyphs.as_mut_ptr(),
                    glyphs.len(),
                    &mut total_adv,
                );
            }
        }
        glyphs.truncate(needed);
        return (glyphs, total_adv);
    }

    #[cfg(target_os = "linux")]
    {
        return crate::linux::shape_text(handle, text);
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = handle;
        (Vec::new(), text.chars().count() as f32 * 8.0)
    }
}

pub fn rasterize_glyph(handle: FontHandle, glyph_id: u16, scale: f32) -> Option<GlyphBitmap> {
    #[cfg(target_os = "macos")]
    {
        let mut native = NativeGlyphBitmap {
            width: 0,
            height: 0,
            bearing_x: 0,
            bearing_y: 0,
            is_color: 0,
            _pad: [0; 3],
            pixels: std::ptr::null_mut(),
            pixels_len: 0,
        };
        let rc = unsafe { tiwut_rasterize_glyph(handle.0, glyph_id, scale, &mut native) };
        if rc <= 0 || native.pixels.is_null() || native.pixels_len == 0 {
            return None;
        }
        let pixels = unsafe { std::slice::from_raw_parts(native.pixels, native.pixels_len) }.to_vec();
        unsafe { tiwut_free_glyph_bitmap(native.pixels) };
        return Some(GlyphBitmap {
            width: native.width,
            height: native.height,
            bearing_x: native.bearing_x,
            bearing_y: native.bearing_y,
            is_color: native.is_color != 0,
            pixels,
        });
    }

    #[cfg(target_os = "linux")]
    {
        return crate::linux::rasterize_glyph(handle, glyph_id, scale);
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (handle, glyph_id, scale);
        None
    }
}
