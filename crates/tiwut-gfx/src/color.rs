#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Self = Self::rgba(0, 0, 0, 0);
    pub const BLACK: Self = Self::rgb(0, 0, 0);
    pub const WHITE: Self = Self::rgb(255, 255, 255);

    #[inline]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    #[inline]
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    #[inline]
    pub const fn from_hex_u32(rgb: u32) -> Self {
        Self {
            r: ((rgb >> 16) & 0xff) as u8,
            g: ((rgb >> 8) & 0xff) as u8,
            b: (rgb & 0xff) as u8,
            a: 255,
        }
    }

    #[inline]
    pub fn with_alpha(self, a: u8) -> Self {
        Self {
            a: ((self.a as u16 * a as u16 + 127) / 255) as u8,
            ..self
        }
    }

    #[inline]
    pub fn mul_alpha_f32(self, alpha: f32) -> Self {
        let a = ((self.a as f32 * alpha.clamp(0.0, 1.0)).round() as i32).clamp(0, 255) as u8;
        Self { a, ..self }
    }

    #[inline]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let inv = 1.0 - t;
        Self {
            r: (self.r as f32 * inv + other.r as f32 * t).round() as u8,
            g: (self.g as f32 * inv + other.g as f32 * t).round() as u8,
            b: (self.b as f32 * inv + other.b as f32 * t).round() as u8,
            a: (self.a as f32 * inv + other.a as f32 * t).round() as u8,
        }
    }

    /// Converts straight RGBA to premultiplied BGRA `[b, g, r, a]`.
    #[inline]
    pub fn to_premul_bgra(self) -> [u8; 4] {
        if self.a == 255 {
            [self.b, self.g, self.r, 255]
        } else if self.a == 0 {
            [0, 0, 0, 0]
        } else {
            let a = self.a as u16;
            [
                ((self.b as u16 * a + 127) / 255) as u8,
                ((self.g as u16 * a + 127) / 255) as u8,
                ((self.r as u16 * a + 127) / 255) as u8,
                self.a,
            ]
        }
    }
}

#[inline]
pub fn blend_premul_bgra_pixel(dst: &mut [u8], src: [u8; 4]) {
    let sa = src[3];
    if sa == 0 {
        return;
    }
    if sa == 255 {
        dst[0] = src[0];
        dst[1] = src[1];
        dst[2] = src[2];
        dst[3] = 255;
        return;
    }
    let inv = 255 - sa as u16;
    dst[0] = src[0].saturating_add(((dst[0] as u16 * inv + 127) / 255) as u8);
    dst[1] = src[1].saturating_add(((dst[1] as u16 * inv + 127) / 255) as u8);
    dst[2] = src[2].saturating_add(((dst[2] as u16 * inv + 127) / 255) as u8);
    dst[3] = sa.saturating_add(((dst[3] as u16 * inv + 127) / 255) as u8);
}

#[inline]
pub fn blend_color_cov(dst: &mut [u8], c: Color, cov: f32) {
    if cov <= 0.001 || c.a == 0 {
        return;
    }
    let eff_a = ((c.a as f32 * cov.clamp(0.0, 1.0)).round() as i32).clamp(0, 255) as u8;
    if eff_a == 0 {
        return;
    }
    let src = Color::rgba(c.r, c.g, c.b, eff_a).to_premul_bgra();
    blend_premul_bgra_pixel(dst, src);
}
