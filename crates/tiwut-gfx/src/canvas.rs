use crate::color::{blend_color_cov, blend_premul_bgra_pixel, Color};
use crate::icons::{IconCache, IconId};
use crate::svg::{rasterize_fill, FillRule, VectorPath};
use std::collections::HashMap;
use tiwut_platform::fonts::{
    font_metrics, rasterize_glyph, shape_text, FontHandle, FontMetrics, GlyphBitmap, ShapedGlyph,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    #[inline]
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    #[inline]
    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }

    #[inline]
    pub fn intersect(self, other: Self) -> Self {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = (self.x + self.w).min(other.x + other.w);
        let y1 = (self.y + self.h).min(other.y + other.h);
        Self {
            x: x0,
            y: y0,
            w: (x1 - x0).max(0.0),
            h: (y1 - y0).max(0.0),
        }
    }

    #[inline]
    pub fn inset(self, d: f32) -> Self {
        Self {
            x: self.x + d,
            y: self.y + d,
            w: (self.w - 2.0 * d).max(0.0),
            h: (self.h - 2.0 * d).max(0.0),
        }
    }
}

#[derive(Clone)]
struct ClipEntry {
    rect: Rect,
    rounded: Option<(Rect, [f32; 4])>,
    opacity: f32,
    tx: f32,
    ty: f32,
}

#[derive(Default)]
pub struct GlyphCache {
    glyphs: HashMap<(u32, u16, u16), Option<GlyphBitmap>>,
    shaped: HashMap<(u32, String), (Vec<ShapedGlyph>, f32)>,
}

impl GlyphCache {
    pub fn measure(&mut self, font: FontHandle, text: &str) -> (f32, FontMetrics) {
        let metrics = font_metrics(font);
        if text.is_empty() {
            return (0.0, metrics);
        }
        let adv = self.get_shaped(font, text).1;
        (adv, metrics)
    }

    fn get_shaped(&mut self, font: FontHandle, text: &str) -> &(Vec<ShapedGlyph>, f32) {
        if self.shaped.len() > 8192 {
            self.shaped.clear();
        }
        let key = (font.0, text.to_string());
        self.shaped.entry(key).or_insert_with(|| shape_text(font, text))
    }

    fn get_glyph(&mut self, font_id: u32, glyph_id: u16, scale: f32) -> Option<&GlyphBitmap> {
        let sq = (scale * 100.0).round() as u16;
        if self.glyphs.len() > 16384 {
            self.glyphs.clear();
        }
        self.glyphs
            .entry((font_id, glyph_id, sq))
            .or_insert_with(|| rasterize_glyph(FontHandle(font_id), glyph_id, scale))
            .as_ref()
    }
}

/// Software 2D pixel target backed by either an owned `Vec<u8>` or an external `&mut [u8]` SHM buffer.
pub struct Canvas<'a> {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub data: &'a mut [u8],
    stack: Vec<ClipEntry>,
}

impl<'a> Canvas<'a> {
    pub fn new(width: u32, height: u32, scale: f32, data: &'a mut [u8]) -> Self {
        let root = ClipEntry {
            rect: Rect::new(0.0, 0.0, width as f32 / scale, height as f32 / scale),
            rounded: None,
            opacity: 1.0,
            tx: 0.0,
            ty: 0.0,
        };
        Self {
            width,
            height,
            scale: scale.max(1.0),
            data,
            stack: vec![root],
        }
    }

    #[inline]
    fn cur(&self) -> &ClipEntry {
        self.stack.last().unwrap()
    }

    pub fn clear(&mut self, color: Color) {
        let p = color.to_premul_bgra();
        for px in self.data.chunks_exact_mut(4) {
            px.copy_from_slice(&p);
        }
    }

    pub fn push_clip(&mut self, rect: Rect, radii: Option<[f32; 4]>) {
        let c = self.cur().clone();
        let translated = Rect::new(rect.x + c.tx, rect.y + c.ty, rect.w, rect.h);
        let clipped = c.rect.intersect(translated);
        let rounded = radii.map(|r| (translated, r)).or(c.rounded);
        self.stack.push(ClipEntry {
            rect: clipped,
            rounded,
            opacity: c.opacity,
            tx: c.tx,
            ty: c.ty,
        });
    }

