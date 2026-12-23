use crate::layout::{sticky_vertical_offset, BoxKind, LayoutBox};
use std::collections::HashMap;
use tiwut_dom::css::{ComputedStyle, CssColor, Overflow, TextDecoration};
use tiwut_dom::dom::{Document, NodeId};
use tiwut_gfx::svg::render_svg_document_with_color;
use tiwut_gfx::{Canvas, Color, DecodedImage, GlyphCache, Rect};
use tiwut_platform::fonts::create_font;

#[inline]
fn to_gfx_color(c: CssColor) -> Color {
    Color::rgba(c.r, c.g, c.b, c.a)
}

pub fn paint_document(
    canvas: &mut Canvas<'_>,
    glyphs: &mut GlyphCache,
    doc: &Document,
    styles: &[ComputedStyle],
    root: &LayoutBox,
    images: &HashMap<String, DecodedImage>,
    svg_cache: &mut HashMap<String, Vec<u8>>,
    scroll_y: f32,
    _dark_mode: bool,
) {
    let html_bg = doc
        .document_element()
        .map(|h| styles[h.0].background_color)
        .filter(|c| c.a > 0);
    let bg = html_bg
        .or_else(|| {
            doc.body()
                .map(|b| styles[b.0].background_color)
                .filter(|c| c.a > 0)
        })
        .unwrap_or(CssColor::WHITE);
    canvas.clear(to_gfx_color(bg));

    let skip_body_bg = html_bg.is_none();
    let mut top_overlays = Vec::new();
    paint_subtree(
        canvas,
        glyphs,
        doc,
        styles,
        root,
        images,
        svg_cache,
        scroll_y,
        &mut top_overlays,
        false,
        true,
        skip_body_bg,
        false,
        0.0,
    );
    paint_overlays(
        canvas,
        glyphs,
        doc,
        styles,
        &mut top_overlays,
        images,
        svg_cache,
        scroll_y,
        skip_body_bg,
        false,
    );
}

