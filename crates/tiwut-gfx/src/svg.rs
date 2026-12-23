//! From-scratch SVG path parser, Bezier flattener, stroke expander, and scanline AA rasterizer.

use crate::color::{blend_color_cov, Color};
use std::f32::consts::PI;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillRule {
    NonZero,
    EvenOdd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineCap {
    Butt,
    Round,
    Square,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineJoin {
    Miter,
    Round,
    Bevel,
}

#[derive(Debug, Clone, Copy)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone)]
pub struct Polyline {
    pub pts: Vec<Point>,
    pub closed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct VectorPath {
    pub subpaths: Vec<Polyline>,
}

impl VectorPath {
    pub fn from_svg_d(d: &str) -> Self {
        let mut path = VectorPath::default();
        let bytes = d.as_bytes();
        let mut i = 0usize;

        let mut cur = Point { x: 0.0, y: 0.0 };
        let mut start = Point { x: 0.0, y: 0.0 };
        let mut last_ctrl: Option<Point> = None;
        let mut last_cmd = b' ';
        let mut cmd = b' ';

        let skip_ws_comma = |idx: &mut usize| {
            while *idx < bytes.len()
                && (bytes[*idx].is_ascii_whitespace() || bytes[*idx] == b',')
            {
                *idx += 1;
            }
        };

        let parse_num = |idx: &mut usize| -> Option<f32> {
            skip_ws_comma(idx);
            if *idx >= bytes.len() {
                return None;
            }
            let begin = *idx;
            if bytes[*idx] == b'+' || bytes[*idx] == b'-' {
                *idx += 1;
            }
            let mut has_digit = false;
            while *idx < bytes.len() && bytes[*idx].is_ascii_digit() {
                has_digit = true;
                *idx += 1;
            }
            if *idx < bytes.len() && bytes[*idx] == b'.' {
                *idx += 1;
                while *idx < bytes.len() && bytes[*idx].is_ascii_digit() {
                    has_digit = true;
                    *idx += 1;
                }
            }
            if !has_digit {
                *idx = begin;
                return None;
            }
            if *idx < bytes.len() && (bytes[*idx] == b'e' || bytes[*idx] == b'E') {
                let save = *idx;
                *idx += 1;
                if *idx < bytes.len() && (bytes[*idx] == b'+' || bytes[*idx] == b'-') {
                    *idx += 1;
                }
                let mut exp_d = false;
                while *idx < bytes.len() && bytes[*idx].is_ascii_digit() {
                    exp_d = true;
                    *idx += 1;
                }
                if !exp_d {
                    *idx = save;
                }
            }
            std::str::from_utf8(&bytes[begin..*idx]).ok()?.parse().ok()
        };

        let parse_flag = |idx: &mut usize| -> Option<bool> {
            skip_ws_comma(idx);
            if *idx >= bytes.len() {
                return None;
            }
            match bytes[*idx] {
                b'0' => {
                    *idx += 1;
                    Some(false)
                }
                b'1' => {
                    *idx += 1;
                    Some(true)
                }
                _ => None,
            }
        };

        let mut cur_sub = Vec::<Point>::new();
        let flush_sub = |path: &mut VectorPath, sub: &mut Vec<Point>, closed: bool| {
            if !sub.is_empty() {
                path.subpaths.push(Polyline {
                    pts: std::mem::take(sub),
                    closed,
                });
            }
        };

        while i < bytes.len() {
            skip_ws_comma(&mut i);
            if i >= bytes.len() {
                break;
            }
            let b = bytes[i];
            if b.is_ascii_alphabetic() {
                cmd = b;
                i += 1;
                if cmd == b'Z' || cmd == b'z' {
                    flush_sub(&mut path, &mut cur_sub, true);
                    cur = start;
                    last_ctrl = None;
                    last_cmd = cmd;
                    continue;
                }
            } else if cmd == b'M' {
                cmd = b'L';
            } else if cmd == b'm' {
                cmd = b'l';
            } else if cmd == b' ' {
                break;
            }

            let rel = cmd.is_ascii_lowercase();
            let uc = cmd.to_ascii_uppercase();
            match uc {
                b'M' => {
                    let Some(x) = parse_num(&mut i) else { break };
                    let Some(y) = parse_num(&mut i) else { break };
                    flush_sub(&mut path, &mut cur_sub, false);
                    cur = if rel {
                        Point { x: cur.x + x, y: cur.y + y }
                    } else {
                        Point { x, y }
                    };
                    start = cur;
                    cur_sub.push(cur);
                    last_ctrl = None;
                    last_cmd = cmd;
                    cmd = if rel { b'l' } else { b'L' };
                }
                b'L' => {
                    let Some(x) = parse_num(&mut i) else { break };
                    let Some(y) = parse_num(&mut i) else { break };
                    cur = if rel {
                        Point { x: cur.x + x, y: cur.y + y }
                    } else {
                        Point { x, y }
                    };
                    if cur_sub.is_empty() {
                        cur_sub.push(start);
                    }
                    cur_sub.push(cur);
                    last_ctrl = None;
                    last_cmd = cmd;
                }
                b'H' => {
                    let Some(x) = parse_num(&mut i) else { break };
                    cur.x = if rel { cur.x + x } else { x };
                    if cur_sub.is_empty() {
                        cur_sub.push(start);
                    }
                    cur_sub.push(cur);
                    last_ctrl = None;
                    last_cmd = cmd;
                }
                b'V' => {
                    let Some(y) = parse_num(&mut i) else { break };
                    cur.y = if rel { cur.y + y } else { y };
                    if cur_sub.is_empty() {
                        cur_sub.push(start);
                    }
                    cur_sub.push(cur);
                    last_ctrl = None;
                    last_cmd = cmd;
                }
                b'C' => {
                    let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                        parse_num(&mut i),
                        parse_num(&mut i),
                        parse_num(&mut i),
                        parse_num(&mut i),
                        parse_num(&mut i),
                        parse_num(&mut i),
                    ) else {
                        break;
                    };
                    let p1 = if rel { Point { x: cur.x + x1, y: cur.y + y1 } } else { Point { x: x1, y: y1 } };
                    let p2 = if rel { Point { x: cur.x + x2, y: cur.y + y2 } } else { Point { x: x2, y: y2 } };
                    let p3 = if rel { Point { x: cur.x + x, y: cur.y + y } } else { Point { x, y } };
                    if cur_sub.is_empty() {
                        cur_sub.push(cur);
                    }
                    flatten_cubic(cur, p1, p2, p3, &mut cur_sub);
                    cur = p3;
                    last_ctrl = Some(p2);
                    last_cmd = cmd;
                }
                b'S' => {
                    let (Some(x2), Some(y2), Some(x), Some(y)) = (
                        parse_num(&mut i),
                        parse_num(&mut i),
                        parse_num(&mut i),
                        parse_num(&mut i),
                    ) else {
                        break;
                    };
                    let p1 = if matches!(last_cmd.to_ascii_uppercase(), b'C' | b'S') {
                        let c = last_ctrl.unwrap_or(cur);
                        Point { x: 2.0 * cur.x - c.x, y: 2.0 * cur.y - c.y }
                    } else {
                        cur
                    };
                    let p2 = if rel { Point { x: cur.x + x2, y: cur.y + y2 } } else { Point { x: x2, y: y2 } };
                    let p3 = if rel { Point { x: cur.x + x, y: cur.y + y } } else { Point { x, y } };
                    if cur_sub.is_empty() {
                        cur_sub.push(cur);
                    }
                    flatten_cubic(cur, p1, p2, p3, &mut cur_sub);
                    cur = p3;
                    last_ctrl = Some(p2);
                    last_cmd = cmd;
                }
                b'Q' => {
                    let (Some(x1), Some(y1), Some(x), Some(y)) = (
                        parse_num(&mut i),
                        parse_num(&mut i),
                        parse_num(&mut i),
                        parse_num(&mut i),
                    ) else {
                        break;
                    };
                    let p1 = if rel { Point { x: cur.x + x1, y: cur.y + y1 } } else { Point { x: x1, y: y1 } };
                    let p2 = if rel { Point { x: cur.x + x, y: cur.y + y } } else { Point { x, y } };
                    if cur_sub.is_empty() {
                        cur_sub.push(cur);
                    }
                    flatten_quad(cur, p1, p2, &mut cur_sub);
                    cur = p2;
                    last_ctrl = Some(p1);
                    last_cmd = cmd;
                }
                b'T' => {
                    let (Some(x), Some(y)) = (parse_num(&mut i), parse_num(&mut i)) else {
                        break;
                    };
                    let p1 = if matches!(last_cmd.to_ascii_uppercase(), b'Q' | b'T') {
                        let c = last_ctrl.unwrap_or(cur);
                        Point { x: 2.0 * cur.x - c.x, y: 2.0 * cur.y - c.y }
                    } else {
                        cur
                    };
                    let p2 = if rel { Point { x: cur.x + x, y: cur.y + y } } else { Point { x, y } };
                    if cur_sub.is_empty() {
                        cur_sub.push(cur);
                    }
                    flatten_quad(cur, p1, p2, &mut cur_sub);
                    cur = p2;
                    last_ctrl = Some(p1);
                    last_cmd = cmd;
                }
                b'A' => {
                    let (Some(rx), Some(ry), Some(rot), Some(large), Some(sweep), Some(x), Some(y)) = (
                        parse_num(&mut i),
                        parse_num(&mut i),
                        parse_num(&mut i),
                        parse_flag(&mut i),
                        parse_flag(&mut i),
                        parse_num(&mut i),
                        parse_num(&mut i),
                    ) else {
                        break;
                    };
                    let end = if rel { Point { x: cur.x + x, y: cur.y + y } } else { Point { x, y } };
                    if cur_sub.is_empty() {
                        cur_sub.push(cur);
                    }
                    flatten_arc(cur, end, rx, ry, rot, large, sweep, &mut cur_sub);
                    cur = end;
                    last_ctrl = None;
                    last_cmd = cmd;
                }
                _ => break,
            }
        }
        flush_sub(&mut path, &mut cur_sub, false);
        path
    }

    pub fn add_rect(&mut self, x: f32, y: f32, w: f32, h: f32, rx: f32, ry: f32) {
        if rx <= 0.01 && ry <= 0.01 {
            self.subpaths.push(Polyline {
                pts: vec![
                    Point { x, y },
                    Point { x: x + w, y },
                    Point { x: x + w, y: y + h },
                    Point { x, y: y + h },
                ],
                closed: true,
            });
        } else {
            let rx = rx.min(w * 0.5);
            let ry = ry.min(h * 0.5);
            let d = format!(
                "M {} {} H {} A {} {} 0 0 1 {} {} V {} A {} {} 0 0 1 {} {} H {} A {} {} 0 0 1 {} {} V {} A {} {} 0 0 1 {} {} Z",
                x + rx, y, x + w - rx, rx, ry, x + w, y + ry, y + h - ry, rx, ry, x + w - rx, y + h,
                x + rx, rx, ry, x, y + h - ry, y + ry, rx, ry, x + rx, y
            );
            let mut sub = VectorPath::from_svg_d(&d);
            self.subpaths.append(&mut sub.subpaths);
        }
    }

    pub fn add_circle(&mut self, cx: f32, cy: f32, r: f32) {
        self.add_ellipse(cx, cy, r, r);
    }

    pub fn add_ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32) {
        let segs = 32usize;
        let mut pts = Vec::with_capacity(segs);
        for i in 0..segs {
            let a = (i as f32 / segs as f32) * 2.0 * PI;
            pts.push(Point {
                x: cx + rx * a.cos(),
                y: cy + ry * a.sin(),
            });
        }
        self.subpaths.push(Polyline { pts, closed: true });
    }
}

fn flatten_cubic(p0: Point, p1: Point, p2: Point, p3: Point, out: &mut Vec<Point>) {
    let steps = 16;
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let u = 1.0 - t;
        let tt = t * t;
        let uu = u * u;
        let uuu = uu * u;
        let ttt = tt * t;
        out.push(Point {
            x: uuu * p0.x + 3.0 * uu * t * p1.x + 3.0 * u * tt * p2.x + ttt * p3.x,
            y: uuu * p0.y + 3.0 * uu * t * p1.y + 3.0 * u * tt * p2.y + ttt * p3.y,
        });
    }
}