    pub fn push_opacity(&mut self, alpha: f32) {
        let mut next = self.cur().clone();
        next.opacity *= alpha.clamp(0.0, 1.0);
        self.stack.push(next);
    }

    pub fn push_translate(&mut self, dx: f32, dy: f32) {
        let mut next = self.cur().clone();
        next.tx += dx;
        next.ty += dy;
        self.stack.push(next);
    }

    pub fn pop(&mut self) {
        if self.stack.len() > 1 {
            self.stack.pop();
        }
    }

    #[inline]
    fn active_bounds_px(&self, r: Rect) -> Option<(i32, i32, i32, i32)> {
        let cur = self.cur();
        let tr = Rect::new(r.x + cur.tx, r.y + cur.ty, r.w, r.h);
        let vis = tr.intersect(cur.rect);
        if vis.w <= 0.0 || vis.h <= 0.0 {
            return None;
        }
        let x0 = ((vis.x * self.scale).floor() as i32).max(0);
        let y0 = ((vis.y * self.scale).floor() as i32).max(0);
        let x1 = (((vis.x + vis.w) * self.scale).ceil() as i32).min(self.width as i32);
        let y1 = (((vis.y + vis.h) * self.scale).ceil() as i32).min(self.height as i32);
        if x0 >= x1 || y0 >= y1 {
            return None;
        }
        Some((x0, y0, x1, y1))
    }

    #[inline]
    fn rounded_clip_cov(&self, px_center_x: f32, px_center_y: f32) -> f32 {
        let Some((cr, rad)) = self.cur().rounded else {
            return 1.0;
        };
        let lx = px_center_x / self.scale;
        let ly = px_center_y / self.scale;
        let d = sd_rounded_rect(lx, ly, cr, rad) * self.scale;
        (0.5 - d).clamp(0.0, 1.0)
    }

    pub fn fill_rect(&mut self, rect: Rect, color: Color) {
        self.fill_rounded_rect(rect, [0.0; 4], color);
    }

    pub fn fill_rounded_rect(&mut self, rect: Rect, radii: [f32; 4], color: Color) {
        let eff = color.mul_alpha_f32(self.cur().opacity);
        if eff.a == 0 {
            return;
        }
        let Some((x0, y0, x1, y1)) = self.active_bounds_px(rect) else {
            return;
        };
        let cur = self.cur().clone();
        let tr = Rect::new(rect.x + cur.tx, rect.y + cur.ty, rect.w, rect.h);
        let has_radius = radii.iter().any(|&r| r > 0.05) || cur.rounded.is_some();

        if !has_radius && eff.a == 255 {
            let src = eff.to_premul_bgra();
            let stride = self.width as usize * 4;
            for py in y0..y1 {
                let row = py as usize * stride;
                for px in x0..x1 {
                    let i = row + px as usize * 4;
                    self.data[i..i + 4].copy_from_slice(&src);
                }
            }
            return;
        }

        let s = self.scale;
        let stride = self.width as usize * 4;
        for py in y0..y1 {
            let cy = py as f32 + 0.5;
            let ly = cy / s;
            let row = py as usize * stride;
            for px in x0..x1 {
                let cx = px as f32 + 0.5;
                let lx = cx / s;
                let d = sd_rounded_rect(lx, ly, tr, radii) * s;
                let mut cov = (0.5 - d).clamp(0.0, 1.0);
                if cur.rounded.is_some() {
                    cov *= self.rounded_clip_cov(cx, cy);
                }
                if cov > 0.002 {
                    let i = row + px as usize * 4;
                    blend_color_cov(&mut self.data[i..i + 4], eff, cov);
                }
            }
        }
    }