fn collect_neg_stacking<'a>(
    lb: &'a LayoutBox,
    styles: &[ComputedStyle],
    out_neg: &mut Vec<(&'a LayoutBox, f32)>,
    scroll_y: f32,
    view_h: f32,
    sticky_dy: f32,
) {
    for ch in &lb.children {
        let st = &styles[ch.style_idx.min(styles.len().saturating_sub(1))];
        if st.sr_clip_hidden || st.scale_zero || st.opacity <= 0.001 {
            continue;
        }
        if ch.z_index < 0 {
            out_neg.push((ch, sticky_dy));
            continue;
        }
        if ch.is_fixed || ch.z_index > 0 {
            continue;
        }
        let clipped = matches!(st.overflow_x, Overflow::Hidden | Overflow::Scroll | Overflow::Auto)
            || matches!(st.overflow_y, Overflow::Hidden | Overflow::Scroll | Overflow::Auto);
        if !clipped {
            let next_sticky = sticky_dy + sticky_vertical_offset(st, ch.rect.y + sticky_dy, scroll_y, view_h, ch.is_fixed);
            collect_neg_stacking(ch, styles, out_neg, scroll_y, view_h, next_sticky);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_overlays<'a>(
    canvas: &mut Canvas<'_>,
    glyphs: &mut GlyphCache,
    doc: &Document,
    styles: &[ComputedStyle],
    overlays: &mut Vec<(&'a LayoutBox, f32)>,
    images: &HashMap<String, DecodedImage>,
    svg_cache: &mut HashMap<String, Vec<u8>>,
    scroll_y: f32,
    skip_body_bg: bool,
    in_fixed: bool,
) {
    overlays.sort_by_key(|(b, _)| (b.z_index, b.is_fixed));
    for (ov, base_sticky) in overlays.drain(..) {
        let mut nested = Vec::new();
        paint_subtree(
            canvas,
            glyphs,
            doc,
            styles,
            ov,
            images,
            svg_cache,
            scroll_y,
            &mut nested,
            false,
            true,
            skip_body_bg,
            in_fixed || ov.is_fixed,
            base_sticky,
        );
        if !nested.is_empty() {
            paint_overlays(
                canvas,
                glyphs,
                doc,
                styles,
                &mut nested,
                images,
                svg_cache,
                scroll_y,
                skip_body_bg,
                in_fixed || ov.is_fixed,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_subtree<'a>(
    canvas: &mut Canvas<'_>,
    glyphs: &mut GlyphCache,
    doc: &Document,
    styles: &[ComputedStyle],
    lb: &'a LayoutBox,
    images: &HashMap<String, DecodedImage>,
    svg_cache: &mut HashMap<String, Vec<u8>>,
    scroll_y: f32,
    out_overlays: &mut Vec<(&'a LayoutBox, f32)>,
    check_stacking: bool,
    is_stacking_root: bool,
    skip_body_bg: bool,
    in_fixed: bool,
    sticky_dy: f32,
) {
    let st = &styles[lb.style_idx.min(styles.len().saturating_sub(1))];
    if st.sr_clip_hidden || st.scale_zero || st.opacity <= 0.001 {
        return;
    }

    if check_stacking && (lb.is_fixed || lb.z_index != 0) {
        if lb.z_index >= 0 || !is_stacking_root {
            out_overlays.push((lb, sticky_dy));
        }
        return;
    }

    let effective_fixed = in_fixed || lb.is_fixed;
    let view_h = canvas.height as f32 / canvas.scale;
    let total_sticky = sticky_dy + sticky_vertical_offset(st, lb.rect.y + sticky_dy, scroll_y, view_h, effective_fixed);
    let dy = if effective_fixed { 0.0 } else { -scroll_y + total_sticky };
    let r = Rect::new(lb.rect.x, lb.rect.y + dy, lb.rect.w, lb.rect.h);
    let cr = Rect::new(
        lb.content_rect.x,
        lb.content_rect.y + dy,
        lb.content_rect.w,
        lb.content_rect.h,
    );

    let clip_x = matches!(st.overflow_x, Overflow::Hidden | Overflow::Scroll | Overflow::Auto);
    let clip_y = matches!(st.overflow_y, Overflow::Hidden | Overflow::Scroll | Overflow::Auto);
    let clipped = clip_x || clip_y;

    if !effective_fixed && (clip_y || lb.children.is_empty()) && (r.y + r.h < -80.0 || r.y > view_h + 80.0) {
        return;
    }

    let pushed_opacity = if st.opacity < 0.999 {
        canvas.push_opacity(st.opacity);
        true
    } else {
        false
    };

    if !st.visibility_hidden {
        let hide_body_bg = skip_body_bg && lb.node.is_some() && lb.node == doc.body();
        draw_box_self(canvas, glyphs, doc, styles, lb, st, r, cr, images, svg_cache, hide_body_bg);
    }

    let mut neg_here = Vec::new();
    if is_stacking_root || clipped {
        collect_neg_stacking(lb, styles, &mut neg_here, scroll_y, view_h, total_sticky);
    }

    if clipped {
        let clip_rect = match (clip_x, clip_y) {
            (true, true) => r,
            (true, false) => Rect::new(r.x, -1.0e5, r.w, 2.0e5),
            (false, true) => Rect::new(-1.0e5, r.y, 2.0e5, r.h),
            (false, false) => r,
        };
        canvas.push_clip(clip_rect, if clip_x && clip_y { Some(lb.radii) } else { None });
        if !neg_here.is_empty() {
            paint_overlays(
                canvas,
                glyphs,
                doc,
                styles,
                &mut neg_here,
                images,
                svg_cache,
                scroll_y,
                skip_body_bg,
                effective_fixed,
            );
        }
        let mut local_overlays = Vec::new();
        for ch in &lb.children {
            let cst = &styles[ch.style_idx.min(styles.len().saturating_sub(1))];
            if cst.sr_clip_hidden || cst.scale_zero || cst.opacity <= 0.001 || ch.z_index < 0 {
                continue;
            }
            paint_subtree(
                canvas,
                glyphs,
                doc,
                styles,
                ch,
                images,
                svg_cache,
                scroll_y,
                &mut local_overlays,
                true,
                false,
                skip_body_bg,
                effective_fixed,
                total_sticky,
            );
        }
        if !local_overlays.is_empty() {
            paint_overlays(
                canvas,
                glyphs,
                doc,
                styles,
                &mut local_overlays,
                images,
                svg_cache,
                scroll_y,
                skip_body_bg,
                effective_fixed,
            );
        }
        canvas.pop();
    } else {
        if !neg_here.is_empty() {
            paint_overlays(
                canvas,
                glyphs,
                doc,
                styles,
                &mut neg_here,
                images,
                svg_cache,
                scroll_y,
                skip_body_bg,
                effective_fixed,
            );
        }
        for ch in &lb.children {
            if ch.z_index < 0 {
                continue;
            }
            paint_subtree(
                canvas,
                glyphs,
                doc,
                styles,
                ch,
                images,
                svg_cache,
                scroll_y,
                out_overlays,
                true,
                false,
                skip_body_bg,
                effective_fixed,
                total_sticky,
            );
        }
    }

    if pushed_opacity {
        canvas.pop();
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_box_self(
    canvas: &mut Canvas<'_>,
    glyphs: &mut GlyphCache,
    doc: &Document,
    styles: &[ComputedStyle],
    lb: &LayoutBox,
    st: &ComputedStyle,
    r: Rect,
    cr: Rect,
    images: &HashMap<String, DecodedImage>,
    svg_cache: &mut HashMap<String, Vec<u8>>,
    skip_bg_fill: bool,
) {
    match &lb.kind {
        BoxKind::Block | BoxKind::Hr => {
            if let Some(bs) = &st.box_shadow {
                canvas.draw_box_shadow(
                    r,
                    lb.radii,
                    bs.offset_x,
                    bs.offset_y,
                    bs.blur,
                    bs.spread,
                    to_gfx_color(bs.color),
                );
            }
            if let Some(mask_url) = st.mask_image.as_deref() {
                if let Some(img) = images.get(mask_url) {
                    let tint = if st.background_color.a > 0 {
                        to_gfx_color(st.background_color)
                    } else {
                        to_gfx_color(st.color)
                    };
                    if r.w >= 0.5 && r.h >= 0.5 {
                        canvas.draw_tinted_mask_rgba(r, img.width, img.height, &img.rgba, tint, lb.radii);
                    }
                }
            } else {
                if !skip_bg_fill && st.background_color.a > 0 {
                    canvas.fill_rounded_rect(r, lb.radii, to_gfx_color(st.background_color));
                }
                if let Some(grad) = &st.background_gradient {
                    let stops: Vec<(f32, Color)> =
                        grad.stops.iter().map(|(p, c)| (*p, to_gfx_color(*c))).collect();
                    canvas.fill_linear_gradient(r, lb.radii, grad.angle_deg, &stops);
                }
                if let Some(bg_url) = st.background_image.as_deref() {
                    if let Some(img) = images.get(bg_url) {
                        if r.w >= 0.5 && r.h >= 0.5 {
                            canvas.draw_image_rgba(r, img.width, img.height, &img.rgba, lb.radii);
                        }
                    }
                } else if let Some(el) = lb.node.and_then(|nid| doc.element(nid)) {
                    if el.tag != "img" {
                        if let Some(ds) = el.block_media_src() {
                            if let Some(img) = images.get(ds) {
                                if cr.w >= 0.5 && cr.h >= 0.5 {
                                    canvas.draw_image_rgba(cr, img.width, img.height, &img.rgba, lb.radii);
                                }
                            }
                        }
                    }
                }
            }
            draw_box_borders(canvas, lb, st, r);
        }
        BoxKind::ListBullet => {
            canvas.fill_rounded_rect(r, [2.5; 4], to_gfx_color(st.color));
        }
        BoxKind::TextRun(text) => {
            let font = create_font(&st.font_family, st.font_size, st.font_weight, st.font_italic);
            let (_, fm) = glyphs.measure(font, "M");
            let baseline = r.y + (r.h - (fm.ascent + fm.descent)) * 0.5 + fm.ascent;
            let col = to_gfx_color(st.color);
            if text != " " {
                canvas.draw_text(glyphs, font, text, r.x, baseline, col);
            }
            match st.text_decoration {
                TextDecoration::Underline => {
                    canvas.fill_rect(Rect::new(r.x, baseline + 2.0, r.w, 1.2), col);
                }
                TextDecoration::LineThrough => {
                    canvas.fill_rect(Rect::new(r.x, r.y + r.h * 0.52, r.w, 1.2), col);
                }
                TextDecoration::None => {}
            }
        }
        BoxKind::Image { src } => {
            if st.background_color.a > 0 {
                canvas.fill_rounded_rect(r, lb.radii, to_gfx_color(st.background_color));
            }
            if let Some(img) = images.get(src) {
                if cr.w >= 0.5 && cr.h >= 0.5 {
                    canvas.draw_image_rgba(cr, img.width, img.height, &img.rgba, lb.radii);
                }
            }
            draw_box_borders(canvas, lb, st, r);
        }
        BoxKind::Svg { markup } => {
            if st.background_color.a > 0 {
                canvas.fill_rounded_rect(r, lb.radii, to_gfx_color(st.background_color));
            }
            draw_box_borders(canvas, lb, st, r);
            if cr.w < 0.5 || cr.h < 0.5 {
                return;
            }
            let pw = (cr.w * canvas.scale).round().max(1.0) as u32;
            let ph = (cr.h * canvas.scale).round().max(1.0) as u32;
            let col = to_gfx_color(st.color);
            let key = format!(
                "{pw}x{ph}:{:02x}{:02x}{:02x}{:02x}:{markup}",
                col.r, col.g, col.b, col.a
            );
            let px_bgra = svg_cache.entry(key).or_insert_with(|| {
                render_svg_document_with_color(markup.as_bytes(), pw, ph, col).unwrap_or_default()
            });
            if px_bgra.len() == (pw as usize) * (ph as usize) * 4 {
                let mut rgba = Vec::with_capacity(px_bgra.len());
                for c in px_bgra.chunks_exact(4) {
                    let a = c[3];
                    if a == 0 {
                        rgba.extend_from_slice(&[0, 0, 0, 0]);
                    } else if a == 255 {
                        rgba.extend_from_slice(&[c[2], c[1], c[0], 255]);
                    } else {
                        rgba.extend_from_slice(&[
                            ((c[2] as u16 * 255) / a as u16).min(255) as u8,
                            ((c[1] as u16 * 255) / a as u16).min(255) as u8,
                            ((c[0] as u16 * 255) / a as u16).min(255) as u8,
                            a,
                        ]);
                    }
                }
                canvas.draw_image_rgba(cr, pw, ph, &rgba, lb.radii);
            }
        }
        BoxKind::FormInput {
            is_button,
            is_checkbox,
            is_radio,
            placeholder,
        } => {
            paint_form_control(
                canvas,
                glyphs,
                doc,
                st,
                lb.node,
                r,
                lb.radii,
                *is_button,
                *is_checkbox,
                *is_radio,
                placeholder,
                false,
            );
        }
        BoxKind::FormTextArea => {
            paint_form_control(
                canvas,
                glyphs,
                doc,
                st,
                lb.node,
                r,
                lb.radii,
                false,
                false,
                false,
                "",
                true,
            );
        }
        BoxKind::Inline | BoxKind::Br => {}
    }
    let _ = styles;
}

fn draw_box_borders(canvas: &mut Canvas<'_>, lb: &LayoutBox, st: &ComputedStyle, r: Rect) {
    let max_bw = lb.border.iter().copied().fold(0.0f32, f32::max);
    if max_bw <= 0.01 {
        return;
    }
    if (lb.border[0] - max_bw).abs() < 0.1
        && (lb.border[1] - max_bw).abs() < 0.1
        && (lb.border[2] - max_bw).abs() < 0.1
        && (lb.border[3] - max_bw).abs() < 0.1
    {
        if st.border_color[0].a > 0 {
            canvas.stroke_rounded_rect(r, lb.radii, max_bw, to_gfx_color(st.border_color[0]));
        }
    } else {
        if lb.border[0] > 0.0 && st.border_color[0].a > 0 {
            canvas.fill_rect(Rect::new(r.x, r.y, r.w, lb.border[0]), to_gfx_color(st.border_color[0]));
        }
        if lb.border[1] > 0.0 && st.border_color[1].a > 0 {
            canvas.fill_rect(Rect::new(r.x + r.w - lb.border[1], r.y, lb.border[1], r.h), to_gfx_color(st.border_color[1]));
        }
        if lb.border[2] > 0.0 && st.border_color[2].a > 0 {
            canvas.fill_rect(Rect::new(r.x, r.y + r.h - lb.border[2], r.w, lb.border[2]), to_gfx_color(st.border_color[2]));
        }
        if lb.border[3] > 0.0 && st.border_color[3].a > 0 {
            canvas.fill_rect(Rect::new(r.x, r.y, lb.border[3], r.h), to_gfx_color(st.border_color[3]));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_form_control(
    canvas: &mut Canvas<'_>,
    glyphs: &mut GlyphCache,
    doc: &Document,
    st: &ComputedStyle,
    node: Option<NodeId>,
    r: Rect,
    radii: [f32; 4],
    is_button: bool,
    is_checkbox: bool,
    is_radio: bool,
    placeholder: &str,
    _is_textarea: bool,
) {
    let focused = node.is_some() && doc.focused == node;
    let has_bg = st.background_color.a > 0;
    let bg = if has_bg {
        to_gfx_color(st.background_color)
    } else {
        Color::rgba(0, 0, 0, 0)
    };
    let bw = st.border_width.iter().copied().fold(0.0f32, f32::max);
    let border_col = if focused {
        Some(Color::rgb(53, 132, 228))
    } else if bw > 0.01 && st.border_color[0].a > 0 {
        Some(to_gfx_color(st.border_color[0]))
    } else {
        None
    };

    if is_checkbox || is_radio {
        let rad = if is_radio { [r.w * 0.5; 4] } else { [4.0; 4] };
        let checked = node.is_some_and(|n| doc.is_checked(n));
        if checked {
            canvas.fill_rounded_rect(r, rad, Color::rgb(53, 132, 228));
            if is_radio {
                canvas.fill_rounded_rect(r.inset(4.5), [4.0; 4], Color::WHITE);
            } else {
                canvas.draw_svg_path("M 5 12.5 L 10 17 L 19 7.5", r, Color::WHITE, false, 2.5);
            }
        } else {
            if has_bg {
                canvas.fill_rounded_rect(r, rad, bg);
            }
            if let Some(bc) = border_col {
                canvas.stroke_rounded_rect(r, rad, 1.5, bc);
            } else {
                canvas.stroke_rounded_rect(r, rad, 1.5, Color::rgba(140, 140, 140, 160));
            }
        }
        return;
    }

    if has_bg {
        canvas.fill_rounded_rect(r, radii, bg);
    }
    if let Some(bc) = border_col {
        canvas.stroke_rounded_rect(r, radii, if focused { 1.8 } else { bw.max(1.0) }, bc);
    }

    let text = if is_button {
        node.map(|n| doc.text_content(n))
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                node.and_then(|n| doc.element(n))
                    .and_then(|e| e.get_attr("value"))
                    .map(|s| s.to_string())
            })
            .unwrap_or_default()
    } else {
        node.map(|n| doc.input_value(n)).unwrap_or_default()
    };

    let display_text = if text.is_empty() {
        placeholder.to_string()
    } else {
        text.clone()
    };
    if display_text.is_empty() && !focused {
        return;
    }
    let text_col = if text.is_empty() {
        to_gfx_color(st.color).mul_alpha_f32(0.5)
    } else {
        to_gfx_color(st.color)
    };
    let font = create_font(&st.font_family, st.font_size, st.font_weight, st.font_italic);
    let (tw, fm) = glyphs.measure(font, &display_text);
    let tx = if is_button {
        r.x + (r.w - tw) * 0.5
    } else {
        r.x + 10.0
    };
    let baseline = r.y + (r.h - (fm.ascent + fm.descent)) * 0.5 + fm.ascent;
    canvas.push_clip(r.inset(2.0), None);
    if !display_text.is_empty() {
        canvas.draw_text(glyphs, font, &display_text, tx, baseline, text_col);
    }
    if focused && !is_button {
        let (val_w, _) = glyphs.measure(font, &text);
        canvas.fill_rect(
            Rect::new(r.x + 10.0 + val_w + 1.0, r.y + 6.0, 1.5, (r.h - 12.0).max(8.0)),
            Color::rgb(53, 132, 228),
        );
    }
    canvas.pop();
}