fn flatten_quad(p0: Point, p1: Point, p2: Point, out: &mut Vec<Point>) {
    let steps = 12;
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let u = 1.0 - t;
        out.push(Point {
            x: u * u * p0.x + 2.0 * u * t * p1.x + t * t * p2.x,
            y: u * u * p0.y + 2.0 * u * t * p1.y + t * t * p2.y,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn flatten_arc(
    p0: Point,
    p1: Point,
    rx_in: f32,
    ry_in: f32,
    x_axis_rot_deg: f32,
    large_arc: bool,
    sweep: bool,
    out: &mut Vec<Point>,
) {
    if (p0.x - p1.x).abs() < 1e-5 && (p0.y - p1.y).abs() < 1e-5 {
        return;
    }
    let mut rx = rx_in.abs();
    let mut ry = ry_in.abs();
    if rx < 1e-5 || ry < 1e-5 {
        out.push(p1);
        return;
    }
    let phi = x_axis_rot_deg.to_radians();
    let cos_p = phi.cos();
    let sin_p = phi.sin();
    let dx2 = (p0.x - p1.x) * 0.5;
    let dy2 = (p0.y - p1.y) * 0.5;
    let x1p = cos_p * dx2 + sin_p * dy2;
    let y1p = -sin_p * dx2 + cos_p * dy2;

    let lam = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lam > 1.0 {
        let s = lam.sqrt();
        rx *= s;
        ry *= s;
    }

    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let x1p2 = x1p * x1p;
    let y1p2 = y1p * y1p;
    let num = (rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2).max(0.0);
    let den = rx2 * y1p2 + ry2 * x1p2;
    let factor = if den > 1e-9 { (num / den).sqrt() } else { 0.0 };
    let sign = if large_arc == sweep { -1.0 } else { 1.0 };
    let cxp = sign * factor * (rx * y1p / ry);
    let cyp = sign * factor * (-ry * x1p / rx);

    let cx = cos_p * cxp - sin_p * cyp + (p0.x + p1.x) * 0.5;
    let cy = sin_p * cxp + cos_p * cyp + (p0.y + p1.y) * 0.5;

    let vec_ang = |ux: f32, uy: f32, vx: f32, vy: f32| -> f32 {
        let dot = ux * vx + uy * vy;
        let len = ((ux * ux + uy * uy) * (vx * vx + vy * vy)).sqrt().max(1e-9);
        let c = (dot / len).clamp(-1.0, 1.0).acos();
        if ux * vy - uy * vx < 0.0 { -c } else { c }
    };

    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;

    let theta1 = vec_ang(1.0, 0.0, ux, uy);
    let mut dtheta = vec_ang(ux, uy, vx, vy);
    if !sweep && dtheta > 0.0 {
        dtheta -= 2.0 * PI;
    } else if sweep && dtheta < 0.0 {
        dtheta += 2.0 * PI;
    }

    let steps = ((dtheta.abs() / (PI / 16.0)).ceil() as usize).clamp(4, 64);
    for i in 1..=steps {
        let t = theta1 + dtheta * (i as f32 / steps as f32);
        let ex = rx * t.cos();
        let ey = ry * t.sin();
        out.push(Point {
            x: cos_p * ex - sin_p * ey + cx,
            y: sin_p * ex + cos_p * ey + cy,
        });
    }
}

/// Rasterizes filled subpaths into a premultiplied BGRA buffer using 4x4 subpixel AA scanlines.
pub fn rasterize_fill(
    buf: &mut [u8],
    buf_w: u32,
    buf_h: u32,
    subpaths: &[Polyline],
    ox: f32,
    oy: f32,
    sx: f32,
    sy: f32,
    color: Color,
    rule: FillRule,
) {
    if color.a == 0 || subpaths.is_empty() || buf_w == 0 || buf_h == 0 {
        return;
    }
    let mut min_y = buf_h as f32;
    let mut max_y = 0.0f32;
    let mut edges: Vec<(Point, Point, i32)> = Vec::new();

    for sp in subpaths {
        if sp.pts.len() < 2 {
            continue;
        }
        let n = sp.pts.len();
        let limit = if sp.closed { n } else { n - 1 };
        for i in 0..limit {
            let a = sp.pts[i];
            let b = sp.pts[(i + 1) % n];
            let mut p0 = Point { x: ox + a.x * sx, y: oy + a.y * sy };
            let mut p1 = Point { x: ox + b.x * sx, y: oy + b.y * sy };
            if (p0.y - p1.y).abs() < 1e-5 {
                continue;
            }
            let dir = if p0.y < p1.y {
                1
            } else {
                std::mem::swap(&mut p0, &mut p1);
                -1
            };
            min_y = min_y.min(p0.y);
            max_y = max_y.max(p1.y);
            edges.push((p0, p1, dir));
        }
    }

    if edges.is_empty() {
        return;
    }
    let y0 = (min_y.floor() as i32).max(0);
    let y1 = (max_y.ceil() as i32).min(buf_h as i32 - 1);
    if y0 > y1 {
        return;
    }

    const SUB_Y: [f32; 4] = [0.125, 0.375, 0.625, 0.875];
    let mut row_cov = vec![0u8; buf_w as usize];
    let mut xs: Vec<(f32, i32)> = Vec::with_capacity(32);

    for py in y0..=y1 {
        row_cov.fill(0);
        for &sy_off in &SUB_Y {
            let y = py as f32 + sy_off;
            xs.clear();
            for &(p0, p1, dir) in &edges {
                if y >= p0.y && y < p1.y {
                    let t = (y - p0.y) / (p1.y - p0.y);
                    let x = p0.x + (p1.x - p0.x) * t;
                    xs.push((x, dir));
                }
            }
            if xs.is_empty() {
                continue;
            }
            xs.sort_by(|a, b| a.0.total_cmp(&b.0));

            let mut winding = 0i32;
            let mut idx = 0usize;
            while idx < xs.len() {
                let x_start = xs[idx].0;
                winding += xs[idx].1;
                idx += 1;
                let inside = match rule {
                    FillRule::NonZero => winding != 0,
                    FillRule::EvenOdd => (winding & 1) != 0,
                };
                if inside && idx < xs.len() {
                    let x_end = xs[idx].0;
                    let ix0 = (x_start.floor() as i32).max(0);
                    let ix1 = (x_end.ceil() as i32).min(buf_w as i32 - 1);
                    for px in ix0..=ix1 {
                        let cx0 = (px as f32).max(x_start);
                        let cx1 = (px as f32 + 1.0).min(x_end);
                        if cx1 > cx0 {
                            let add = ((cx1 - cx0) * 63.75).round() as u8;
                            row_cov[px as usize] = row_cov[px as usize].saturating_add(add);
                        }
                    }
                }
            }
        }

        let row_off = (py as usize) * (buf_w as usize) * 4;
        for (px, &cov_byte) in row_cov.iter().enumerate() {
            if cov_byte > 0 {
                let cov = (cov_byte as f32) / 255.0;
                let idx = row_off + px * 4;
                blend_color_cov(&mut buf[idx..idx + 4], color, cov);
            }
        }
    }
}

/// Expands stroked polylines into filled geometry and rasterizes them cleanly.
#[allow(clippy::too_many_arguments)]
pub fn rasterize_stroke(
    buf: &mut [u8],
    buf_w: u32,
    buf_h: u32,
    subpaths: &[Polyline],
    ox: f32,
    oy: f32,
    sx: f32,
    sy: f32,
    stroke_width: f32,
    cap: LineCap,
    join: LineJoin,
    color: Color,
) {
    if color.a == 0 || stroke_width <= 0.01 {
        return;
    }
    let scale = (sx + sy) * 0.5;
    let half = (stroke_width * scale) * 0.5;
    let mut polys = Vec::new();

    for sp in subpaths {
        if sp.pts.len() < 2 {
            continue;
        }
        let pts: Vec<Point> = sp
            .pts
            .iter()
            .map(|p| Point {
                x: ox + p.x * sx,
                y: oy + p.y * sy,
            })
            .collect();
        let n = pts.len();
        let segs = if sp.closed { n } else { n - 1 };

        for i in 0..segs {
            let a = pts[i];
            let b = pts[(i + 1) % n];
            let dx = b.x - a.x;
            let dy = b.y - a.y;
            let len = (dx * dx + dy * dy).sqrt();
            if len < 1e-4 {
                continue;
            }
            let nx = -dy / len * half;
            let ny = dx / len * half;
            let tx = dx / len * half;
            let ty = dy / len * half;

            let (a_ext, b_ext) = if !sp.closed && cap == LineCap::Square {
                (
                    if i == 0 { Point { x: a.x - tx, y: a.y - ty } } else { a },
                    if i + 1 == segs { Point { x: b.x + tx, y: b.y + ty } } else { b },
                )
            } else {
                (a, b)
            };

            polys.push(Polyline {
                pts: vec![
                    Point { x: a_ext.x + nx, y: a_ext.y + ny },
                    Point { x: b_ext.x + nx, y: b_ext.y + ny },
                    Point { x: b_ext.x - nx, y: b_ext.y - ny },
                    Point { x: a_ext.x - nx, y: a_ext.y - ny },
                ],
                closed: true,
            });

            if cap == LineCap::Round && !sp.closed {
                if i == 0 {
                    polys.push(circle_poly(a.x, a.y, half));
                }
                if i + 1 == segs {
                    polys.push(circle_poly(b.x, b.y, half));
                }
            }
            if join == LineJoin::Round && (sp.closed || i + 1 < segs) {
                polys.push(circle_poly(b.x, b.y, half));
            }
        }
    }

    rasterize_fill(
        buf,
        buf_w,
        buf_h,
        &polys,
        0.0,
        0.0,
        1.0,
        1.0,
        color,
        FillRule::NonZero,
    );
}

fn circle_poly(cx: f32, cy: f32, r: f32) -> Polyline {
    let segs = 12usize;
    let mut pts = Vec::with_capacity(segs);
    for i in 0..segs {
        let a = (i as f32 / segs as f32) * 2.0 * PI;
        pts.push(Point {
            x: cx + r * a.cos(),
            y: cy + r * a.sin(),
        });
    }
    Polyline { pts, closed: true }
}

pub fn svg_intrinsic_size(svg_bytes: &[u8]) -> (Option<f32>, Option<f32>) {
    let Ok(src) = std::str::from_utf8(svg_bytes) else {
        return (None, None);
    };
    let Some(svg_tag) = extract_tag_attrs(src, "svg") else {
        return (None, None);
    };
    let w = attr_val(svg_tag, "width").and_then(parse_px);
    let h = attr_val(svg_tag, "height").and_then(parse_px);
    if w.is_some() || h.is_some() {
        return (w, h);
    }
    if let Some(vb) = attr_val(svg_tag, "viewBox") {
        let nums: Vec<f32> = vb
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse().ok())
            .collect();
        if nums.len() == 4 && nums[2] > 0.0 && nums[3] > 0.0 {
            return (Some(nums[2]), Some(nums[3]));
        }
    }
    (None, None)
}

/// Renders an inline SVG XML document into a premultiplied BGRA framebuffer.
pub fn render_svg_document(svg_bytes: &[u8], out_w: u32, out_h: u32) -> Option<Vec<u8>> {
    render_svg_document_with_color(svg_bytes, out_w, out_h, Color::BLACK)
}

pub fn render_svg_document_with_color(
    svg_bytes: &[u8],
    out_w: u32,
    out_h: u32,
    current_color: Color,
) -> Option<Vec<u8>> {
    use std::collections::HashMap;
    let raw_src = std::str::from_utf8(svg_bytes).ok()?;
    let mut class_styles: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let mut id_defs: HashMap<String, String> = HashMap::new();
    let mut gradients: HashMap<String, Color> = HashMap::new();
    extract_svg_styles_and_defs(raw_src, &mut class_styles, &mut id_defs, &mut gradients);
    let expanded_buf;
    let src = if raw_src.contains("<use") && !id_defs.is_empty() {
        expanded_buf = expand_svg_uses(raw_src, &id_defs);
        expanded_buf.as_str()
    } else {
        raw_src
    };
    let (mut vb_x, mut vb_y, mut vb_w, mut vb_h) = (0.0f32, 0.0f32, out_w as f32, out_h as f32);
    let mut root_fill: Option<Color> = None;

    if let Some(svg_tag) = extract_tag_attrs(src, "svg") {
        if let Some(f) = attr_val(svg_tag, "fill") {
            if f == "none" || f == "transparent" {
                root_fill = Some(Color::TRANSPARENT);
            } else if let Some(c) = parse_svg_color(f, current_color, &gradients) {
                root_fill = Some(c);
            }
        }
        if let Some(vb) = attr_val(svg_tag, "viewBox") {
            let nums: Vec<f32> = vb
                .split(|c: char| c.is_ascii_whitespace() || c == ',')
                .filter(|s| !s.is_empty())
                .filter_map(|s| s.parse().ok())
                .collect();
            if nums.len() == 4 && nums[2] > 0.0 && nums[3] > 0.0 {
                vb_x = nums[0];
                vb_y = nums[1];
                vb_w = nums[2];
                vb_h = nums[3];
            }
        } else {
            let w = attr_val(svg_tag, "width").and_then(parse_px).unwrap_or(vb_w);
            let h = attr_val(svg_tag, "height").and_then(parse_px).unwrap_or(vb_h);
            if w > 0.0 && h > 0.0 {
                vb_w = w;
                vb_h = h;
            }
        }
    }

    let scale = (out_w as f32 / vb_w).min(out_h as f32 / vb_h);
    let ox = (out_w as f32 - vb_w * scale) * 0.5 - vb_x * scale;
    let oy = (out_h as f32 - vb_h * scale) * 0.5 - vb_y * scale;
    let mut buf = vec![0u8; (out_w as usize) * (out_h as usize) * 4];

    let mut pos = 0usize;
    let mut hidden_depth = 0i32;
    while let Some(lt) = src[pos..].find('<') {
        let start = pos + lt + 1;
        let Some(gt_rel) = src[start..].find('>') else {
            break;
        };
        let tag_body = src[start..start + gt_rel].trim();
        pos = start + gt_rel + 1;
        if tag_body.starts_with('!') || tag_body.starts_with('?') {
            continue;
        }
        if let Some(close_name) = tag_body.strip_prefix('/') {
            let cname = close_name.trim().to_ascii_lowercase();
            if matches!(
                cname.as_str(),
                "defs" | "clippath" | "mask" | "symbol" | "lineargradient" | "radialgradient" | "pattern" | "title" | "desc" | "style"
            ) {
                hidden_depth = (hidden_depth - 1).max(0);
            }
            continue;
        }
        let self_closing = tag_body.ends_with('/');
        let name = tag_body
            .split(|c: char| c.is_ascii_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "defs" | "clippath" | "mask" | "symbol" | "lineargradient" | "radialgradient" | "pattern" | "title" | "desc" | "style"
        ) {
            if !self_closing {
                hidden_depth += 1;
            }
            continue;
        }
        if hidden_depth > 0 {
            continue;
        }

        let mut vp = VectorPath::default();
        match name.as_str() {
            "path" => {
                if let Some(d) = attr_val(tag_body, "d") {
                    vp = VectorPath::from_svg_d(d);
                }
            }
            "rect" => {
                let x = attr_val(tag_body, "x").and_then(parse_px).unwrap_or(0.0);
                let y = attr_val(tag_body, "y").and_then(parse_px).unwrap_or(0.0);
                let w = attr_val(tag_body, "width").and_then(parse_px).unwrap_or(0.0);
                let h = attr_val(tag_body, "height").and_then(parse_px).unwrap_or(0.0);
                let rx = attr_val(tag_body, "rx").and_then(parse_px).unwrap_or(0.0);
                let ry = attr_val(tag_body, "ry").and_then(parse_px).unwrap_or(rx);
                if w > 0.0 && h > 0.0 {
                    vp.add_rect(x, y, w, h, rx, ry);
                }
            }
            "circle" => {
                let cx = attr_val(tag_body, "cx").and_then(parse_px).unwrap_or(0.0);
                let cy = attr_val(tag_body, "cy").and_then(parse_px).unwrap_or(0.0);
                let r = attr_val(tag_body, "r").and_then(parse_px).unwrap_or(0.0);
                if r > 0.0 {
                    vp.add_circle(cx, cy, r);
                }
            }
            "ellipse" => {
                let cx = attr_val(tag_body, "cx").and_then(parse_px).unwrap_or(0.0);
                let cy = attr_val(tag_body, "cy").and_then(parse_px).unwrap_or(0.0);
                let rx = attr_val(tag_body, "rx").and_then(parse_px).unwrap_or(0.0);
                let ry = attr_val(tag_body, "ry").and_then(parse_px).unwrap_or(0.0);
                if rx > 0.0 && ry > 0.0 {
                    vp.add_ellipse(cx, cy, rx, ry);
                }
            }
            "line" => {
                let x1 = attr_val(tag_body, "x1").and_then(parse_px).unwrap_or(0.0);
                let y1 = attr_val(tag_body, "y1").and_then(parse_px).unwrap_or(0.0);
                let x2 = attr_val(tag_body, "x2").and_then(parse_px).unwrap_or(0.0);
                let y2 = attr_val(tag_body, "y2").and_then(parse_px).unwrap_or(0.0);
                vp.subpaths.push(Polyline {
                    pts: vec![Point { x: x1, y: y1 }, Point { x: x2, y: y2 }],
                    closed: false,
                });
            }
            "polyline" | "polygon" => {
                if let Some(pts_str) = attr_val(tag_body, "points") {
                    let nums: Vec<f32> = pts_str
                        .split(|c: char| c.is_ascii_whitespace() || c == ',')
                        .filter(|s| !s.is_empty())
                        .filter_map(|s| s.parse().ok())
                        .collect();
                    let mut pts = Vec::new();
                    for chunk in nums.chunks_exact(2) {
                        pts.push(Point { x: chunk[0], y: chunk[1] });
                    }
                    if pts.len() >= 2 {
                        vp.subpaths.push(Polyline {
                            pts,
                            closed: name == "polygon",
                        });
                    }
                }
            }
            _ => continue,
        }

        if vp.subpaths.is_empty() {
            continue;
        }
        let mut fill_attr = attr_val(tag_body, "fill");
        let mut stroke_attr = attr_val(tag_body, "stroke");
        let mut sw_str = attr_val(tag_body, "stroke-width");
        let mut op_mul = attr_val(tag_body, "opacity").and_then(|o| o.trim().parse::<f32>().ok()).unwrap_or(1.0);
        if let Some(cls_str) = attr_val(tag_body, "class") {
            for cls in cls_str.split_whitespace() {
                if let Some(decls) = class_styles.get(cls) {
                    for (k, v) in decls {
                        match k.as_str() {
                            "fill" => fill_attr = Some(v.as_str()),
                            "stroke" => stroke_attr = Some(v.as_str()),
                            "stroke-width" => sw_str = Some(v.as_str()),
                            "opacity" => if let Ok(o) = v.parse::<f32>() { op_mul = o; },
                            _ => {}
                        }
                    }
                }
            }
        }
        let inline_style_owned: Vec<(String, String)> = attr_val(tag_body, "style")
            .map(parse_inline_svg_style)
            .unwrap_or_default();
        for (k, v) in &inline_style_owned {
            match k.as_str() {
                "display" if v.eq_ignore_ascii_case("none") => op_mul = 0.0,
                "fill" => fill_attr = Some(v.as_str()),
                "stroke" => stroke_attr = Some(v.as_str()),
                "stroke-width" => sw_str = Some(v.as_str()),
                "opacity" => if let Ok(o) = v.parse::<f32>() { op_mul = o; },
                _ => {}
            }
        }
        if op_mul <= 0.001 {
            continue;
        }
        let fill_color = match fill_attr {
            Some("none") | Some("transparent") => None,
            Some(v) => parse_svg_color(v, current_color, &gradients).map(|c| c.mul_alpha_f32(op_mul)),
            None => match root_fill {
                Some(c) if c.a == 0 => None,
                Some(c) => Some(c.mul_alpha_f32(op_mul)),
                None => Some(current_color.mul_alpha_f32(op_mul)),
            },
        };
        let stroke_color = match stroke_attr {
            Some("none") | Some("transparent") | None => None,
            Some(v) => parse_svg_color(v, current_color, &gradients).map(|c| c.mul_alpha_f32(op_mul)),
        };
        let sw = sw_str.and_then(parse_px).unwrap_or(1.5);
        let rule = if attr_val(tag_body, "fill-rule") == Some("evenodd") {
            FillRule::EvenOdd
        } else {
            FillRule::NonZero
        };
        let cap = match attr_val(tag_body, "stroke-linecap") {
            Some("round") => LineCap::Round,
            Some("square") => LineCap::Square,
            _ => LineCap::Butt,
        };
        let join = match attr_val(tag_body, "stroke-linejoin") {
            Some("round") => LineJoin::Round,
            Some("bevel") => LineJoin::Bevel,
            _ => LineJoin::Miter,
        };

        if let Some(fc) = fill_color {
            rasterize_fill(&mut buf, out_w, out_h, &vp.subpaths, ox, oy, scale, scale, fc, rule);
        }
        if let Some(sc) = stroke_color {
            rasterize_stroke(
                &mut buf, out_w, out_h, &vp.subpaths, ox, oy, scale, scale, sw, cap, join, sc,
            );
        }
    }

    Some(buf)
}

fn extract_tag_attrs<'a>(src: &'a str, tag: &str) -> Option<&'a str> {
    let needle = format!("<{tag}");
    let idx = src.find(&needle)?;
    let rest = &src[idx + 1..];
    let end = rest.find('>')?;
    Some(&rest[..end])
}