    pub fn stroke_rounded_rect(&mut self, rect: Rect, radii: [f32; 4], width: f32, color: Color) {
        let eff = color.mul_alpha_f32(self.cur().opacity);
        if eff.a == 0 || width <= 0.01 {
            return;
        }
        let Some((x0, y0, x1, y1)) = self.active_bounds_px(rect) else {
            return;
        };
        let cur = self.cur().clone();
        let tr = Rect::new(rect.x + cur.tx, rect.y + cur.ty, rect.w, rect.h);
        let inner = tr.inset(width);
        let inner_r = [
            (radii[0] - width).max(0.0),
            (radii[1] - width).max(0.0),
            (radii[2] - width).max(0.0),
            (radii[3] - width).max(0.0),
        ];
        let s = self.scale;
        let stride = self.width as usize * 4;
        for py in y0..y1 {
            let cy = py as f32 + 0.5;
            let ly = cy / s;
            let row = py as usize * stride;
            for px in x0..x1 {
                let cx = px as f32 + 0.5;
                let lx = cx / s;
                let d_out = sd_rounded_rect(lx, ly, tr, radii) * s;
                let d_in = sd_rounded_rect(lx, ly, inner, inner_r) * s;
                let cov_out = (0.5 - d_out).clamp(0.0, 1.0);
                let cov_in = (0.5 - d_in).clamp(0.0, 1.0);
                let mut cov = (cov_out - cov_in).clamp(0.0, 1.0);
                if cur.rounded.is_some() {
                    cov *= self.rounded_clip_cov(cx, cy);
                }
                if cov > 0.002 {
                    let i = row + px as usize * 4;
                    blend_color_cov(&mut self.data[i..i + 4], eff, cov);
                }
            }
        }
    }

    pub fn draw_box_shadow(
        &mut self,
        rect: Rect,
        radii: [f32; 4],
        ox: f32,
        oy: f32,
        blur: f32,
        spread: f32,
        color: Color,
    ) {
        let eff = color.mul_alpha_f32(self.cur().opacity);
        if eff.a == 0 {
            return;
        }
        let blur = blur.max(1.0);
        let shadow_rect = Rect::new(
            rect.x + ox - spread,
            rect.y + oy - spread,
            rect.w + 2.0 * spread,
            rect.h + 2.0 * spread,
        );
        let pad = blur * 1.5;
        let outer = Rect::new(
            shadow_rect.x - pad,
            shadow_rect.y - pad,
            shadow_rect.w + 2.0 * pad,
            shadow_rect.h + 2.0 * pad,
        );
        let Some((x0, y0, x1, y1)) = self.active_bounds_px(outer) else {
            return;
        };
        let cur = self.cur().clone();
        let tr = Rect::new(shadow_rect.x + cur.tx, shadow_rect.y + cur.ty, shadow_rect.w, shadow_rect.h);
        let s = self.scale;
        let stride = self.width as usize * 4;
        for py in y0..y1 {
            let cy = py as f32 + 0.5;
            let ly = cy / s;
            let row = py as usize * stride;
            for px in x0..x1 {
                let cx = px as f32 + 0.5;
                let lx = cx / s;
                let d = sd_rounded_rect(lx, ly, tr, radii);
                if d >= pad {
                    continue;
                }
                let t = ((d + blur * 0.5) / (blur * 1.6)).clamp(0.0, 1.0);
                // Smooth cubic falloff approximates Gaussian blur cleanly.
                let cov = (1.0 - t) * (1.0 - t) * (1.0 - 0.3 * t);
                if cov > 0.002 {
                    let i = row + px as usize * 4;
                    blend_color_cov(&mut self.data[i..i + 4], eff, cov);
                }
            }
        }
    }

