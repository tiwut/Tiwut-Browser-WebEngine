//! From-scratch pure-Rust image decoders: PNG, Baseline+Progressive JPEG, GIF, BMP, ICO, SVG.

use crate::deflate::inflate_zlib;
use crate::svg::render_svg_document;

#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    /// Straight RGBA8888 pixels (`width * height * 4` bytes).
    pub rgba: Vec<u8>,
}

pub fn decode_image(bytes: &[u8], svg_target_w: u32, svg_target_h: u32) -> Option<DecodedImage> {
    if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        return decode_png(bytes);
    }
    if bytes.len() >= 3 && bytes[0] == 0xff && bytes[1] == 0xd8 && bytes[2] == 0xff {
        return decode_jpeg(bytes);
    }
    if bytes.len() >= 6 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a") {
        return decode_gif(bytes);
    }
    if bytes.len() >= 4 && &bytes[0..4] == b"\x00\x00\x01\x00" {
        return decode_ico(bytes);
    }
    if bytes.len() >= 2 && &bytes[0..2] == b"BM" {
        return decode_bmp(bytes);
    }
    let head = std::str::from_utf8(&bytes[..bytes.len().min(512)]).unwrap_or("");
    let trimmed = head.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '\u{feff}');
    if trimmed.starts_with("<svg") || trimmed.starts_with("<?xml") && head.contains("<svg") {
        let w = svg_target_w.clamp(16, 1024);
        let h = svg_target_h.clamp(16, 1024);
        let bgra = render_svg_document(bytes, w, h)?;
        let mut rgba = Vec::with_capacity(bgra.len());
        for px in bgra.chunks_exact(4) {
            let a = px[3];
            if a == 0 {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            } else if a == 255 {
                rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
            } else {
                let r = ((px[2] as u16 * 255) / a as u16).min(255) as u8;
                let g = ((px[1] as u16 * 255) / a as u16).min(255) as u8;
                let b = ((px[0] as u16 * 255) / a as u16).min(255) as u8;
                rgba.extend_from_slice(&[r, g, b, a]);
            }
        }
        return Some(DecodedImage { width: w, height: h, rgba });
    }
    if let Some((w, h, rgba)) = tiwut_platform::decode_native_image(bytes) {
        return Some(DecodedImage { width: w, height: h, rgba });
    }
    None
}

// -----------------------------------------------------------------------------
// PNG Decoder
// -----------------------------------------------------------------------------

pub fn decode_png(data: &[u8]) -> Option<DecodedImage> {
    if data.len() < 33 || &data[0..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let mut pos = 8usize;
    let mut width = 0u32;
    let mut height = 0u32;
    let mut bit_depth = 0u8;
    let mut color_type = 0u8;
    let mut interlace = 0u8;
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut trns: Vec<u8> = Vec::new();
    let mut idat = Vec::new();

    while pos + 12 <= data.len() {
        let len = u32::from_be_bytes(data[pos..pos + 4].try_into().ok()?) as usize;
        let kind = &data[pos + 4..pos + 8];
        let body_start = pos + 8;
        let body_end = body_start.checked_add(len)?;
        if body_end + 4 > data.len() {
            break;
        }
        let body = &data[body_start..body_end];
        match kind {
            b"IHDR" => {
                if body.len() < 13 {
                    return None;
                }
                width = u32::from_be_bytes(body[0..4].try_into().ok()?);
                height = u32::from_be_bytes(body[4..8].try_into().ok()?);
                bit_depth = body[8];
                color_type = body[9];
                if body[10] != 0 || body[11] != 0 {
                    return None;
                }
                interlace = body[12];
            }
            b"PLTE" => {
                for rgb in body.chunks_exact(3) {
                    palette.push([rgb[0], rgb[1], rgb[2]]);
                }
            }
            b"tRNS" => {
                trns.extend_from_slice(body);
            }
            b"IDAT" => {
                idat.extend_from_slice(body);
            }
            b"IEND" => break,
            _ => {}
        }
        pos = body_end + 4;
    }

    if width == 0 || height == 0 || width > 8192 || height > 8192 {
        return None;
    }
    let samples_per_pixel: usize = match color_type {
        0 => 1,
        2 => 3,
        3 => 1,
        4 => 2,
        6 => 4,
        _ => return None,
    };
    let bits_per_pixel = samples_per_pixel * (bit_depth as usize);
    let bpp = bits_per_pixel.div_ceil(8).max(1);
    let raw = inflate_zlib(&idat).ok()?;

    let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];

    if interlace == 0 {
        decode_png_pass(
            &raw,
            0,
            0,
            1,
            1,
            width,
            height,
            bit_depth,
            color_type,
            bits_per_pixel,
            bpp,
            &palette,
            &trns,
            &mut rgba,
            width,
        )?;
    } else if interlace == 1 {
        const PASSES: [(u32, u32, u32, u32); 7] = [
            (0, 0, 8, 8),
            (4, 0, 8, 8),
            (0, 4, 4, 8),
            (2, 0, 4, 4),
            (0, 2, 2, 4),
            (1, 0, 2, 2),
            (0, 1, 1, 2),
        ];
        let mut off = 0usize;
        for (x0, y0, dx, dy) in PASSES {
            if width <= x0 || height <= y0 {
                continue;
            }
            let pw = (width - x0).div_ceil(dx);
            let ph = (height - y0).div_ceil(dy);
            let row_bytes = (pw as usize * bits_per_pixel).div_ceil(8);
            let pass_len = (row_bytes + 1) * ph as usize;
            if off + pass_len > raw.len() {
                return None;
            }
            decode_png_pass(
                &raw[off..off + pass_len],
                x0,
                y0,
                dx,
                dy,
                pw,
                ph,
                bit_depth,
                color_type,
                bits_per_pixel,
                bpp,
                &palette,
                &trns,
                &mut rgba,
                width,
            )?;
            off += pass_len;
        }
    } else {
        return None;
    }

    Some(DecodedImage { width, height, rgba })
}