fn attr_val<'a>(tag_body: &'a str, key: &str) -> Option<&'a str> {
    let mut pos = 0usize;
    while pos < tag_body.len() {
        let rest = &tag_body[pos..];
        let found = rest.find(key)?;
        let kstart = pos + found;
        let ok_prefix = kstart == 0 || tag_body.as_bytes()[kstart - 1].is_ascii_whitespace();
        let after = kstart + key.len();
        if ok_prefix && after < tag_body.len() {
            let mut eq = after;
            while eq < tag_body.len() && tag_body.as_bytes()[eq].is_ascii_whitespace() {
                eq += 1;
            }
            if eq < tag_body.len() && tag_body.as_bytes()[eq] == b'=' {
                eq += 1;
                while eq < tag_body.len() && tag_body.as_bytes()[eq].is_ascii_whitespace() {
                    eq += 1;
                }
                if eq < tag_body.len() && (tag_body.as_bytes()[eq] == b'"' || tag_body.as_bytes()[eq] == b'\'') {
                    let q = tag_body.as_bytes()[eq];
                    let vstart = eq + 1;
                    if let Some(vend) = tag_body[vstart..].find(q as char) {
                        return Some(&tag_body[vstart..vstart + vend]);
                    }
                }
            }
        }
        pos = after;
    }
    None
}