    pub fn fill_linear_gradient(
        &mut self,
        rect: Rect,
        radii: [f32; 4],
        angle_deg: f32,
        stops: &[(f32, Color)],
    ) {
        if stops.is_empty() {
            return;
        }
        let Some((x0, y0, x1, y1)) = self.active_bounds_px(rect) else {
            return;
        };
        let cur = self.cur().clone();
        let tr = Rect::new(rect.x + cur.tx, rect.y + cur.ty, rect.w, rect.h);
        let rad = (angle_deg - 90.0).to_radians();
        let dx = rad.cos();
        let dy = rad.sin();
        let cx_box = tr.x + tr.w * 0.5;
        let cy_box = tr.y + tr.h * 0.5;
        let span = (tr.w * dx.abs() + tr.h * dy.abs()).max(1.0);
        let s = self.scale;
        let stride = self.width as usize * 4;
        let has_radius = radii.iter().any(|&r| r > 0.05) || cur.rounded.is_some();

        let mut lut = [[0u8; 4]; 256];
        for (idx, slot) in lut.iter_mut().enumerate() {
            let col = sample_stops(stops, idx as f32 / 255.0).mul_alpha_f32(cur.opacity);
            *slot = col.to_premul_bgra();
        }

        if !has_radius {
            // Fast path for non-rounded gradient fills with zero SDF work.
            let is_vert = dx.abs() < 0.01;
            let is_horiz = dy.abs() < 0.01;
            if is_vert {
                for py in y0..y1 {
                    let ly = (py as f32 + 0.5) / s;
                    let proj = ((ly - cy_box) * dy / span + 0.5).clamp(0.0, 1.0);
                    let premul = lut[(proj * 255.0).round() as usize];
                    if premul[3] == 0 {
                        continue;
                    }
                    let row = py as usize * stride;
                    if premul[3] == 255 {
                        for px in x0..x1 {
                            let i = row + px as usize * 4;
                            self.data[i..i + 4].copy_from_slice(&premul);
                        }
                    } else {
                        for px in x0..x1 {
                            let i = row + px as usize * 4;
                            blend_premul_bgra_pixel(&mut self.data[i..i + 4], premul);
                        }
                    }
                }
                return;
            }
            if is_horiz {
                let mut x_premul = Vec::with_capacity((x1 - x0) as usize);
                for px in x0..x1 {
                    let lx = (px as f32 + 0.5) / s;
                    let proj = ((lx - cx_box) * dx / span + 0.5).clamp(0.0, 1.0);
                    x_premul.push(lut[(proj * 255.0).round() as usize]);
                }
                for py in y0..y1 {
                    let row = py as usize * stride;
                    for (idx, &premul) in x_premul.iter().enumerate() {
                        if premul[3] == 0 {
                            continue;
                        }
                        let i = row + (x0 as usize + idx) * 4;
                        if premul[3] == 255 {
                            self.data[i..i + 4].copy_from_slice(&premul);
                        } else {
                            blend_premul_bgra_pixel(&mut self.data[i..i + 4], premul);
                        }
                    }
                }
                return;
            }
        }

        for py in y0..y1 {
            let cy = py as f32 + 0.5;
            let ly = cy / s;
            let row = py as usize * stride;
            for px in x0..x1 {
                let cx = px as f32 + 0.5;
                let lx = cx / s;
                let mut cov = 1.0f32;
                if has_radius {
                    let d = sd_rounded_rect(lx, ly, tr, radii) * s;
                    cov = (0.5 - d).clamp(0.0, 1.0);
                    if cur.rounded.is_some() {
                        cov *= self.rounded_clip_cov(cx, cy);
                    }
                    if cov <= 0.002 {
                        continue;
                    }
                }
                let proj = (((lx - cx_box) * dx + (ly - cy_box) * dy) / span + 0.5).clamp(0.0, 1.0);
                let premul = lut[(proj * 255.0).round() as usize];
                let i = row + px as usize * 4;
                if cov >= 0.998 {
                    if premul[3] > 0 {
                        blend_premul_bgra_pixel(&mut self.data[i..i + 4], premul);
                    }
                } else {
                    let col = Color::rgba(premul[2], premul[1], premul[0], premul[3]);
                    blend_color_cov(&mut self.data[i..i + 4], col, cov);
                }
            }
        }
    }

    pub fn draw_icon(
        &mut self,
        cache: &mut IconCache,
        icon: IconId,
        rect: Rect,
        color: Color,
    ) {
        let eff = color.mul_alpha_f32(self.cur().opacity);
        if eff.a == 0 {
            return;
        }
        let px_size = (rect.w.min(rect.h) * self.scale).round().max(8.0) as u32;
        let mask = cache.get_or_render(icon, px_size);
        let cur = self.cur().clone();
        let ox = ((rect.x + cur.tx) * self.scale).round() as i32;
        let oy = ((rect.y + cur.ty) * self.scale).round() as i32;

        let Some((bx0, by0, bx1, by1)) = self.active_bounds_px(rect) else {
            return;
        };
        let stride = self.width as usize * 4;
        for py in by0..by1 {
            let my = py - oy;
            if my < 0 || my >= px_size as i32 {
                continue;
            }
            let row = py as usize * stride;
            let mrow = my as usize * px_size as usize;
            for px in bx0..bx1 {
                let mx = px - ox;
                if mx < 0 || mx >= px_size as i32 {
                    continue;
                }
                let cov = mask[mrow + mx as usize] as f32 / 255.0;
                if cov > 0.002 {
                    let i = row + px as usize * 4;
                    blend_color_cov(&mut self.data[i..i + 4], eff, cov);
                }
            }
        }
    }