#[allow(clippy::too_many_arguments)]
fn decode_png_pass(
    raw: &[u8],
    x0: u32,
    y0: u32,
    dx: u32,
    dy: u32,
    pw: u32,
    ph: u32,
    bit_depth: u8,
    color_type: u8,
    bits_per_pixel: usize,
    bpp: usize,
    palette: &[[u8; 3]],
    trns: &[u8],
    out: &mut [u8],
    full_w: u32,
) -> Option<()> {
    let row_bytes = (pw as usize * bits_per_pixel).div_ceil(8);
    if raw.len() < (row_bytes + 1) * ph as usize {
        return None;
    }
    let mut prev = vec![0u8; row_bytes];
    let mut cur = vec![0u8; row_bytes];

    for py in 0..ph {
        let row_start = py as usize * (row_bytes + 1);
        let filter = raw[row_start];
        let src = &raw[row_start + 1..row_start + 1 + row_bytes];
        for i in 0..row_bytes {
            let a = if i >= bpp { cur[i - bpp] } else { 0 };
            let b = prev[i];
            let c = if i >= bpp { prev[i - bpp] } else { 0 };
            let recon = match filter {
                0 => src[i],
                1 => src[i].wrapping_add(a),
                2 => src[i].wrapping_add(b),
                3 => src[i].wrapping_add(((a as u16 + b as u16) / 2) as u8),
                4 => src[i].wrapping_add(paeth(a, b, c)),
                _ => return None,
            };
            cur[i] = recon;
        }

        let dst_y = y0 + py * dy;
        for px in 0..pw {
            let dst_x = x0 + px * dx;
            let dst_idx = ((dst_y * full_w + dst_x) as usize) * 4;
            let pixel = png_sample(&cur, px as usize, bit_depth, color_type, palette, trns);
            out[dst_idx..dst_idx + 4].copy_from_slice(&pixel);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    Some(())
}

#[inline]
fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i32 + b as i32 - c as i32;
    let pa = (p - a as i32).abs();
    let pb = (p - b as i32).abs();
    let pc = (p - c as i32).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

fn png_sample(
    row: &[u8],
    x: usize,
    bit_depth: u8,
    color_type: u8,
    palette: &[[u8; 3]],
    trns: &[u8],
) -> [u8; 4] {
    let read_sub_byte = |x: usize, bits: u8| -> u8 {
        let ppb = 8 / bits as usize;
        let byte = row[x / ppb];
        let shift = (ppb - 1 - (x % ppb)) * bits as usize;
        (byte >> shift) & ((1u8 << bits) - 1)
    };

    match (color_type, bit_depth) {
        (6, 8) => {
            let i = x * 4;
            [row[i], row[i + 1], row[i + 2], row[i + 3]]
        }
        (6, 16) => {
            let i = x * 8;
            [row[i], row[i + 2], row[i + 4], row[i + 6]]
        }
        (2, 8) => {
            let i = x * 3;
            let a = if trns.len() >= 6 && row[i] == trns[1] && row[i + 1] == trns[3] && row[i + 2] == trns[5] {
                0
            } else {
                255
            };
            [row[i], row[i + 1], row[i + 2], a]
        }
        (2, 16) => {
            let i = x * 6;
            [row[i], row[i + 2], row[i + 4], 255]
        }
        (4, 8) => {
            let i = x * 2;
            [row[i], row[i], row[i], row[i + 1]]
        }
        (4, 16) => {
            let i = x * 4;
            [row[i], row[i], row[i], row[i + 2]]
        }
        (0, 8) => {
            let g = row[x];
            let a = if trns.len() >= 2 && g == trns[1] { 0 } else { 255 };
            [g, g, g, a]
        }
        (0, 16) => {
            let g = row[x * 2];
            [g, g, g, 255]
        }
        (0, bd @ (1 | 2 | 4)) => {
            let v = read_sub_byte(x, bd);
            let maxv = (1u16 << bd) - 1;
            let g = ((v as u16 * 255) / maxv) as u8;
            [g, g, g, 255]
        }
        (3, 8) => {
            let idx = row[x] as usize;
            let rgb = palette.get(idx).copied().unwrap_or([0, 0, 0]);
            let a = trns.get(idx).copied().unwrap_or(255);
            [rgb[0], rgb[1], rgb[2], a]
        }
        (3, bd @ (1 | 2 | 4)) => {
            let idx = read_sub_byte(x, bd) as usize;
            let rgb = palette.get(idx).copied().unwrap_or([0, 0, 0]);
            let a = trns.get(idx).copied().unwrap_or(255);
            [rgb[0], rgb[1], rgb[2], a]
        }
        _ => [0, 0, 0, 255],
    }
}

// -----------------------------------------------------------------------------
// JPEG Decoder (Baseline SOF0/SOF1 + Progressive SOF2)
// -----------------------------------------------------------------------------

const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27,
    20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58,
    59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

#[derive(Clone, Default)]
struct JpegHuff {
    min_code: [i32; 17],
    max_code: [i32; 17],
    val_ptr: [i32; 17],
    vals: Vec<u8>,
    valid: bool,
}

impl JpegHuff {
    fn build(counts: &[u8; 16], vals: Vec<u8>) -> Self {
        let mut h = Self {
            vals,
            valid: true,
            ..Default::default()
        };
        let mut code = 0i32;
        let mut p = 0i32;
        for l in 1..=16 {
            let cnt = counts[l - 1] as i32;
            if cnt == 0 {
                h.max_code[l] = -1;
            } else {
                h.val_ptr[l] = p;
                h.min_code[l] = code;
                p += cnt;
                h.max_code[l] = code + cnt - 1;
                code += cnt;
            }
            code <<= 1;
        }
        h
    }
}

struct JpegBits<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u32,
    cnt: u8,
    marker_seen: Option<u8>,
}

impl<'a> JpegBits<'a> {
    fn new(data: &'a [u8], pos: usize) -> Self {
        Self {
            data,
            pos,
            buf: 0,
            cnt: 0,
            marker_seen: None,
        }
    }

    fn reset_at_restart(&mut self) {
        self.buf = 0;
        self.cnt = 0;
        self.marker_seen = None;
    }

    #[inline]
    fn next_byte(&mut self) -> Option<u8> {
        if self.marker_seen.is_some() || self.pos >= self.data.len() {
            return None;
        }
        let b = self.data[self.pos];
        self.pos += 1;
        if b == 0xff {
            while self.pos < self.data.len() && self.data[self.pos] == 0xff {
                self.pos += 1;
            }
            if self.pos >= self.data.len() {
                return None;
            }
            let next = self.data[self.pos];
            self.pos += 1;
            if next == 0x00 {
                return Some(0xff);
            }
            if (0xd0..=0xd7).contains(&next) {
                self.marker_seen = Some(next);
                return None;
            }
            self.marker_seen = Some(next);
            return None;
        }
        Some(b)
    }

    #[inline]
    fn read_bit(&mut self) -> Option<i32> {
        if self.cnt == 0 {
            let b = self.next_byte()?;
            self.buf = b as u32;
            self.cnt = 8;
        }
        self.cnt -= 1;
        Some(((self.buf >> self.cnt) & 1) as i32)
    }

    #[inline]
    fn read_bits(&mut self, n: u8) -> Option<i32> {
        let mut v = 0i32;
        for _ in 0..n {
            v = (v << 1) | self.read_bit()?;
        }
        Some(v)
    }

    #[inline]
    fn receive_extend(&mut self, s: u8) -> Option<i32> {
        if s == 0 {
            return Some(0);
        }
        let v = self.read_bits(s)?;
        if v < (1 << (s - 1)) {
            Some(v + (-1 << s) + 1)
        } else {
            Some(v)
        }
    }

    fn decode_huff(&mut self, h: &JpegHuff) -> Option<u8> {
        if !h.valid {
            return None;
        }
        let mut code = 0i32;
        for l in 1..=16 {
            code = (code << 1) | self.read_bit()?;
            if h.max_code[l] >= 0 && code <= h.max_code[l] {
                let idx = (h.val_ptr[l] + (code - h.min_code[l])) as usize;
                return h.vals.get(idx).copied();
            }
        }
        None
    }
}

#[derive(Clone, Default)]
struct JpegComp {
    id: u8,
    h_samp: usize,
    v_samp: usize,
    qt_id: usize,
    dc_id: usize,
    ac_id: usize,
    dc_pred: i32,
    bw: usize,
    bh: usize,
    blocks: Vec<[i16; 64]>,
}

pub fn decode_jpeg(data: &[u8]) -> Option<DecodedImage> {
    if data.len() < 4 || data[0] != 0xff || data[1] != 0xd8 {
        return None;
    }
    let mut pos = 2usize;
    let mut qtables = [[0i32; 64]; 4];
    let mut dc_huffs = [const { None }; 4];
    let mut ac_huffs = [const { None }; 4];
    let mut width = 0usize;
    let mut height = 0usize;
    let mut progressive = false;
    let mut comps: Vec<JpegComp> = Vec::new();
    let mut restart_interval = 0usize;
    let mut max_h = 1usize;
    let mut max_v = 1usize;
    let mut mcu_cols = 0usize;
    let mut mcu_rows = 0usize;

    while pos + 1 < data.len() {
        while pos < data.len() && data[pos] != 0xff {
            pos += 1;
        }
        while pos < data.len() && data[pos] == 0xff {
            pos += 1;
        }
        if pos >= data.len() {
            break;
        }
        let marker = data[pos];
        pos += 1;
        if marker == 0xd9 {
            break;
        }
        if marker == 0x00 || (0xd0..=0xd7).contains(&marker) {
            continue;
        }
        if pos + 2 > data.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([data[pos], data[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > data.len() {
            break;
        }
        let seg = &data[pos + 2..pos + seg_len];
        pos += seg_len;

        match marker {
            0xdb => {
                let mut p = 0usize;
                while p < seg.len() {
                    let info = seg[p];
                    p += 1;
                    let prec = info >> 4;
                    let id = (info & 0x0f) as usize;
                    if id >= 4 {
                        break;
                    }
                    if prec == 0 {
                        if p + 64 > seg.len() {
                            break;
                        }
                        for i in 0..64 {
                            qtables[id][ZIGZAG[i]] = seg[p + i] as i32;
                        }
                        p += 64;
                    } else {
                        if p + 128 > seg.len() {
                            break;
                        }
                        for i in 0..64 {
                            qtables[id][ZIGZAG[i]] =
                                u16::from_be_bytes([seg[p + i * 2], seg[p + i * 2 + 1]]) as i32;
                        }
                        p += 128;
                    }
                }
            }
            0xc4 => {
                let mut p = 0usize;
                while p + 17 <= seg.len() {
                    let info = seg[p];
                    let tc = (info >> 4) & 1;
                    let th = (info & 0x0f) as usize;
                    p += 1;
                    let mut counts = [0u8; 16];
                    counts.copy_from_slice(&seg[p..p + 16]);
                    p += 16;
                    let total: usize = counts.iter().map(|&c| c as usize).sum();
                    if p + total > seg.len() || th >= 4 {
                        break;
                    }
                    let vals = seg[p..p + total].to_vec();
                    p += total;
                    let tree = JpegHuff::build(&counts, vals);
                    if tc == 0 {
                        dc_huffs[th] = Some(tree);
                    } else {
                        ac_huffs[th] = Some(tree);
                    }
                }
            }
            0xc0 | 0xc1 | 0xc2 => {
                if seg.len() < 6 || seg[0] != 8 {
                    return None;
                }
                progressive = marker == 0xc2;
                height = u16::from_be_bytes([seg[1], seg[2]]) as usize;
                width = u16::from_be_bytes([seg[3], seg[4]]) as usize;
                let ncomp = seg[5] as usize;
                if width == 0 || height == 0 || width > 8192 || height > 8192 || seg.len() < 6 + ncomp * 3 {
                    return None;
                }
                comps.clear();
                max_h = 1;
                max_v = 1;
                for c in 0..ncomp {
                    let b = &seg[6 + c * 3..9 + c * 3];
                    let h = ((b[1] >> 4) as usize).max(1);
                    let v = ((b[1] & 0x0f) as usize).max(1);
                    max_h = max_h.max(h);
                    max_v = max_v.max(v);
                    comps.push(JpegComp {
                        id: b[0],
                        h_samp: h,
                        v_samp: v,
                        qt_id: (b[2] as usize).min(3),
                        ..Default::default()
                    });
                }
                mcu_cols = width.div_ceil(max_h * 8);
                mcu_rows = height.div_ceil(max_v * 8);
                for comp in &mut comps {
                    comp.bw = mcu_cols * comp.h_samp;
                    comp.bh = mcu_rows * comp.v_samp;
                    comp.blocks = vec![[0i16; 64]; comp.bw * comp.bh];
                }
            }
            0xdd => {
                if seg.len() >= 2 {
                    restart_interval = u16::from_be_bytes([seg[0], seg[1]]) as usize;
                }
            }
            0xda => {
                if seg.is_empty() || comps.is_empty() {
                    return None;
                }
                let ns = seg[0] as usize;
                if seg.len() < 1 + ns * 2 + 3 {
                    return None;
                }
                let mut scan_comps = Vec::with_capacity(ns);
                for i in 0..ns {
                    let cid = seg[1 + i * 2];
                    let tbl = seg[2 + i * 2];
                    let idx = comps.iter().position(|c| c.id == cid)?;
                    comps[idx].dc_id = ((tbl >> 4) as usize).min(3);
                    comps[idx].ac_id = ((tbl & 0x0f) as usize).min(3);
                    comps[idx].dc_pred = 0;
                    scan_comps.push(idx);
                }
                let ss = seg[1 + ns * 2] as usize;
                let se = seg[2 + ns * 2] as usize;
                let ah = seg[3 + ns * 2] >> 4;
                let al = seg[3 + ns * 2] & 0x0f;

                let mut bits = JpegBits::new(data, pos);
                let mut eob_run = 0i32;
                let mut mcu_done = 0usize;

                if !progressive {
                    for my in 0..mcu_rows {
                        for mx in 0..mcu_cols {
                            if restart_interval > 0 && mcu_done > 0 && (mcu_done % restart_interval) == 0 {
                                for c in &mut comps {
                                    c.dc_pred = 0;
                                }
                                bits.reset_at_restart();
                            }
                            for &ci in &scan_comps {
                                let hs = comps[ci].h_samp;
                                let vs = comps[ci].v_samp;
                                let dc_id = comps[ci].dc_id;
                                let ac_id = comps[ci].ac_id;
                                let bw = comps[ci].bw;
                                for dy in 0..vs {
                                    for dx in 0..hs {
                                        let bx = mx * hs + dx;
                                        let by = my * vs + dy;
                                        let dc_tree = dc_huffs[dc_id].as_ref()?;
                                        let ac_tree = ac_huffs[ac_id].as_ref()?;
                                        let s = bits.decode_huff(dc_tree)?;
                                        let diff = bits.receive_extend(s)?;
                                        comps[ci].dc_pred += diff;
                                        let dc_val = comps[ci].dc_pred as i16;
                                        let blk = &mut comps[ci].blocks[by * bw + bx];
                                        blk[0] = dc_val;
                                        let mut k = 1usize;
                                        while k < 64 {
                                            let rs = bits.decode_huff(ac_tree)?;
                                            let r = (rs >> 4) as usize;
                                            let s = rs & 0x0f;
                                            if s == 0 {
                                                if r == 15 {
                                                    k += 16;
                                                } else {
                                                    break;
                                                }
                                            } else {
                                                k += r;
                                                if k >= 64 {
                                                    break;
                                                }
                                                let val = bits.receive_extend(s)?;
                                                blk[ZIGZAG[k]] = val as i16;
                                                k += 1;
                                            }
                                        }
                                    }
                                }
                            }
                            mcu_done += 1;
                        }
                    }
                } else {
                    // Progressive scan decoding.
                    let is_interleaved = scan_comps.len() > 1;
                    let total_y = if is_interleaved {
                        mcu_rows
                    } else {
                        let ci = scan_comps[0];
                        height.div_ceil(8 * max_v / comps[ci].v_samp)
                    };
                    let total_x = if is_interleaved {
                        mcu_cols
                    } else {
                        let ci = scan_comps[0];
                        width.div_ceil(8 * max_h / comps[ci].h_samp)
                    };

                    for sy in 0..total_y {
                        for sx in 0..total_x {
                            if restart_interval > 0 && mcu_done > 0 && (mcu_done % restart_interval) == 0 {
                                for c in &mut comps {
                                    c.dc_pred = 0;
                                }
                                eob_run = 0;
                                bits.reset_at_restart();
                            }
                            for &ci in &scan_comps {
                                let (hs, vs) = if is_interleaved {
                                    (comps[ci].h_samp, comps[ci].v_samp)
                                } else {
                                    (1, 1)
                                };
                                for dy in 0..vs {
                                    for dx in 0..hs {
                                        let bx = sx * hs + dx;
                                        let by = sy * vs + dy;
                                        let bw = comps[ci].bw;
                                        let bidx = by * bw + bx;
                                        if ss == 0 {
                                            if ah == 0 {
                                                let dc_tree = dc_huffs[comps[ci].dc_id].as_ref()?;
                                                let s = bits.decode_huff(dc_tree)?;
                                                let diff = bits.receive_extend(s)?;
                                                comps[ci].dc_pred += diff;
                                                comps[ci].blocks[bidx][0] = (comps[ci].dc_pred << al) as i16;
                                            } else {
                                                let bit = bits.read_bit()? as i16;
                                                comps[ci].blocks[bidx][0] |= bit << al;
                                            }
                                        } else if ah == 0 {
                                            if eob_run > 0 {
                                                eob_run -= 1;
                                            } else {
                                                let ac_tree = ac_huffs[comps[ci].ac_id].as_ref()?;
                                                let mut k = ss;
                                                while k <= se {
                                                    let rs = bits.decode_huff(ac_tree)?;
                                                    let r = (rs >> 4) as usize;
                                                    let s = rs & 0x0f;
                                                    if s == 0 {
                                                        if r == 15 {
                                                            k += 16;
                                                        } else {
                                                            eob_run = (1 << r) + bits.read_bits(r as u8)? - 1;
                                                            break;
                                                        }
                                                    } else {
                                                        k += r;
                                                        if k > se || k >= 64 {
                                                            break;
                                                        }
                                                        let val = bits.receive_extend(s)?;
                                                        comps[ci].blocks[bidx][ZIGZAG[k]] = (val << al) as i16;
                                                        k += 1;
                                                    }
                                                }
                                            }
                                        } else {
                                            let ac_tree = ac_huffs[comps[ci].ac_id].as_ref()?;
                                            let p1 = 1i16 << al;
                                            let m1 = (-1i16) << al;
                                            let mut k = ss;
                                            if eob_run > 0 {
                                                while k <= se && k < 64 {
                                                    let c = &mut comps[ci].blocks[bidx][ZIGZAG[k]];
                                                    if *c != 0 && bits.read_bit()? != 0 {
                                                        *c += if *c > 0 { p1 } else { m1 };
                                                    }
                                                    k += 1;
                                                }
                                                eob_run -= 1;
                                            } else {
                                                while k <= se && k < 64 {
                                                    let rs = bits.decode_huff(ac_tree)?;
                                                    let mut r = (rs >> 4) as usize;
                                                    let s = rs & 0x0f;
                                                    let mut new_val = 0i16;
                                                    if s == 0 {
                                                        if r < 15 {
                                                            eob_run = (1 << r) + bits.read_bits(r as u8)?;
                                                            if eob_run > 0 {
                                                                eob_run -= 1;
                                                            }
                                                            while k <= se && k < 64 {
                                                                let c = &mut comps[ci].blocks[bidx][ZIGZAG[k]];
                                                                if *c != 0 && bits.read_bit()? != 0 {
                                                                    *c += if *c > 0 { p1 } else { m1 };
                                                                }
                                                                k += 1;
                                                            }
                                                            break;
                                                        }
                                                    } else {
                                                        let sign = bits.read_bit()?;
                                                        new_val = if sign != 0 { p1 } else { m1 };
                                                    }
                                                    while k <= se && k < 64 {
                                                        let c = &mut comps[ci].blocks[bidx][ZIGZAG[k]];
                                                        if *c != 0 {
                                                            if bits.read_bit()? != 0 {
                                                                *c += if *c > 0 { p1 } else { m1 };
                                                            }
                                                        } else {
                                                            if r == 0 {
                                                                *c = new_val;
                                                                k += 1;
                                                                break;
                                                            }
                                                            r -= 1;
                                                        }
                                                        k += 1;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            mcu_done += 1;
                        }
                    }
                }

                // Advance `pos` past scan entropy data up to next marker.
                pos = if let Some(m) = bits.marker_seen {
                    let _ = m;
                    bits.pos.saturating_sub(2)
                } else {
                    bits.pos
                };
            }
            _ => {}
        }
    }

    if width == 0 || height == 0 || comps.is_empty() {
        return None;
    }

    // Dequantize + IDCT all component blocks into plane buffers.
    let mut planes: Vec<Vec<u8>> = Vec::with_capacity(comps.len());
    for comp in &comps {
        let pw = comp.bw * 8;
        let ph = comp.bh * 8;
        let mut plane = vec![0u8; pw * ph];
        let qt = &qtables[comp.qt_id];
        for by in 0..comp.bh {
            for bx in 0..comp.bw {
                let mut spatial = [0u8; 64];
                idct_8x8(&comp.blocks[by * comp.bw + bx], qt, &mut spatial);
                for y in 0..8 {
                    let row_off = (by * 8 + y) * pw + bx * 8;
                    plane[row_off..row_off + 8].copy_from_slice(&spatial[y * 8..y * 8 + 8]);
                }
            }
        }
        planes.push(plane);
    }

    let mut rgba = vec![255u8; width * height * 4];
    if comps.len() == 1 {
        let pw = comps[0].bw * 8;
        for y in 0..height {
            for x in 0..width {
                let g = planes[0][y * pw + x];
                let i = (y * width + x) * 4;
                rgba[i] = g;
                rgba[i + 1] = g;
                rgba[i + 2] = g;
            }
        }
    } else if comps.len() >= 3 {
        let pw0 = comps[0].bw * 8;
        let pw1 = comps[1].bw * 8;
        let pw2 = comps[2].bw * 8;
        let h0 = comps[0].h_samp;
        let v0 = comps[0].v_samp;
        let h1 = comps[1].h_samp;
        let v1 = comps[1].v_samp;
        let h2 = comps[2].h_samp;
        let v2 = comps[2].v_samp;

        for y in 0..height {
            for x in 0..width {
                let x0 = x * h0 / max_h;
                let y0 = y * v0 / max_v;
                let x1 = x * h1 / max_h;
                let y1 = y * v1 / max_v;
                let x2 = x * h2 / max_h;
                let y2 = y * v2 / max_v;

                let yy = planes[0][y0 * pw0 + x0] as f32;
                let cb = planes[1][y1 * pw1 + x1] as f32 - 128.0;
                let cr = planes[2][y2 * pw2 + x2] as f32 - 128.0;

                let r = (yy + 1.402 * cr).round().clamp(0.0, 255.0) as u8;
                let g = (yy - 0.344136 * cb - 0.714136 * cr).round().clamp(0.0, 255.0) as u8;
                let b = (yy + 1.772 * cb).round().clamp(0.0, 255.0) as u8;
                let i = (y * width + x) * 4;
                rgba[i] = r;
                rgba[i + 1] = g;
                rgba[i + 2] = b;
            }
        }
    }

    Some(DecodedImage {
        width: width as u32,
        height: height as u32,
        rgba,
    })
}

fn idct_8x8(coeffs: &[i16; 64], qt: &[i32; 64], out: &mut [u8; 64]) {
    let mut tmp = [0.0f32; 64];
    const C: [f32; 8] = [
        0.35355339, 0.49039264, 0.46193977, 0.41573481, 0.35355339, 0.27778512, 0.19134172,
        0.09754516,
    ];
    let _ = C;
    const COS_TBL: [[f32; 8]; 8] = {
        // Precomputed cos((2*x+1)*u*pi/16) * alpha(u)/2
        [
            [0.35355338, 0.49039263, 0.46193978, 0.4157348, 0.35355338, 0.27778512, 0.19134171, 0.09754516],
            [0.35355338, 0.4157348, 0.19134171, -0.09754516, -0.35355338, -0.49039263, -0.46193978, -0.27778512],
            [0.35355338, 0.27778512, -0.19134171, -0.49039263, -0.35355338, 0.09754516, 0.46193978, 0.4157348],
            [0.35355338, 0.09754516, -0.46193978, -0.27778512, 0.35355338, 0.4157348, -0.19134171, -0.49039263],
            [0.35355338, -0.09754516, -0.46193978, 0.27778512, 0.35355338, -0.4157348, -0.19134171, 0.49039263],
            [0.35355338, -0.27778512, -0.19134171, 0.49039263, -0.35355338, -0.09754516, 0.46193978, -0.4157348],
            [0.35355338, -0.4157348, 0.19134171, 0.09754516, -0.35355338, 0.49039263, -0.46193978, 0.27778512],
            [0.35355338, -0.49039263, 0.46193978, -0.4157348, 0.35355338, -0.27778512, 0.19134171, -0.09754516],
        ]
    };

    for y in 0..8 {
        for x in 0..8 {
            let mut sum = 0.0f32;
            for u in 0..8 {
                let c = coeffs[y * 8 + u] as f32 * qt[y * 8 + u] as f32;
                if c != 0.0 {
                    sum += c * COS_TBL[x][u];
                }
            }
            tmp[y * 8 + x] = sum;
        }
    }
    for x in 0..8 {
        for y in 0..8 {
            let mut sum = 128.0f32;
            for v in 0..8 {
                sum += tmp[v * 8 + x] * COS_TBL[y][v];
            }
            out[y * 8 + x] = sum.round().clamp(0.0, 255.0) as u8;
        }
    }
}

// -----------------------------------------------------------------------------
// GIF (LZW) Decoder
// -----------------------------------------------------------------------------

pub fn decode_gif(data: &[u8]) -> Option<DecodedImage> {
    if data.len() < 13 {
        return None;
    }
    let width = u16::from_le_bytes([data[6], data[7]]) as u32;
    let height = u16::from_le_bytes([data[8], data[9]]) as u32;
    if width == 0 || height == 0 || width > 4096 || height > 4096 {
        return None;
    }
    let packed = data[10];
    let mut pos = 13usize;
    let mut gct: Vec<[u8; 3]> = Vec::new();
    if (packed & 0x80) != 0 {
        let count = 1usize << ((packed & 0x07) + 1);
        if pos + count * 3 > data.len() {
            return None;
        }
        for rgb in data[pos..pos + count * 3].chunks_exact(3) {
            gct.push([rgb[0], rgb[1], rgb[2]]);
        }
        pos += count * 3;
    }

    let mut trans_idx: Option<u8> = None;
    while pos < data.len() {
        let b = data[pos];
        pos += 1;
        match b {
            0x21 => {
                if pos >= data.len() {
                    break;
                }
                let label = data[pos];
                pos += 1;
                if label == 0xf9 && pos + 5 <= data.len() && data[pos] == 4 {
                    let gce_flags = data[pos + 1];
                    if (gce_flags & 1) != 0 {
                        trans_idx = Some(data[pos + 4]);
                    }
                }
                while pos < data.len() {
                    let sz = data[pos] as usize;
                    pos += 1;
                    if sz == 0 {
                        break;
                    }
                    pos += sz;
                }
            }
            0x2c => {
                if pos + 9 > data.len() {
                    return None;
                }
                let left = u16::from_le_bytes([data[pos], data[pos + 1]]) as u32;
                let top = u16::from_le_bytes([data[pos + 2], data[pos + 3]]) as u32;
                let iw = u16::from_le_bytes([data[pos + 4], data[pos + 5]]) as u32;
                let ih = u16::from_le_bytes([data[pos + 6], data[pos + 7]]) as u32;
                let ipacked = data[pos + 8];
                pos += 9;
                let mut lct: Vec<[u8; 3]> = Vec::new();
                if (ipacked & 0x80) != 0 {
                    let count = 1usize << ((ipacked & 0x07) + 1);
                    if pos + count * 3 > data.len() {
                        return None;
                    }
                    for rgb in data[pos..pos + count * 3].chunks_exact(3) {
                        lct.push([rgb[0], rgb[1], rgb[2]]);
                    }
                    pos += count * 3;
                }
                let pal = if lct.is_empty() { &gct } else { &lct };
                if pos >= data.len() {
                    return None;
                }
                let min_code_size = data[pos];
                pos += 1;
                let mut lzw_stream = Vec::new();
                while pos < data.len() {
                    let sz = data[pos] as usize;
                    pos += 1;
                    if sz == 0 || pos + sz > data.len() {
                        break;
                    }
                    lzw_stream.extend_from_slice(&data[pos..pos + sz]);
                    pos += sz;
                }
                let indices = gif_lzw(&lzw_stream, min_code_size, (iw * ih) as usize)?;
                let mut rgba = vec![0u8; (width * height * 4) as usize];
                for y in 0..ih {
                    for x in 0..iw {
                        let dx = left + x;
                        let dy = top + y;
                        if dx >= width || dy >= height {
                            continue;
                        }
                        let idx = indices[(y * iw + x) as usize];
                        if Some(idx) == trans_idx {
                            continue;
                        }
                        let rgb = pal.get(idx as usize).copied().unwrap_or([0, 0, 0]);
                        let o = ((dy * width + dx) * 4) as usize;
                        rgba[o..o + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
                    }
                }
                return Some(DecodedImage { width, height, rgba });
            }
            0x3b => break,
            _ => break,
        }
    }
    None
}

fn gif_lzw(data: &[u8], min_code_size: u8, expected: usize) -> Option<Vec<u8>> {
    if !(2..=8).contains(&min_code_size) {
        return None;
    }
    let clear_code = 1u16 << min_code_size;
    let eoi_code = clear_code + 1;
    let mut code_size = min_code_size + 1;
    let mut table: Vec<Vec<u8>> = Vec::with_capacity(4096);
    let init_table = |t: &mut Vec<Vec<u8>>| {
        t.clear();
        for i in 0..clear_code {
            t.push(vec![i as u8]);
        }
        t.push(Vec::new()); // clear
        t.push(Vec::new()); // eoi
    };
    init_table(&mut table);

    let mut bit_pos = 0usize;
    let total_bits = data.len() * 8;
    let read_code = |bp: &mut usize, sz: u8| -> Option<u16> {
        if *bp + sz as usize > total_bits {
            return None;
        }
        let mut val = 0u16;
        for b in 0..sz {
            let byte = data[*bp / 8];
            let bit = (byte >> (*bp % 8)) & 1;
            val |= (bit as u16) << b;
            *bp += 1;
        }
        Some(val)
    };

    let mut out = Vec::with_capacity(expected);
    let mut prev: Option<Vec<u8>> = None;

    while let Some(code) = read_code(&mut bit_pos, code_size) {
        if code == clear_code {
            init_table(&mut table);
            code_size = min_code_size + 1;
            prev = None;
            continue;
        }
        if code == eoi_code {
            break;
        }
        let entry = if (code as usize) < table.len() {
            table[code as usize].clone()
        } else if (code as usize) == table.len() {
            let mut e = prev.clone()?;
            e.push(e[0]);
            e
        } else {
            break;
        };
        out.extend_from_slice(&entry);
        if let Some(mut p) = prev {
            if table.len() < 4096 {
                p.push(entry[0]);
                table.push(p);
                if table.len() == (1usize << code_size) && code_size < 12 {
                    code_size += 1;
                }
            }
        }
        prev = Some(entry);
        if out.len() >= expected {
            break;
        }
    }
    if out.len() < expected {
        out.resize(expected, 0);
    }
    Some(out)
}

// -----------------------------------------------------------------------------
// BMP & ICO Decoders
// -----------------------------------------------------------------------------

pub fn decode_bmp(data: &[u8]) -> Option<DecodedImage> {
    if data.len() < 54 || &data[0..2] != b"BM" {
        return None;
    }
    let px_off = u32::from_le_bytes(data[10..14].try_into().ok()?) as usize;
    let w = i32::from_le_bytes(data[18..22].try_into().ok()?);
    let h = i32::from_le_bytes(data[22..26].try_into().ok()?);
    let bpp = u16::from_le_bytes(data[28..30].try_into().ok()?);
    if w <= 0 || h == 0 || w > 4096 || h.abs() > 4096 {
        return None;
    }
    let width = w as u32;
    let height = h.unsigned_abs();
    let top_down = h < 0;
    let row_stride = ((width as usize * bpp as usize + 31) / 32) * 4;
    if px_off + row_stride * height as usize > data.len() {
        return None;
    }
    let mut rgba = vec![255u8; (width * height * 4) as usize];
    for y in 0..height {
        let src_y = if top_down { y } else { height - 1 - y };
        let row = &data[px_off + src_y as usize * row_stride..];
        for x in 0..width {
            let o = ((y * width + x) * 4) as usize;
            match bpp {
                32 => {
                    let s = x as usize * 4;
                    rgba[o] = row[s + 2];
                    rgba[o + 1] = row[s + 1];
                    rgba[o + 2] = row[s];
                    rgba[o + 3] = row[s + 3];
                }
                24 => {
                    let s = x as usize * 3;
                    rgba[o] = row[s + 2];
                    rgba[o + 1] = row[s + 1];
                    rgba[o + 2] = row[s];
                    rgba[o + 3] = 255;
                }
                _ => return None,
            }
        }
    }
    Some(DecodedImage { width, height, rgba })
}

pub fn decode_ico(data: &[u8]) -> Option<DecodedImage> {
    if data.len() < 6 || &data[0..4] != b"\x00\x00\x01\x00" {
        return None;
    }
    let count = u16::from_le_bytes([data[4], data[5]]) as usize;
    let mut best: Option<(u32, usize, usize)> = None;
    for i in 0..count {
        let off = 6 + i * 16;
        if off + 16 > data.len() {
            break;
        }
        let w = if data[off] == 0 { 256 } else { data[off] as u32 };
        let sz = u32::from_le_bytes(data[off + 8..off + 12].try_into().ok()?) as usize;
        let img_off = u32::from_le_bytes(data[off + 12..off + 16].try_into().ok()?) as usize;
        if img_off + sz <= data.len() {
            if best.map_or(true, |(bw, _, _)| w >= bw) {
                best = Some((w, img_off, sz));
            }
        }
    }
    let (_, off, sz) = best?;
    let slice = &data[off..off + sz];
    if slice.len() >= 8 && &slice[0..8] == b"\x89PNG\r\n\x1a\n" {
        return decode_png(slice);
    }
    // DIB ICO payload (BMP without 14-byte BITMAPFILEHEADER, height is 2x).
    if slice.len() >= 40 {
        let hdr_sz = u32::from_le_bytes(slice[0..4].try_into().ok()?) as usize;
        let w = i32::from_le_bytes(slice[4..8].try_into().ok()?);
        let h2 = i32::from_le_bytes(slice[8..12].try_into().ok()?);
        let bpp = u16::from_le_bytes(slice[14..16].try_into().ok()?);
        if hdr_sz >= 40 && w > 0 && h2 > 0 && bpp == 32 {
            let width = w as u32;
            let height = (h2 / 2) as u32;
            let px_start = hdr_sz;
            let row_bytes = width as usize * 4;
            if px_start + row_bytes * height as usize <= slice.len() {
                let mut rgba = vec![0u8; (width * height * 4) as usize];
                for y in 0..height {
                    let sy = height - 1 - y;
                    let row = &slice[px_start + sy as usize * row_bytes..];
                    for x in 0..width {
                        let s = x as usize * 4;
                        let o = ((y * width + x) * 4) as usize;
                        rgba[o] = row[s + 2];
                        rgba[o + 1] = row[s + 1];
                        rgba[o + 2] = row[s];
                        rgba[o + 3] = row[s + 3];
                    }
                }
                return Some(DecodedImage { width, height, rgba });
            }
        }
    }
    None
}