fn parse_px(s: &str) -> Option<f32> {
    s.trim().trim_end_matches("px").parse().ok()
}

fn parse_svg_color(
    s: &str,
    current_color: Color,
    gradients: &std::collections::HashMap<String, Color>,
) -> Option<Color> {
    let t = s.trim();
    if let Some(rest) = t.strip_prefix("url(").and_then(|x| x.strip_suffix(')')) {
        let id = rest.trim().trim_matches(|c| c == '"' || c == '\'').trim_start_matches('#');
        return gradients.get(id).copied().filter(|c| c.a > 0);
    }
    if let Some(hex) = t.strip_prefix('#') {
        if hex.len() == 6 {
            let v = u32::from_str_radix(hex, 16).ok()?;
            return Some(Color::from_hex_u32(v));
        }
        if hex.len() == 3 {
            let b = hex.as_bytes();
            let r = u8::from_str_radix(std::str::from_utf8(&[b[0], b[0]]).ok()?, 16).ok()?;
            let g = u8::from_str_radix(std::str::from_utf8(&[b[1], b[1]]).ok()?, 16).ok()?;
            let bl = u8::from_str_radix(std::str::from_utf8(&[b[2], b[2]]).ok()?, 16).ok()?;
            return Some(Color::rgb(r, g, bl));
        }
    }
    let low = t.to_ascii_lowercase();
    if let Some(inner) = low
        .strip_prefix("rgba(")
        .or_else(|| low.strip_prefix("rgb("))
        .and_then(|x| x.strip_suffix(')'))
    {
        let clean = inner.replace('/', " ");
        let pts: Vec<&str> = clean
            .split(|c: char| c == ',' || c.is_ascii_whitespace())
            .filter(|p| !p.is_empty())
            .collect();
        if pts.len() >= 3 {
            let ch = |p: &str| -> Option<u8> {
                if let Some(pct) = p.strip_suffix('%') {
                    Some(((pct.parse::<f32>().ok()? / 100.0) * 255.0).round().clamp(0.0, 255.0) as u8)
                } else {
                    Some(p.parse::<f32>().ok()?.round().clamp(0.0, 255.0) as u8)
                }
            };
            let a = if pts.len() >= 4 {
                if let Some(pct) = pts[3].strip_suffix('%') {
                    ((pct.parse::<f32>().ok()? / 100.0) * 255.0).round().clamp(0.0, 255.0) as u8
                } else {
                    (pts[3].parse::<f32>().ok()? * 255.0).round().clamp(0.0, 255.0) as u8
                }
            } else {
                255
            };
            return Some(Color::rgba(ch(pts[0])?, ch(pts[1])?, ch(pts[2])?, a));
        }
    }
    match low.as_str() {
        "none" | "transparent" => None,
        "currentcolor" => Some(current_color),
        "black" => Some(Color::BLACK),
        "white" => Some(Color::WHITE),
        "red" => Some(Color::rgb(224, 27, 36)),
        "green" => Some(Color::rgb(46, 194, 126)),
        "lime" => Some(Color::rgb(0, 255, 0)),
        "blue" => Some(Color::rgb(53, 132, 228)),
        "cyan" | "aqua" => Some(Color::rgb(0, 242, 254)),
        "teal" => Some(Color::rgb(0, 128, 128)),
        "navy" => Some(Color::rgb(0, 0, 128)),
        "indigo" => Some(Color::rgb(75, 0, 130)),
        "purple" => Some(Color::rgb(168, 85, 247)),
        "magenta" | "fuchsia" => Some(Color::rgb(255, 0, 255)),
        "pink" => Some(Color::rgb(255, 192, 203)),
        "orange" => Some(Color::rgb(255, 165, 0)),
        "yellow" | "gold" => Some(Color::rgb(255, 215, 0)),
        "silver" => Some(Color::rgb(192, 192, 192)),
        "gray" | "grey" => Some(Color::rgb(130, 130, 130)),
        _ => None,
    }
}