    pub fn draw_image_rgba(
        &mut self,
        rect: Rect,
        img_w: u32,
        img_h: u32,
        rgba: &[u8],
        radii: [f32; 4],
    ) {
        if img_w == 0 || img_h == 0 || rgba.len() < (img_w as usize * img_h as usize * 4) {
            return;
        }
        let Some((x0, y0, x1, y1)) = self.active_bounds_px(rect) else {
            return;
        };
        let cur = self.cur().clone();
        let tr = Rect::new(rect.x + cur.tx, rect.y + cur.ty, rect.w, rect.h);
        let s = self.scale;
        let stride = self.width as usize * 4;
        let has_radius = radii.iter().any(|&r| r > 0.05) || cur.rounded.is_some();

        if !has_radius {
            // Precompute source x offsets cleanly for non-clipped rectangular images.
            let inv_w = 1.0 / tr.w.max(0.001);
            let inv_h = 1.0 / tr.h.max(0.001);
            let mut sx_map = Vec::with_capacity((x1 - x0) as usize);
            for px in x0..x1 {
                let lx = (px as f32 + 0.5) / s;
                let u = ((lx - tr.x) * inv_w).clamp(0.0, 0.9999);
                sx_map.push((u * img_w as f32) as usize * 4);
            }
            let alpha_mul = (cur.opacity * 255.0).round().clamp(0.0, 255.0) as u16;
            for py in y0..y1 {
                let ly = (py as f32 + 0.5) / s;
                let v = ((ly - tr.y) * inv_h).clamp(0.0, 0.9999);
                let sy_off = (v * img_h as f32) as usize * img_w as usize * 4;
                let row = py as usize * stride;
                if alpha_mul >= 254 {
                    for (idx, &sx_off) in sx_map.iter().enumerate() {
                        let sidx = sy_off + sx_off;
                        let a = rgba[sidx + 3];
                        if a == 0 {
                            continue;
                        }
                        let di = row + (x0 as usize + idx) * 4;
                        if a == 255 {
                            self.data[di] = rgba[sidx + 2];
                            self.data[di + 1] = rgba[sidx + 1];
                            self.data[di + 2] = rgba[sidx];
                            self.data[di + 3] = 255;
                        } else {
                            let premul = Color::rgba(rgba[sidx], rgba[sidx + 1], rgba[sidx + 2], a).to_premul_bgra();
                            blend_premul_bgra_pixel(&mut self.data[di..di + 4], premul);
                        }
                    }
                } else {
                    for (idx, &sx_off) in sx_map.iter().enumerate() {
                        let sidx = sy_off + sx_off;
                        let col = Color::rgba(rgba[sidx], rgba[sidx + 1], rgba[sidx + 2], rgba[sidx + 3])
                            .mul_alpha_f32(cur.opacity);
                        if col.a > 0 {
                            let di = row + (x0 as usize + idx) * 4;
                            blend_premul_bgra_pixel(&mut self.data[di..di + 4], col.to_premul_bgra());
                        }
                    }
                }
            }
            return;
        }

        for py in y0..y1 {
            let cy = py as f32 + 0.5;
            let ly = cy / s;
            let v = ((ly - tr.y) / tr.h.max(0.001)).clamp(0.0, 0.9999);
            let sy = (v * img_h as f32) as usize;
            let row = py as usize * stride;
            for px in x0..x1 {
                let cx = px as f32 + 0.5;
                let lx = cx / s;
                let d = sd_rounded_rect(lx, ly, tr, radii) * s;
                let cov = (0.5 - d).clamp(0.0, 1.0) * cur.opacity * self.rounded_clip_cov(cx, cy);
                if cov <= 0.002 {
                    continue;
                }
                let u = ((lx - tr.x) / tr.w.max(0.001)).clamp(0.0, 0.9999);
                let sx = (u * img_w as f32) as usize;
                let sidx = (sy * img_w as usize + sx) * 4;
                let col = Color::rgba(rgba[sidx], rgba[sidx + 1], rgba[sidx + 2], rgba[sidx + 3])
                    .mul_alpha_f32(cov);
                let i = row + px as usize * 4;
                blend_premul_bgra_pixel(&mut self.data[i..i + 4], col.to_premul_bgra());
            }
        }
    }

    /// Paint a CSS `mask` / `-webkit-mask` bitmap centered with `contain` aspect fit and tinted by `tint`.
    pub fn draw_tinted_mask_rgba(
        &mut self,
        rect: Rect,
        img_w: u32,
        img_h: u32,
        rgba: &[u8],
        tint: Color,
        radii: [f32; 4],
    ) {
        if img_w == 0 || img_h == 0 || rgba.len() < (img_w as usize * img_h as usize * 4) || tint.a == 0 {
            return;
        }
        let scale_fit = (rect.w / img_w as f32).min(rect.h / img_h as f32).max(0.001);
        let draw_w = img_w as f32 * scale_fit;
        let draw_h = img_h as f32 * scale_fit;
        let fit_rect = Rect::new(
            rect.x + (rect.w - draw_w) * 0.5,
            rect.y + (rect.h - draw_h) * 0.5,
            draw_w,
            draw_h,
        );
        let Some((x0, y0, x1, y1)) = self.active_bounds_px(fit_rect) else {
            return;
        };
        let cur = self.cur().clone();
        let tr = Rect::new(fit_rect.x + cur.tx, fit_rect.y + cur.ty, fit_rect.w, fit_rect.h);
        let box_tr = Rect::new(rect.x + cur.tx, rect.y + cur.ty, rect.w, rect.h);
        let has_radius = radii.iter().any(|&r| r > 0.05) || cur.rounded.is_some();
        let s = self.scale;
        let stride = self.width as usize * 4;
        let inv_w = 1.0 / tr.w.max(0.001);
        let inv_h = 1.0 / tr.h.max(0.001);

        for py in y0..y1 {
            let cy = py as f32 + 0.5;
            let ly = cy / s;
            let v = ((ly - tr.y) * inv_h).clamp(0.0, 0.9999);
            let sy = (v * img_h as f32) as usize;
            let row = py as usize * stride;
            for px in x0..x1 {
                let cx = px as f32 + 0.5;
                let lx = cx / s;
                let mut cov = cur.opacity;
                if has_radius {
                    let d = sd_rounded_rect(lx, ly, box_tr, radii) * s;
                    cov *= (0.5 - d).clamp(0.0, 1.0) * self.rounded_clip_cov(cx, cy);
                }
                if cov <= 0.002 {
                    continue;
                }
                let u = ((lx - tr.x) * inv_w).clamp(0.0, 0.9999);
                let sx = (u * img_w as f32) as usize;
                let a = rgba[(sy * img_w as usize + sx) * 4 + 3];
                if a == 0 {
                    continue;
                }
                let i = row + px as usize * 4;
                blend_color_cov(&mut self.data[i..i + 4], tint, cov * (a as f32 / 255.0));
            }
        }
    }

    pub fn draw_text(
        &mut self,
        cache: &mut GlyphCache,
        font: FontHandle,
        text: &str,
        x: f32,
        baseline_y: f32,
        color: Color,
    ) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let eff = color.mul_alpha_f32(self.cur().opacity);
        if eff.a == 0 {
            return cache.measure(font, text).0;
        }
        let cur = self.cur().clone();
        let s = self.scale;
        let glyphs_and_adv = cache.get_shaped(font, text).clone();
        let glyphs = glyphs_and_adv.0;
        let total_adv = glyphs_and_adv.1;

        let clip_x0 = ((cur.rect.x * s).floor() as i32).max(0);
        let clip_y0 = ((cur.rect.y * s).floor() as i32).max(0);
        let clip_x1 = (((cur.rect.x + cur.rect.w) * s).ceil() as i32).min(self.width as i32);
        let clip_y1 = (((cur.rect.y + cur.rect.h) * s).ceil() as i32).min(self.height as i32);
        let stride = self.width as usize * 4;