fn parse_inline_svg_style(s: &str) -> Vec<(String, String)> {
    s.split(';')
        .filter_map(|d| d.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect()
}

fn extract_svg_styles_and_defs(
    src: &str,
    classes: &mut std::collections::HashMap<String, Vec<(String, String)>>,
    defs: &mut std::collections::HashMap<String, String>,
    gradients: &mut std::collections::HashMap<String, Color>,
) {
    let empty_grads = std::collections::HashMap::new();
    for gtag in ["linearGradient", "radialGradient"] {
        let open_pat = format!("<{gtag}");
        let close_pat = format!("</{gtag}>");
        let mut p = 0usize;
        while let Some(rel) = src[p..].find(&open_pat) {
            let st = p + rel;
            let Some(gt) = src[st..].find('>') else { break };
            let attrs = &src[st..st + gt];
            if let Some(cl_rel) = src[st + gt + 1..].find(&close_pat) {
                if let Some(id) = attr_val(attrs, "id") {
                    let inner = &src[st + gt + 1..st + gt + 1 + cl_rel];
                    let mut r_sum = 0.0f32;
                    let mut g_sum = 0.0f32;
                    let mut b_sum = 0.0f32;
                    let mut a_sum = 0.0f32;
                    let mut count = 0.0f32;
                    let mut s_pos = 0usize;
                    while let Some(s_rel) = inner[s_pos..].find("<stop") {
                        let s_st = s_pos + s_rel;
                        let Some(s_gt) = inner[s_st..].find('>') else { break };
                        let s_attrs = &inner[s_st..s_st + s_gt];
                        let mut col_str = attr_val(s_attrs, "stop-color");
                        let mut stop_op = attr_val(s_attrs, "stop-opacity")
                            .and_then(|v| v.trim().parse::<f32>().ok())
                            .unwrap_or(1.0);
                        let style_decls = attr_val(s_attrs, "style").map(parse_inline_svg_style).unwrap_or_default();
                        for (k, v) in &style_decls {
                            if k == "stop-color" { col_str = Some(v.as_str()); }
                            if k == "stop-opacity" {
                                if let Ok(o) = v.parse::<f32>() { stop_op = o; }
                            }
                        }
                        if let Some(c) = col_str.and_then(|cs| parse_svg_color(cs, Color::BLACK, &empty_grads)) {
                            let w = stop_op.clamp(0.0, 1.0);
                            r_sum += c.r as f32 * w;
                            g_sum += c.g as f32 * w;
                            b_sum += c.b as f32 * w;
                            a_sum += c.a as f32 * w;
                            count += 1.0;
                        }
                        s_pos = s_st + s_gt + 1;
                    }
                    if count > 0.0 && a_sum > 0.0 {
                        let weight_total = (a_sum / 255.0).max(0.001);
                        gradients.insert(
                            id.to_string(),
                            Color::rgba(
                                (r_sum / weight_total).round().clamp(0.0, 255.0) as u8,
                                (g_sum / weight_total).round().clamp(0.0, 255.0) as u8,
                                (b_sum / weight_total).round().clamp(0.0, 255.0) as u8,
                                (a_sum / count).round().clamp(0.0, 255.0) as u8,
                            ),
                        );
                    }
                }
                p = st + gt + 1 + cl_rel + close_pat.len();
            } else {
                p = st + gt + 1;
            }
        }
    }
    let mut pos = 0usize;
    while let Some(s_rel) = src[pos..].find("<style") {
        let start = pos + s_rel;
        let Some(gt) = src[start..].find('>') else { break };
        let body_start = start + gt + 1;
        let Some(end_rel) = src[body_start..].find("</style>") else { break };
        let css = &src[body_start..body_start + end_rel];
        for rule in css.split('}') {
            if let Some((sel, body)) = rule.split_once('{') {
                let decls = parse_inline_svg_style(body);
                for s_part in sel.split(',') {
                    if let Some(cls) = s_part.trim().strip_prefix('.') {
                        let cls_name = cls.split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_').next().unwrap_or("");
                        if !cls_name.is_empty() {
                            classes.entry(cls_name.to_string()).or_default().extend(decls.clone());
                        }
                    }
                }
            }
        }
        pos = body_start + end_rel + 8;
    }

    for tag_name in ["symbol", "g", "path", "rect", "circle"] {
        let open_pat = format!("<{tag_name}");
        let close_pat = format!("</{tag_name}>");
        let mut p = 0usize;
        while let Some(rel) = src[p..].find(&open_pat) {
            let st = p + rel;
            let Some(gt) = src[st..].find('>') else { break };
            let attrs = &src[st..st + gt];
            let self_close = attrs.ends_with('/');
            if self_close {
                if let Some(id) = attr_val(attrs, "id") {
                    defs.insert(id.to_string(), src[st..=st + gt].to_string());
                }
                p = st + gt + 1;
            } else if let Some(cl_rel) = src[st + gt + 1..].find(&close_pat) {
                if let Some(id) = attr_val(attrs, "id") {
                    let inner = &src[st + gt + 1..st + gt + 1 + cl_rel];
                    defs.insert(id.to_string(), inner.to_string());
                }
                p = st + gt + 1 + cl_rel + close_pat.len();
            } else {
                p = st + gt + 1;
            }
        }
    }
}

fn expand_svg_uses(src: &str, defs: &std::collections::HashMap<String, String>) -> String {
    let mut out = String::with_capacity(src.len());
    let mut pos = 0usize;
    while let Some(rel) = src[pos..].find("<use") {
        let st = pos + rel;
        out.push_str(&src[pos..st]);
        let Some(gt) = src[st..].find('>') else {
            out.push_str(&src[st..]);
            return out;
        };
        let tag_body = &src[st..st + gt];
        let href = attr_val(tag_body, "href").or_else(|| attr_val(tag_body, "xlink:href"));
        if let Some(id_ref) = href.and_then(|h| h.trim().strip_prefix('#')) {
            if let Some(snippet) = defs.get(id_ref) {
                out.push_str(snippet);
            }
        }
        pos = st + gt + 1;
    }
    out.push_str(&src[pos..]);
    out
}