        for g in glyphs {
            let Some(bmp) = cache.get_glyph(g.font_handle, g.glyph_id, s) else {
                continue;
            };
            let gx = ((x + cur.tx + g.x) * s).round() as i32 + bmp.bearing_x;
            let gy = ((baseline_y + cur.ty - g.y) * s).round() as i32 - bmp.bearing_y;

            let rx0 = gx.max(clip_x0);
            let ry0 = gy.max(clip_y0);
            let rx1 = (gx + bmp.width as i32).min(clip_x1);
            let ry1 = (gy + bmp.height as i32).min(clip_y1);
            if rx0 >= rx1 || ry0 >= ry1 {
                continue;
            }
            for py in ry0..ry1 {
                let by = (py - gy) as usize;
                let dst_row = py as usize * stride;
                for px in rx0..rx1 {
                    let bx = (px - gx) as usize;
                    let di = dst_row + px as usize * 4;
                    if bmp.is_color {
                        let si = (by * bmp.width as usize + bx) * 4;
                        let bgra = [
                            bmp.pixels[si],
                            bmp.pixels[si + 1],
                            bmp.pixels[si + 2],
                            bmp.pixels[si + 3],
                        ];
                        blend_premul_bgra_pixel(&mut self.data[di..di + 4], bgra);
                    } else {
                        let a = bmp.pixels[by * bmp.width as usize + bx];
                        if a > 0 {
                            let cov = a as f32 / 255.0;
                            blend_color_cov(&mut self.data[di..di + 4], eff, cov);
                        }
                    }
                }
            }
        }
        total_adv
    }

    pub fn draw_svg_path(&mut self, d: &str, rect: Rect, color: Color, fill: bool, stroke_w: f32) {
        let eff = color.mul_alpha_f32(self.cur().opacity);
        if eff.a == 0 {
            return;
        }
        let cur = self.cur().clone();
        let vp = VectorPath::from_svg_d(d);
        let ox = (rect.x + cur.tx) * self.scale;
        let oy = (rect.y + cur.ty) * self.scale;
        let sx = (rect.w / 24.0) * self.scale;
        let sy = (rect.h / 24.0) * self.scale;
        if fill {
            rasterize_fill(
                self.data,
                self.width,
                self.height,
                &vp.subpaths,
                ox,
                oy,
                sx,
                sy,
                eff,
                FillRule::NonZero,
            );
        } else {
            crate::svg::rasterize_stroke(
                self.data,
                self.width,
                self.height,
                &vp.subpaths,
                ox,
                oy,
                sx,
                sy,
                stroke_w,
                crate::svg::LineCap::Round,
                crate::svg::LineJoin::Round,
                eff,
            );
        }
    }
}

/// Signed distance to a rounded rectangle with per-corner radii `[tl, tr, br, bl]`.
#[inline]
fn sd_rounded_rect(x: f32, y: f32, r: Rect, radii: [f32; 4]) -> f32 {
    let hw = r.w * 0.5;
    let hh = r.h * 0.5;
    let px = x - (r.x + hw);
    let py = y - (r.y + hh);
    let rad = if px < 0.0 {
        if py < 0.0 { radii[0] } else { radii[3] }
    } else if py < 0.0 {
        radii[1]
    } else {
        radii[2]
    };
    let rad = rad.min(hw).min(hh).max(0.0);
    let qx = px.abs() - (hw - rad);
    let qy = py.abs() - (hh - rad);
    let out_d = if qx > 0.0 && qy > 0.0 {
        (qx * qx + qy * qy).sqrt()
    } else {
        qx.max(qy).max(0.0)
    };
    let in_d = qx.max(qy).min(0.0);
    out_d + in_d - rad
}

fn sample_stops(stops: &[(f32, Color)], t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    if t <= stops[0].0 {
        return stops[0].1;
    }
    for w in stops.windows(2) {
        if t <= w[1].0 {
            let span = (w[1].0 - w[0].0).max(1e-5);
            return w[0].1.lerp(w[1].1, (t - w[0].0) / span);
        }
    }
    stops.last().unwrap().1
}
