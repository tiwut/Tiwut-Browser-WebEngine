//! From-scratch CSS layout engine: Block, Inline, Floats, Flexbox, CSS Grid, Tables, and Positioning.

use std::collections::HashMap;
use tiwut_dom::css::{
    AlignItems, BoxSizing, CalcTerm, Clear, ComputedStyle, Display, FlexDirection, FlexWrap,
    Float, GridTemplate, GridTrack, JustifyContent, Length, Overflow, Position, TextAlign,
    TextDecoration, WhiteSpace,
};
use tiwut_dom::dom::{Document, ElementData, NodeId, NodeKind};
use tiwut_gfx::svg::svg_intrinsic_size;
use tiwut_gfx::{DecodedImage, GlyphCache, Rect};
use tiwut_platform::fonts::create_font;
use tiwut_platform::window::CursorKind;

#[derive(Debug, Clone)]
pub enum BoxKind {
    Block,
    Inline,
    TextRun(String),
    Image { src: String },
    Svg { markup: String },
    FormInput { is_button: bool, is_checkbox: bool, is_radio: bool, placeholder: String },
    FormTextArea,
    Hr,
    Br,
    ListBullet,
}

#[derive(Debug, Clone)]
pub struct LayoutBox {
    pub node: Option<NodeId>,
    pub kind: BoxKind,
    pub rect: Rect,
    pub content_rect: Rect,
    pub padding: [f32; 4],
    pub border: [f32; 4],
    pub radii: [f32; 4],
    pub style_idx: usize,
    pub z_index: i32,
    pub is_fixed: bool,
    pub children: Vec<LayoutBox>,
}

#[derive(Debug, Clone)]
pub struct HitResult {
    pub node: Option<NodeId>,
    pub link_href: Option<String>,
    pub cursor: CursorKind,
    pub clickable: Option<NodeId>,
}

#[derive(Clone, Copy)]
struct DeferredAbs {
    node: NodeId,
    static_x: f32,
    static_y: f32,
}

#[derive(Clone, Copy)]
struct FloatBox {
    rect: Rect,
    side: Float,
}

#[derive(Clone, Copy)]
struct BlockConstraints {
    avail_w: f32,
    avail_h: Option<f32>,
    forced_w: Option<f32>,
    forced_h: Option<f32>,
    shrink_to_fit: bool,
    ignore_auto_h_margins: bool,
}

impl BlockConstraints {
    fn flow(avail_w: f32, avail_h: Option<f32>) -> Self {
        Self {
            avail_w,
            avail_h,
            forced_w: None,
            forced_h: None,
            shrink_to_fit: false,
            ignore_auto_h_margins: false,
        }
    }
}

struct LayoutCtx<'a> {
    doc: &'a Document,
    styles: &'a [ComputedStyle],
    images: &'a HashMap<String, DecodedImage>,
    glyphs: &'a mut GlyphCache,
    vw: f32,
    vh: f32,
    rem_px: f32,
    root_node: NodeId,
    body_node: Option<NodeId>,
    floats: Vec<FloatBox>,
    fixed_nodes: Vec<NodeId>,
}

pub fn build_layout(
    doc: &Document,
    styles: &[ComputedStyle],
    images: &HashMap<String, DecodedImage>,
    glyphs: &mut GlyphCache,
    vw: f32,
    vh: f32,
) -> LayoutBox {
    let rem_px = doc
        .document_element()
        .map(|id| styles[id.0].font_size)
        .unwrap_or(16.0);
    let root_node = doc.document_element().unwrap_or(doc.root);
    let body_node = doc.body();
    let mut ctx = LayoutCtx {
        doc,
        styles,
        images,
        glyphs,
        vw,
        vh,
        rem_px,
        root_node,
        body_node,
        floats: Vec::new(),
        fixed_nodes: Vec::new(),
    };

    let mut root_abs = Vec::new();
    let mut root_lb = layout_block_element(
        &mut ctx,
        root_node,
        0.0,
        0.0,
        BlockConstraints::flow(vw, Some(vh)),
        &mut root_abs,
    );

    // Lay out fixed-positioned nodes relative to the initial viewport (0, 0, vw, vh).
    while !ctx.fixed_nodes.is_empty() {
        let fixed_batch = std::mem::take(&mut ctx.fixed_nodes);
        for fnode in fixed_batch {
            let mut nested_abs = Vec::new();
            let mut fb = layout_absolute_element(
                &mut ctx,
                DeferredAbs {
                    node: fnode,
                    static_x: 0.0,
                    static_y: 0.0,
                },
                0.0,
                0.0,
                vw,
                vh,
                true,
                &mut nested_abs,
            );
            fb.is_fixed = true;
            root_lb.children.push(fb);
            if !nested_abs.is_empty() {
                for na in nested_abs {
                    let mut ab = layout_absolute_element(&mut ctx, na, 0.0, 0.0, vw, vh, false, &mut Vec::new());
                    ab.is_fixed = true;
                    root_lb.children.push(ab);
                }
            }
        }
    }

    root_lb
}

pub fn document_scroll_height(root: &LayoutBox, styles: &[ComputedStyle]) -> f32 {
    max_content_bottom(root, styles).max(root.rect.h)
}

fn max_content_bottom(lb: &LayoutBox, styles: &[ComputedStyle]) -> f32 {
    if lb.is_fixed {
        return 0.0;
    }
    let st = &styles[lb.style_idx.min(styles.len().saturating_sub(1))];
    if st.sr_clip_hidden || st.scale_zero {
        return 0.0;
    }
    let self_bottom = (lb.rect.y + lb.rect.h).max(0.0);
    if matches!(
        st.overflow_y,
        Overflow::Hidden | Overflow::Scroll | Overflow::Auto
    ) {
        return self_bottom;
    }
    let mut best = self_bottom;
    for ch in &lb.children {
        best = best.max(max_content_bottom(ch, styles));
    }
    best
}

fn has_percent_in_calc(term: &CalcTerm) -> bool {
    match term {
        CalcTerm::Val(l) => has_percent(l),
        CalcTerm::Num(_) => false,
        CalcTerm::Add(a, b)
        | CalcTerm::Sub(a, b)
        | CalcTerm::Mul(a, b)
        | CalcTerm::Div(a, b) => has_percent_in_calc(a) || has_percent_in_calc(b),
        CalcTerm::Min(items) | CalcTerm::Max(items) => items.iter().any(has_percent_in_calc),
        CalcTerm::Clamp(lo, mid, hi) => {
            has_percent_in_calc(lo) || has_percent_in_calc(mid) || has_percent_in_calc(hi)
        }
    }
}

fn has_percent(len: &Length) -> bool {
    match len {
        Length::Percent(_) => true,
        Length::Calc(expr) => has_percent_in_calc(expr),
        _ => false,
    }
}

fn resolve_definite(
    len: &Length,
    avail: Option<f32>,
    em: f32,
    rem: f32,
    vw: f32,
    vh: f32,
) -> Option<f32> {
    if matches!(len, Length::Auto | Length::None) {
        return None;
    }
    if avail.is_none() && has_percent(len) {
        return None;
    }
    len.resolve(avail.unwrap_or(0.0), em, rem, vw, vh)
}

fn parse_html_length(val: &str) -> Option<Length> {
    let t = val.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(p) = t.strip_suffix('%') {
        p.trim().parse::<f32>().ok().map(Length::Percent)
    } else if let Some(px) = t.strip_suffix("px") {
        px.trim().parse::<f32>().ok().map(Length::Px)
    } else {
        t.parse::<f32>().ok().map(Length::Px)
    }
}

fn layout_block_element(
    ctx: &mut LayoutCtx<'_>,
    node: NodeId,
    x: f32,
    y: f32,
    bc: BlockConstraints,
    out_abs: &mut Vec<DeferredAbs>,
) -> LayoutBox {
    let st = &ctx.styles[node.0];
    let em = st.font_size;
    let margin = resolve_edges(&st.margin, bc.avail_w, em, ctx.rem_px, ctx.vw, ctx.vh);
    let padding = resolve_edges(&st.padding, bc.avail_w, em, ctx.rem_px, ctx.vw, ctx.vh);
    let border = st.border_width;

    if let Some(el) = ctx.doc.element(node) {
        if el.tag == "hr" {
            let (border_w, auto_ml, auto_mr) = compute_block_width(
                ctx,
                node,
                st,
                &bc,
                margin,
                padding,
                border,
                em,
            );
            let _ = auto_mr;
            let h = border[0].max(1.0);
            let box_x = x + auto_ml;
            let box_y = y + margin[0];
            let border_h = h + padding[0] + padding[2];
            let radii = resolve_radii(&st.border_radius, border_w, border_h, em, ctx.rem_px, ctx.vw, ctx.vh);
            return LayoutBox {
                node: Some(node),
                kind: BoxKind::Hr,
                rect: Rect::new(box_x, box_y, border_w, border_h),
                content_rect: Rect::new(box_x + border[3] + padding[3], box_y + border[0] + padding[0], (border_w - padding[1] - padding[3]).max(0.0), h),
                padding,
                border,
                radii,
                style_idx: node.0,
                z_index: st.z_index.unwrap_or(0),
                is_fixed: st.position == Position::Fixed,
                children: Vec::new(),
            };
        }
        if el.tag == "svg" {
            let (cw, ch) = measure_svg_size(ctx, node, el, st, bc.avail_w, bc.avail_h);
            let ml = if st.margin[3] == Length::Auto { 0.0 } else { margin[3] };
            let (border_w, box_x) = if let Some(fw) = bc.forced_w {
                (fw, x + ml)
            } else {
                let target_w = cw + padding[1] + padding[3] + border[1] + border[3];
                if st.margin[3] == Length::Auto && st.margin[1] == Length::Auto && !bc.ignore_auto_h_margins && !bc.shrink_to_fit {
                    let rem_x = (bc.avail_w - target_w).max(0.0);
                    (target_w, x + rem_x * 0.5)
                } else {
                    (target_w, x + ml)
                }
            };
            let box_y = y + margin[0];
            let border_h = bc.forced_h.unwrap_or(ch + padding[0] + padding[2] + border[0] + border[2]);
            let radii = resolve_radii(&st.border_radius, border_w, border_h, em, ctx.rem_px, ctx.vw, ctx.vh);
            let markup = ctx.doc.serialize_outer_html(node);
            return LayoutBox {
                node: Some(node),
                kind: BoxKind::Svg { markup },
                rect: Rect::new(box_x, box_y, border_w, border_h),
                content_rect: Rect::new(
                    box_x + border[3] + padding[3],
                    box_y + border[0] + padding[0],
                    (border_w - padding[1] - padding[3] - border[1] - border[3]).max(0.0),
                    (border_h - padding[0] - padding[2] - border[0] - border[2]).max(0.0),
                ),
                padding,
                border,
                radii,
                style_idx: node.0,
                z_index: st.z_index.unwrap_or(0),
                is_fixed: st.position == Position::Fixed,
                children: Vec::new(),
            };
        }
        if el.tag == "img" {
            let (mut cw, mut ch) = measure_img_size(ctx, node, bc.avail_w, bc.avail_h);
            if let Some(fw) = bc.forced_w {
                let inner = (fw - padding[1] - padding[3] - border[1] - border[3]).max(0.0);
                if cw > 0.0 && ch > 0.0 && st.height == Length::Auto {
                    ch *= inner / cw;
                }
                cw = inner;
            }
            if let Some(fh) = bc.forced_h {
                ch = (fh - padding[0] - padding[2] - border[0] - border[2]).max(0.0);
            }
            let border_w = cw + padding[1] + padding[3] + border[1] + border[3];
            let border_h = ch + padding[0] + padding[2] + border[0] + border[2];
            let ml = if st.margin[3] == Length::Auto { 0.0 } else { margin[3] };
            let box_x = if st.margin[3] == Length::Auto && st.margin[1] == Length::Auto && !bc.ignore_auto_h_margins && !bc.shrink_to_fit {
                x + (bc.avail_w - border_w).max(0.0) * 0.5
            } else {
                x + ml
            };
            let box_y = y + margin[0];
            let radii = resolve_radii(&st.border_radius, border_w, border_h, em, ctx.rem_px, ctx.vw, ctx.vh);
            let src = el.effective_img_src().unwrap_or("").to_string();
            return LayoutBox {
                node: Some(node),
                kind: BoxKind::Image { src },
                rect: Rect::new(box_x, box_y, border_w, border_h),
                content_rect: Rect::new(box_x + border[3] + padding[3], box_y + border[0] + padding[0], cw, ch),
                padding,
                border,
                radii,
                style_idx: node.0,
                z_index: st.z_index.unwrap_or(0),
                is_fixed: st.position == Position::Fixed,
                children: Vec::new(),
            };
        }
        if matches!(el.tag.as_str(), "input" | "textarea" | "select")
            || (el.tag == "button" && !has_element_children(ctx.doc, node))
        {
            let mut fc = layout_atomic_form_control(ctx, node, el, st, bc.avail_w, bc.avail_h);
            if let Some(fw) = bc.forced_w {
                fc.rect.w = fw;
                fc.content_rect.w = (fw - padding[1] - padding[3] - border[1] - border[3]).max(0.0);
            }
            if let Some(fh) = bc.forced_h {
                fc.rect.h = fh;
                fc.content_rect.h = (fh - padding[0] - padding[2] - border[0] - border[2]).max(0.0);
            }
            fc.radii = resolve_radii(&st.border_radius, fc.rect.w, fc.rect.h, em, ctx.rem_px, ctx.vw, ctx.vh);
            let ml = if st.margin[3] == Length::Auto { 0.0 } else { margin[3] };
            let box_x = if st.margin[3] == Length::Auto && st.margin[1] == Length::Auto && !bc.ignore_auto_h_margins && !bc.shrink_to_fit {
                x + (bc.avail_w - fc.rect.w).max(0.0) * 0.5
            } else {
                x + ml
            };
            let dx = box_x - fc.rect.x;
            let dy = (y + margin[0]) - fc.rect.y;
            translate_box(&mut fc, dx, dy);
            return fc;
        }
    }

    let is_table = st.display == Display::Table;
    let effective_shrink = bc.shrink_to_fit && !is_table;
    let (mut border_w, auto_ml, auto_mr) = compute_block_width(
        ctx,
        node,
        st,
        &BlockConstraints {
            shrink_to_fit: effective_shrink,
            ..bc
        },
        margin,
        padding,
        border,
        em,
    );
    let _ = auto_mr;

    let box_x = x + auto_ml;
    let box_y = y + margin[0];
    let inner_w = (border_w - padding[1] - padding[3] - border[1] - border[3]).max(0.0);
    let content_x = box_x + border[3] + padding[3];
    let content_y = box_y + border[0] + padding[0];

    let explicit_h = bc
        .forced_h
        .map(|fh| (fh - padding[0] - padding[2] - border[0] - border[2]).max(0.0))
        .or_else(|| {
            resolve_definite(&st.height, bc.avail_h, em, ctx.rem_px, ctx.vw, ctx.vh).map(|h| {
                if st.box_sizing == BoxSizing::BorderBox {
                    (h - padding[0] - padding[2] - border[0] - border[2]).max(0.0)
                } else {
                    h.max(0.0)
                }
            })
        });

    let child_avail_h = explicit_h;
    let creates_bfc = node == ctx.root_node
        || ctx.body_node == Some(node)
        || st.position == Position::Absolute
        || st.position == Position::Fixed
        || st.float != Float::None
        || matches!(
            st.display,
            Display::InlineBlock
                | Display::Flex
                | Display::InlineFlex
                | Display::Grid
                | Display::InlineGrid
                | Display::Table
                | Display::TableCell
        )
        || !matches!(st.overflow_x, Overflow::Visible)
        || !matches!(st.overflow_y, Overflow::Visible);

    let saved_floats = if creates_bfc {
        Some(std::mem::take(&mut ctx.floats))
    } else {
        None
    };

    let mut my_abs: Vec<DeferredAbs> = Vec::new();
    let (children_boxes, mut content_h, table_used_w) = match st.display {
        Display::Flex | Display::InlineFlex => {
            let (cb, h) = layout_flex_container(
                ctx,
                node,
                content_x,
                content_y,
                inner_w,
                child_avail_h,
                &mut my_abs,
            );
            (cb, h, None)
        }
        Display::Grid | Display::InlineGrid => {
            let (cb, h) = layout_grid_container(
                ctx,
                node,
                content_x,
                content_y,
                inner_w,
                child_avail_h,
                &mut my_abs,
            );
            (cb, h, None)
        }
        Display::Table => {
            let (cb, h, tw) = layout_table(
                ctx,
                node,
                content_x,
                content_y,
                inner_w,
                bc.forced_w.is_none() && st.width == Length::Auto,
                &mut my_abs,
            );
            (cb, h, Some(tw))
        }
        _ => {
            let (cb, h) = layout_block_children(
                ctx,
                node,
                content_x,
                content_y,
                inner_w,
                child_avail_h,
                &mut my_abs,
            );
            (cb, h, None)
        }
    };

    if creates_bfc {
        let bfc_float_bottom = ctx
            .floats
            .iter()
            .map(|f| f.rect.y + f.rect.h)
            .fold(content_y, f32::max);
        content_h = content_h.max((bfc_float_bottom - content_y).max(0.0));
        if let Some(outer) = saved_floats {
            ctx.floats = outer;
        }
    }

    if let Some(tw) = table_used_w {
        if bc.forced_w.is_none() && st.width == Length::Auto {
            let computed_bw = tw + padding[1] + padding[3] + border[1] + border[3];
            border_w = computed_bw.min(bc.avail_w);
        }
    }
    let final_inner_w = (border_w - padding[1] - padding[3] - border[1] - border[3]).max(0.0);

    let mut final_content_h = explicit_h.unwrap_or(content_h);
    if let Some(min_h) = resolve_definite(&st.min_height, bc.avail_h, em, ctx.rem_px, ctx.vw, ctx.vh) {
        let mh = if st.box_sizing == BoxSizing::BorderBox {
            (min_h - padding[0] - padding[2] - border[0] - border[2]).max(0.0)
        } else {
            min_h
        };
        final_content_h = final_content_h.max(mh);
    }
    if let Some(max_h) = resolve_definite(&st.max_height, bc.avail_h, em, ctx.rem_px, ctx.vw, ctx.vh) {
        let mh = if st.box_sizing == BoxSizing::BorderBox {
            (max_h - padding[0] - padding[2] - border[0] - border[2]).max(0.0)
        } else {
            max_h
        };
        final_content_h = final_content_h.min(mh);
    }

    let border_h = final_content_h + padding[0] + padding[2] + border[0] + border[2];
    let radii = resolve_radii(&st.border_radius, border_w, border_h, em, ctx.rem_px, ctx.vw, ctx.vh);
    let mut lb = LayoutBox {
        node: Some(node),
        kind: BoxKind::Block,
        rect: Rect::new(box_x, box_y, border_w, border_h),
        content_rect: Rect::new(content_x, content_y, final_inner_w, final_content_h),
        padding,
        border,
        radii,
        style_idx: node.0,
        z_index: st.z_index.unwrap_or(0),
        is_fixed: st.position == Position::Fixed,
        children: children_boxes,
    };

    // Establish containing block for `position: absolute` descendants at nearest positioned ancestor or root.
    let is_cb = st.position != Position::Static || node == ctx.root_node;
    if is_cb {
        let cb_x = lb.rect.x + border[3];
        let cb_y = lb.rect.y + border[0];
        let cb_w = (lb.rect.w - border[1] - border[3]).max(0.0);
        let cb_h = (lb.rect.h - border[0] - border[2]).max(0.0);
        for d in my_abs {
            let mut inner_leftover = Vec::new();
            let ab = layout_absolute_element(
                ctx,
                d,
                cb_x,
                cb_y,
                cb_w,
                cb_h,
                false,
                &mut inner_leftover,
            );
            lb.children.push(ab);
        }
    } else {
        out_abs.extend(my_abs);
    }

    if st.position == Position::Relative {
        let dx = resolve_definite(&st.left, Some(bc.avail_w), em, ctx.rem_px, ctx.vw, ctx.vh)
            .or_else(|| {
                resolve_definite(&st.right, Some(bc.avail_w), em, ctx.rem_px, ctx.vw, ctx.vh)
                    .map(|r| -r)
            })
            .unwrap_or(0.0);
        let dy = resolve_definite(&st.top, bc.avail_h, em, ctx.rem_px, ctx.vw, ctx.vh)
            .or_else(|| {
                resolve_definite(&st.bottom, bc.avail_h, em, ctx.rem_px, ctx.vw, ctx.vh)
                    .map(|b| -b)
            })
            .unwrap_or(0.0);
        translate_box(&mut lb, dx, dy);
    }

    if !matches!(st.position, Position::Absolute | Position::Fixed) {
        let tx = resolve_definite(&st.translate_x, Some(lb.rect.w), em, ctx.rem_px, ctx.vw, ctx.vh)
            .unwrap_or(0.0);
        let ty = resolve_definite(&st.translate_y, Some(lb.rect.h), em, ctx.rem_px, ctx.vw, ctx.vh)
            .unwrap_or(0.0);
        if tx.abs() > 0.01 || ty.abs() > 0.01 {
            translate_box(&mut lb, tx, ty);
        }
    }

    lb
}

fn has_element_children(doc: &Document, node: NodeId) -> bool {
    doc.children(node)
        .into_iter()
        .any(|c| matches!(doc.get(c).kind, NodeKind::Element(_)))
}

fn available_band(floats: &[FloatBox], y: f32, min_h: f32, cx: f32, max_w: f32) -> (f32, f32) {
    let mut left = cx;
    let mut right = cx + max_w;
    let y2 = y + min_h.max(1.0);
    for f in floats {
        if f.rect.y < y2 && f.rect.y + f.rect.h > y {
            match f.side {
                Float::Left => left = left.max(f.rect.x + f.rect.w),
                Float::Right => right = right.min(f.rect.x),
                Float::None => {}
            }
        }
    }
    if right < left {
        (left, left)
    } else {
        (left, right)
    }
}

fn clear_floats_y(floats: &[FloatBox], cur_y: f32, clear: Clear) -> f32 {
    if clear == Clear::None {
        return cur_y;
    }
    let mut y = cur_y;
    for f in floats {
        let matches = match clear {
            Clear::Left => f.side == Float::Left,
            Clear::Right => f.side == Float::Right,
            Clear::Both => true,
            Clear::None => false,
        };
        if matches {
            y = y.max(f.rect.y + f.rect.h);
        }
    }
    y
}

fn next_drop_y(floats: &[FloatBox], cur_y: f32, min_h: f32, cx: f32, max_w: f32) -> Option<f32> {
    let y2 = cur_y + min_h.max(1.0);
    let mut min_bottom = f32::INFINITY;
    for f in floats {
        if f.rect.y < y2
            && f.rect.y + f.rect.h > cur_y
            && f.rect.x < cx + max_w
            && f.rect.x + f.rect.w > cx
        {
            min_bottom = min_bottom.min(f.rect.y + f.rect.h);
        }
    }
    if min_bottom.is_finite() && min_bottom > cur_y {
        Some(min_bottom)
    } else {
        None
    }
}

fn layout_block_children(
    ctx: &mut LayoutCtx<'_>,
    parent: NodeId,
    cx: f32,
    cy: f32,
    inner_w: f32,
    avail_h: Option<f32>,
    out_abs: &mut Vec<DeferredAbs>,
) -> (Vec<LayoutBox>, f32) {
    let mut boxes = Vec::new();
    let mut cur_y = cy;
    let mut prev_margin_bottom = 0.0f32;
    let mut inline_run: Vec<NodeId> = Vec::new();
    let parent_is_center = ctx
        .doc
        .element(parent)
        .is_some_and(|e| e.tag == "center" || e.get_attr("align").is_some_and(|a| a.eq_ignore_ascii_case("center")));

    let children = ctx.doc.children(parent);
    for ch in children {
        let cst = &ctx.styles[ch.0];
        if matches!(ctx.doc.get(ch).kind, NodeKind::Comment(_)) {
            continue;
        }
        if matches!(ctx.doc.get(ch).kind, NodeKind::Element(_)) {
            if cst.display == Display::None {
                continue;
            }
            if cst.position == Position::Fixed {
                ctx.fixed_nodes.push(ch);
                continue;
            }
            if cst.position == Position::Absolute {
                out_abs.push(DeferredAbs {
                    node: ch,
                    static_x: cx,
                    static_y: cur_y + prev_margin_bottom,
                });
                continue;
            }
            if cst.float != Float::None {
                if !inline_run.is_empty() {
                    let (ib, ih) = layout_inline_run(ctx, parent, &inline_run, cx, cur_y, inner_w, out_abs);
                    boxes.extend(ib);
                    cur_y += ih;
                    inline_run.clear();
                    prev_margin_bottom = 0.0;
                }
                let mut fy = clear_floats_y(&ctx.floats, cur_y + prev_margin_bottom, cst.clear);
                let em = cst.font_size;
                let cm = resolve_edges(&cst.margin, inner_w, em, ctx.rem_px, ctx.vw, ctx.vh);
                let ml = if cst.margin[3] == Length::Auto { 0.0 } else { cm[3] };
                let mr = if cst.margin[1] == Length::Auto { 0.0 } else { cm[1] };
                let mut fb = layout_block_element(
                    ctx,
                    ch,
                    cx,
                    fy,
                    BlockConstraints {
                        avail_w: inner_w,
                        avail_h,
                        forced_w: None,
                        forced_h: None,
                        shrink_to_fit: true,
                        ignore_auto_h_margins: true,
                    },
                    out_abs,
                );
                let total_w = fb.rect.w + ml + mr;
                let total_h = (fb.rect.h + cm[0] + cm[2]).max(1.0);
                for _ in 0..=ctx.floats.len() {
                    let (bl, br) = available_band(&ctx.floats, fy, total_h, cx, inner_w);
                    if br - bl >= total_w - 0.5 || br - bl >= inner_w - 0.5 {
                        break;
                    }
                    if let Some(ny) = next_drop_y(&ctx.floats, fy, total_h, cx, inner_w) {
                        fy = ny;
                    } else {
                        break;
                    }
                }
                let (bl, br) = available_band(&ctx.floats, fy, total_h, cx, inner_w);
                let target_margin_x = if cst.float == Float::Right {
                    (br - total_w).max(bl)
                } else {
                    bl
                };
                let dx = (target_margin_x + ml) - fb.rect.x;
                let dy = (fy + cm[0]) - fb.rect.y;
                translate_box(&mut fb, dx, dy);
                ctx.floats.push(FloatBox {
                    rect: Rect::new(target_margin_x, fy, total_w, total_h),
                    side: cst.float,
                });
                boxes.push(fb);
                continue;
            }
        }

        let is_block = match &ctx.doc.get(ch).kind {
            NodeKind::Element(el) => {
                !matches!(
                    cst.display,
                    Display::Inline | Display::InlineBlock | Display::InlineFlex | Display::InlineGrid
                ) && el.tag != "br"
            }
            NodeKind::Text(_) => false,
            _ => false,
        };

        if is_block {
            if !inline_run.is_empty() {
                let (ib, ih) = layout_inline_run(ctx, parent, &inline_run, cx, cur_y, inner_w, out_abs);
                boxes.extend(ib);
                cur_y += ih;
                inline_run.clear();
                prev_margin_bottom = 0.0;
            }
            let cleared = clear_floats_y(&ctx.floats, cur_y, cst.clear);
            if cleared > cur_y + 0.1 {
                cur_y = cleared;
                prev_margin_bottom = 0.0;
            }
            let em = cst.font_size;
            let cm = resolve_edges(&cst.margin, inner_w, em, ctx.rem_px, ctx.vw, ctx.vh);
            let collapsed = prev_margin_bottom.max(cm[0]);
            let y_start = cur_y + collapsed - cm[0];

            let is_bfc_block = matches!(
                cst.display,
                Display::Flex | Display::Grid | Display::Table
            ) || !matches!(cst.overflow_x, Overflow::Visible)
                || !matches!(cst.overflow_y, Overflow::Visible);
            let (block_x, block_avail_w) = if is_bfc_block && !ctx.floats.is_empty() {
                let (bl, br) = available_band(&ctx.floats, y_start + cm[0], 24.0, cx, inner_w);
                if (br - bl) >= 60.0 {
                    (bl, br - bl)
                } else {
                    (cx, inner_w)
                }
            } else {
                (cx, inner_w)
            };

            let mut b = layout_block_element(
                ctx,
                ch,
                block_x,
                y_start,
                BlockConstraints::flow(block_avail_w, avail_h),
                out_abs,
            );

            if parent_is_center
                && b.rect.w < block_avail_w - 0.5
                && cst.margin[3] != Length::Auto
                && cst.margin[1] != Length::Auto
            {
                let center_dx = ((block_avail_w - b.rect.w) * 0.5).max(0.0);
                translate_box(&mut b, center_dx, 0.0);
            }

            if cst.display == Display::ListItem && cst.list_disc {
                let (bl, _) = available_band(&ctx.floats, b.rect.y, 16.0, b.rect.x, b.rect.w);
                let bx = (bl - 16.0).max(b.rect.x - 16.0);
                let bullet = LayoutBox {
                    node: None,
                    kind: BoxKind::ListBullet,
                    rect: Rect::new(bx, b.rect.y + 7.0, 5.0, 5.0),
                    content_rect: Rect::new(bx, b.rect.y + 7.0, 5.0, 5.0),
                    padding: [0.0; 4],
                    border: [0.0; 4],
                    radii: [2.5; 4],
                    style_idx: ch.0,
                    z_index: 0,
                    is_fixed: false,
                    children: Vec::new(),
                };
                boxes.push(bullet);
            }
            cur_y = b.rect.y + b.rect.h;
            prev_margin_bottom = cm[2];
            boxes.push(b);
        } else {
            inline_run.push(ch);
        }
    }

    if !inline_run.is_empty() {
        let start_y = cur_y + prev_margin_bottom;
        let (ib, ih) = layout_inline_run(ctx, parent, &inline_run, cx, start_y, inner_w, out_abs);
        boxes.extend(ib);
        cur_y = start_y + ih;
        prev_margin_bottom = 0.0;
    }

    let flow_h = (cur_y - cy + prev_margin_bottom).max(0.0);
    (boxes, flow_h)
}

#[allow(clippy::too_many_arguments)]
fn layout_absolute_element(
    ctx: &mut LayoutCtx<'_>,
    d: DeferredAbs,
    cb_x: f32,
    cb_y: f32,
    cb_w: f32,
    cb_h: f32,
    is_fixed: bool,
    out_abs: &mut Vec<DeferredAbs>,
) -> LayoutBox {
    let st = &ctx.styles[d.node.0];
    let em = st.font_size;
    let margin = resolve_edges(&st.margin, cb_w, em, ctx.rem_px, ctx.vw, ctx.vh);
    let ml = if st.margin[3] == Length::Auto { 0.0 } else { margin[3] };
    let mr = if st.margin[1] == Length::Auto { 0.0 } else { margin[1] };
    let mt = if st.margin[0] == Length::Auto { 0.0 } else { margin[0] };
    let mb = if st.margin[2] == Length::Auto { 0.0 } else { margin[2] };

    let left = resolve_definite(&st.left, Some(cb_w), em, ctx.rem_px, ctx.vw, ctx.vh);
    let right = resolve_definite(&st.right, Some(cb_w), em, ctx.rem_px, ctx.vw, ctx.vh);
    let top = resolve_definite(&st.top, Some(cb_h), em, ctx.rem_px, ctx.vw, ctx.vh);
    let bottom = resolve_definite(&st.bottom, Some(cb_h), em, ctx.rem_px, ctx.vw, ctx.vh);

    let constrained_w = if st.width == Length::Auto && left.is_some() && right.is_some() {
        Some((cb_w - left.unwrap() - right.unwrap() - ml - mr).max(0.0))
    } else {
        None
    };
    let constrained_h = if st.height == Length::Auto && top.is_some() && bottom.is_some() {
        Some((cb_h - top.unwrap() - bottom.unwrap() - mt - mb).max(0.0))
    } else {
        None
    };

    let bc = BlockConstraints {
        avail_w: cb_w,
        avail_h: Some(cb_h),
        forced_w: constrained_w,
        forced_h: constrained_h,
        shrink_to_fit: st.width == Length::Auto && constrained_w.is_none(),
        ignore_auto_h_margins: true,
    };

    let mut lb = layout_block_element(ctx, d.node, cb_x, cb_y, bc, out_abs);

    let target_x = match (left, right) {
        (Some(l), Some(r)) if st.margin[3] == Length::Auto && st.margin[1] == Length::Auto => {
            cb_x + l + ((cb_w - l - r - lb.rect.w) * 0.5).max(0.0)
        }
        (Some(l), _) => cb_x + l + ml,
        (None, Some(r)) => cb_x + cb_w - r - mr - lb.rect.w,
        (None, None) => d.static_x + ml,
    };
    let target_y = match (top, bottom) {
        (Some(t), Some(b)) if st.margin[0] == Length::Auto && st.margin[2] == Length::Auto => {
            cb_y + t + ((cb_h - t - b - lb.rect.h) * 0.5).max(0.0)
        }
        (Some(t), _) => cb_y + t + mt,
        (None, Some(b)) => cb_y + cb_h - b - mb - lb.rect.h,
        (None, None) => d.static_y + mt,
    };

    let dx = target_x - lb.rect.x;
    let dy = target_y - lb.rect.y;
    translate_box(&mut lb, dx, dy);
    let tx = resolve_definite(&st.translate_x, Some(lb.rect.w), em, ctx.rem_px, ctx.vw, ctx.vh)
        .unwrap_or(0.0);
    let ty = resolve_definite(&st.translate_y, Some(lb.rect.h), em, ctx.rem_px, ctx.vw, ctx.vh)
        .unwrap_or(0.0);
    if tx.abs() > 0.01 || ty.abs() > 0.01 {
        translate_box(&mut lb, tx, ty);
    }
    lb.is_fixed = is_fixed;
    lb
}

#[derive(Clone)]
struct InlinePiece {
    node: NodeId,
    style_idx: usize,
    kind: InlinePieceKind,
    w: f32,
    h: f32,
}

#[derive(Clone)]
enum InlinePieceKind {
    Word(String),
    Space(f32),
    Newline,
    Atomic(LayoutBox),
}

fn collect_inline_pieces(
    ctx: &mut LayoutCtx<'_>,
    node: NodeId,
    avail_w: f32,
    avail_h: Option<f32>,
    out: &mut Vec<InlinePiece>,
    out_abs: &mut Vec<DeferredAbs>,
) {
    match &ctx.doc.get(node).kind {
        NodeKind::Text(t) => {
            let st = &ctx.styles[node.0];
            let font = create_font(&st.font_family, st.font_size, st.font_weight, st.font_italic);
            let (_, fm) = ctx.glyphs.measure(font, "M");
            let lh = st
                .line_height
                .unwrap_or(fm.line_height.max(st.font_size * 1.35));
            let space_w = ctx.glyphs.measure(font, " ").0.max(st.font_size * 0.28);

            if matches!(st.white_space, WhiteSpace::Pre | WhiteSpace::PreWrap) {
                for (li, line) in t.split('\n').enumerate() {
                    if li > 0 {
                        out.push(InlinePiece {
                            node,
                            style_idx: node.0,
                            kind: InlinePieceKind::Newline,
                            w: 0.0,
                            h: lh,
                        });
                    }
                    if !line.is_empty() {
                        let (w, _) = ctx.glyphs.measure(font, line);
                        out.push(InlinePiece {
                            node,
                            style_idx: node.0,
                            kind: InlinePieceKind::Word(line.to_string()),
                            w,
                            h: lh,
                        });
                    }
                }
                return;
            }

            let mut cur_word = String::new();
            let mut last_was_space = false;
            for c in t.chars() {
                if c.is_whitespace() {
                    if !cur_word.is_empty() {
                        let (w, _) = ctx.glyphs.measure(font, &cur_word);
                        out.push(InlinePiece {
                            node,
                            style_idx: node.0,
                            kind: InlinePieceKind::Word(std::mem::take(&mut cur_word)),
                            w,
                            h: lh,
                        });
                        last_was_space = false;
                    }
                    if !last_was_space {
                        out.push(InlinePiece {
                            node,
                            style_idx: node.0,
                            kind: InlinePieceKind::Space(space_w),
                            w: space_w,
                            h: lh,
                        });
                        last_was_space = true;
                    }
                } else {
                    last_was_space = false;
                    cur_word.push(c);
                }
            }
            if !cur_word.is_empty() {
                let (w, _) = ctx.glyphs.measure(font, &cur_word);
                out.push(InlinePiece {
                    node,
                    style_idx: node.0,
                    kind: InlinePieceKind::Word(cur_word),
                    w,
                    h: lh,
                });
            }
        }
        NodeKind::Element(el) => {
            let st = &ctx.styles[node.0];
            if st.display == Display::None {
                return;
            }
            if st.position == Position::Fixed {
                ctx.fixed_nodes.push(node);
                return;
            }
            if st.position == Position::Absolute {
                out_abs.push(DeferredAbs {
                    node,
                    static_x: 0.0,
                    static_y: 0.0,
                });
                return;
            }
            if el.tag == "br" {
                out.push(InlinePiece {
                    node,
                    style_idx: node.0,
                    kind: InlinePieceKind::Newline,
                    w: 0.0,
                    h: st.font_size * 1.35,
                });
                return;
            }
            if el.tag == "img"
                || el.tag == "svg"
                || matches!(el.tag.as_str(), "input" | "textarea" | "select")
                || (el.tag == "button" && !has_element_children(ctx.doc, node))
            {
                let mut atomic = layout_block_element(
                    ctx,
                    node,
                    0.0,
                    0.0,
                    BlockConstraints {
                        avail_w,
                        avail_h,
                        forced_w: None,
                        forced_h: None,
                        shrink_to_fit: true,
                        ignore_auto_h_margins: true,
                    },
                    out_abs,
                );
                let em = st.font_size;
                let margin = resolve_edges(&st.margin, avail_w, em, ctx.rem_px, ctx.vw, ctx.vh);
                let ml = if st.margin[3] == Length::Auto { 0.0 } else { margin[3] };
                let mr = if st.margin[1] == Length::Auto { 0.0 } else { margin[1] };
                atomic.rect.x = ml;
                let total_w = atomic.rect.w + ml + mr;
                let h = atomic.rect.h;
                out.push(InlinePiece {
                    node,
                    style_idx: node.0,
                    kind: InlinePieceKind::Atomic(atomic),
                    w: total_w,
                    h,
                });
                return;
            }
            if matches!(
                st.display,
                Display::InlineBlock | Display::InlineFlex | Display::InlineGrid
            ) {
                let atomic = layout_block_element(
                    ctx,
                    node,
                    0.0,
                    0.0,
                    BlockConstraints {
                        avail_w,
                        avail_h,
                        forced_w: None,
                        forced_h: None,
                        shrink_to_fit: true,
                        ignore_auto_h_margins: true,
                    },
                    out_abs,
                );
                let em = st.font_size;
                let margin = resolve_edges(&st.margin, avail_w, em, ctx.rem_px, ctx.vw, ctx.vh);
                let ml = if st.margin[3] == Length::Auto { 0.0 } else { margin[3] };
                let mr = if st.margin[1] == Length::Auto { 0.0 } else { margin[1] };
                let total_w = atomic.rect.w + ml + mr;
                let h = atomic.rect.h;
                out.push(InlinePiece {
                    node,
                    style_idx: node.0,
                    kind: InlinePieceKind::Atomic(atomic),
                    w: total_w,
                    h,
                });
                return;
            }
            for c in ctx.doc.children(node) {
                collect_inline_pieces(ctx, c, avail_w, avail_h, out, out_abs);
            }
        }
        _ => {}
    }
}

fn layout_inline_run(
    ctx: &mut LayoutCtx<'_>,
    parent: NodeId,
    nodes: &[NodeId],
    cx: f32,
    cy: f32,
    max_w: f32,
    out_abs: &mut Vec<DeferredAbs>,
) -> (Vec<LayoutBox>, f32) {
    let mut pieces = Vec::new();
    let abs_start = out_abs.len();
    for &n in nodes {
        collect_inline_pieces(ctx, n, max_w, None, &mut pieces, out_abs);
    }
    for d in &mut out_abs[abs_start..] {
        if d.static_x == 0.0 && d.static_y == 0.0 {
            d.static_x = cx;
            d.static_y = cy;
        }
    }

    while pieces
        .first()
        .is_some_and(|p| matches!(p.kind, InlinePieceKind::Space(_)))
    {
        pieces.remove(0);
    }
    while pieces
        .last()
        .is_some_and(|p| matches!(p.kind, InlinePieceKind::Space(_)))
    {
        pieces.pop();
    }
    if pieces.is_empty() {
        return (Vec::new(), 0.0);
    }

    let text_align = ctx.styles[parent.0].text_align;
    let nowrap = ctx.styles[parent.0].white_space == WhiteSpace::NoWrap;

    let mut out = Vec::new();
    let mut y = cy;
    let mut cur_line: Vec<InlinePiece> = Vec::new();
    let mut line_w = 0.0f32;
    let mut line_h = 0.0f32;

    let emit_line = |line_pieces: Vec<InlinePiece>,
                     lw: f32,
                     lh: f32,
                     band_l: f32,
                     band_w: f32,
                     line_y: f32,
                     styles: &[ComputedStyle],
                     out: &mut Vec<LayoutBox>| {
        let x_offset = match text_align {
            TextAlign::Center => ((band_w - lw) * 0.5).max(0.0),
            TextAlign::Right => (band_w - lw).max(0.0),
            _ => 0.0,
        };
        let mut x = band_l + x_offset;
        for p in line_pieces {
            match p.kind {
                InlinePieceKind::Word(w) => {
                    let py = line_y + (lh - p.h) * 0.5;
                    out.push(LayoutBox {
                        node: Some(p.node),
                        kind: BoxKind::TextRun(w),
                        rect: Rect::new(x, py, p.w, p.h),
                        content_rect: Rect::new(x, py, p.w, p.h),
                        padding: [0.0; 4],
                        border: [0.0; 4],
                        radii: [0.0; 4],
                        style_idx: p.style_idx,
                        z_index: 0,
                        is_fixed: false,
                        children: Vec::new(),
                    });
                    x += p.w;
                }
                InlinePieceKind::Space(sw) => {
                    if styles[p.style_idx].text_decoration != TextDecoration::None {
                        let py = line_y + (lh - p.h) * 0.5;
                        out.push(LayoutBox {
                            node: Some(p.node),
                            kind: BoxKind::TextRun(" ".to_string()),
                            rect: Rect::new(x, py, sw, p.h),
                            content_rect: Rect::new(x, py, sw, p.h),
                            padding: [0.0; 4],
                            border: [0.0; 4],
                            radii: [0.0; 4],
                            style_idx: p.style_idx,
                            z_index: 0,
                            is_fixed: false,
                            children: Vec::new(),
                        });
                    }
                    x += sw;
                }
                InlinePieceKind::Atomic(mut ab) => {
                    let dx = x - ab.rect.x;
                    let dy = line_y + (lh - ab.rect.h) * 0.5 - ab.rect.y;
                    translate_box(&mut ab, dx, dy);
                    x += p.w.max(ab.rect.w);
                    out.push(ab);
                }
                InlinePieceKind::Newline => {}
            }
        }
    };

    for piece in pieces {
        match piece.kind {
            InlinePieceKind::Newline => {
                let (bl, br) = available_band(&ctx.floats, y, line_h.max(piece.h), cx, max_w);
                let lh = line_h.max(piece.h);
                emit_line(
                    std::mem::take(&mut cur_line),
                    line_w,
                    lh,
                    bl,
                    (br - bl).max(0.0),
                    y,
                    ctx.styles,
                    &mut out,
                );
                y += lh;
                line_w = 0.0;
                line_h = 0.0;
            }
            InlinePieceKind::Space(_) if cur_line.is_empty() => {}
            _ => {
                let mut band = available_band(&ctx.floats, y, piece.h.max(16.0), cx, max_w);
                if cur_line.is_empty() && !ctx.floats.is_empty() {
                    for _ in 0..=ctx.floats.len() {
                        if band.1 - band.0 >= piece.w.min(60.0) || band.1 - band.0 >= max_w - 0.5 {
                            break;
                        }
                        if let Some(ny) = next_drop_y(&ctx.floats, y, piece.h.max(16.0), cx, max_w) {
                            y = ny;
                            band = available_band(&ctx.floats, y, piece.h.max(16.0), cx, max_w);
                        } else {
                            break;
                        }
                    }
                }
                let band_w = (band.1 - band.0).max(20.0);
                if !nowrap && !cur_line.is_empty() && line_w + piece.w > band_w {
                    while cur_line
                        .last()
                        .is_some_and(|p| matches!(p.kind, InlinePieceKind::Space(_)))
                    {
                        let sp = cur_line.pop().unwrap();
                        line_w -= sp.w;
                    }
                    let lh = line_h;
                    emit_line(
                        std::mem::take(&mut cur_line),
                        line_w,
                        lh,
                        band.0,
                        band_w,
                        y,
                        ctx.styles,
                        &mut out,
                    );
                    y += lh;
                    line_w = 0.0;
                    line_h = 0.0;
                    if matches!(piece.kind, InlinePieceKind::Space(_)) {
                        continue;
                    }
                }
                line_w += piece.w;
                line_h = line_h.max(piece.h);
                cur_line.push(piece);
            }
        }
    }

    if !cur_line.is_empty() {
        while cur_line
            .last()
            .is_some_and(|p| matches!(p.kind, InlinePieceKind::Space(_)))
        {
            let sp = cur_line.pop().unwrap();
            line_w -= sp.w;
        }
        if !cur_line.is_empty() {
            let (bl, br) = available_band(&ctx.floats, y, line_h.max(16.0), cx, max_w);
            emit_line(
                cur_line,
                line_w,
                line_h,
                bl,
                (br - bl).max(0.0),
                y,
                ctx.styles,
                &mut out,
            );
            y += line_h;
        }
    }

    (out, (y - cy).max(0.0))
}

fn layout_atomic_form_control(
    ctx: &mut LayoutCtx<'_>,
    node: NodeId,
    el: &ElementData,
    st: &ComputedStyle,
    avail_w: f32,
    avail_h: Option<f32>,
) -> LayoutBox {
    let em = st.font_size;
    let padding = resolve_edges(&st.padding, avail_w, em, ctx.rem_px, ctx.vw, ctx.vh);
    let border = st.border_width;
    let radii = resolve_edges(&st.border_radius, avail_w, em, ctx.rem_px, ctx.vw, ctx.vh);

    let input_type = el.get_attr("type").unwrap_or("text").to_ascii_lowercase();
    let is_button =
        el.tag == "button" || matches!(input_type.as_str(), "submit" | "button" | "reset");
    let is_checkbox = el.tag == "input" && input_type == "checkbox";
    let is_radio = el.tag == "input" && input_type == "radio";
    let is_textarea = el.tag == "textarea";

    let label = if el.tag == "button" {
        ctx.doc.text_content(node)
    } else if is_button {
        el.get_attr("value").unwrap_or("Submit").to_string()
    } else {
        ctx.doc.input_value(node)
    };
    let placeholder = el.get_attr("placeholder").unwrap_or("").to_string();

    let font = create_font(&st.font_family, st.font_size, st.font_weight, st.font_italic);
    let (tw, _) = ctx
        .glyphs
        .measure(font, if label.is_empty() { &placeholder } else { &label });
    let default_w = if is_checkbox || is_radio {
        16.0
    } else if is_button {
        (tw + padding[1] + padding[3] + border[1] + border[3] + 12.0).max(52.0)
    } else if is_textarea {
        280.0f32.min(avail_w.max(60.0))
    } else {
        210.0f32.min(avail_w.max(60.0))
    };
    let rows = if is_textarea {
        el.get_attr("rows")
            .and_then(|s| s.trim().parse::<f32>().ok())
            .unwrap_or(3.0)
            .clamp(1.0, 20.0)
    } else {
        1.0
    };
    let default_h = if is_checkbox || is_radio {
        16.0
    } else if is_textarea {
        st.font_size * 1.35 * rows + padding[0] + padding[2] + border[0] + border[2] + 8.0
    } else {
        st.font_size + padding[0] + padding[2] + border[0] + border[2] + 8.0
    };

    let mut w = resolve_definite(&st.width, Some(avail_w), em, ctx.rem_px, ctx.vw, ctx.vh)
        .map(|v| {
            if st.box_sizing == BoxSizing::BorderBox {
                v
            } else {
                v + padding[1] + padding[3] + border[1] + border[3]
            }
        })
        .unwrap_or(default_w);
    if let Some(mw) = resolve_definite(&st.max_width, Some(avail_w), em, ctx.rem_px, ctx.vw, ctx.vh) {
        w = w.min(mw);
    }
    if let Some(mw) = resolve_definite(&st.min_width, Some(avail_w), em, ctx.rem_px, ctx.vw, ctx.vh) {
        w = w.max(mw);
    }

    let mut h = resolve_definite(&st.height, avail_h, em, ctx.rem_px, ctx.vw, ctx.vh)
        .map(|v| {
            if st.box_sizing == BoxSizing::BorderBox {
                v
            } else {
                v + padding[0] + padding[2] + border[0] + border[2]
            }
        })
        .unwrap_or(default_h);
    if let Some(mh) = resolve_definite(&st.min_height, avail_h, em, ctx.rem_px, ctx.vw, ctx.vh) {
        h = h.max(mh);
    }
    if let Some(mh) = resolve_definite(&st.max_height, avail_h, em, ctx.rem_px, ctx.vw, ctx.vh) {
        h = h.min(mh);
    }

    LayoutBox {
        node: Some(node),
        kind: if is_textarea {
            BoxKind::FormTextArea
        } else {
            BoxKind::FormInput {
                is_button,
                is_checkbox,
                is_radio,
                placeholder,
            }
        },
        rect: Rect::new(0.0, 0.0, w, h),
        content_rect: Rect::new(
            border[3] + padding[3],
            border[0] + padding[0],
            (w - padding[1] - padding[3] - border[1] - border[3]).max(0.0),
            (h - padding[0] - padding[2] - border[0] - border[2]).max(0.0),
        ),
        padding,
        border,
        radii,
        style_idx: node.0,
        z_index: st.z_index.unwrap_or(0),
        is_fixed: st.position == Position::Fixed,
        children: Vec::new(),
    }
}

fn layout_flex_container(
    ctx: &mut LayoutCtx<'_>,
    node: NodeId,
    cx: f32,
    cy: f32,
    inner_w: f32,
    avail_h: Option<f32>,
    out_abs: &mut Vec<DeferredAbs>,
) -> (Vec<LayoutBox>, f32) {
    let st = &ctx.styles[node.0];
    let em = st.font_size;
    let is_row = matches!(
        st.flex_direction,
        FlexDirection::Row | FlexDirection::RowReverse
    );
    let reverse = matches!(
        st.flex_direction,
        FlexDirection::RowReverse | FlexDirection::ColumnReverse
    );
    let wrap = st.flex_wrap == FlexWrap::Wrap;
    let main_gap = if is_row {
        st.column_gap
            .resolve_or(inner_w, em, ctx.rem_px, ctx.vw, ctx.vh, 0.0)
    } else {
        st.row_gap
            .resolve_or(avail_h.unwrap_or(0.0), em, ctx.rem_px, ctx.vw, ctx.vh, 0.0)
    };
    let cross_gap = if is_row {
        st.row_gap
            .resolve_or(avail_h.unwrap_or(0.0), em, ctx.rem_px, ctx.vw, ctx.vh, 0.0)
    } else {
        st.column_gap
            .resolve_or(inner_w, em, ctx.rem_px, ctx.vw, ctx.vh, 0.0)
    };

    let mut items: Vec<NodeId> = Vec::new();
    for c in ctx.doc.children(node) {
        match &ctx.doc.get(c).kind {
            NodeKind::Element(_) => {
                let cst = &ctx.styles[c.0];
                if cst.display == Display::None {
                    continue;
                }
                if cst.position == Position::Fixed {
                    ctx.fixed_nodes.push(c);
                    continue;
                }
                if cst.position == Position::Absolute {
                    out_abs.push(DeferredAbs {
                        node: c,
                        static_x: cx,
                        static_y: cy,
                    });
                    continue;
                }
                items.push(c);
            }
            NodeKind::Text(t) if !t.trim().is_empty() => items.push(c),
            _ => {}
        }
    }
    items.sort_by_key(|&c| ctx.styles[c.0].order);
    if reverse {
        items.reverse();
    }
    if items.is_empty() {
        return (Vec::new(), 0.0);
    }

    let container_explicit_h = avail_h.or_else(|| {
        resolve_definite(&st.height, None, em, ctx.rem_px, ctx.vw, ctx.vh)
    });
    let container_min_h = resolve_definite(&st.min_height, avail_h, em, ctx.rem_px, ctx.vw, ctx.vh);
    let container_grow_target_h = match (container_explicit_h, container_min_h) {
        (Some(eh), Some(mh)) => Some(eh.max(mh)),
        (Some(eh), None) => Some(eh),
        (None, Some(mh)) => Some(mh),
        (None, None) => None,
    };

    // Measure intrinsic/base size of each item.
    struct FlexItem {
        node: NodeId,
        lb: LayoutBox,
        margin: [f32; 4],
        margin_main_start: f32,
        margin_main_end: f32,
        margin_main_start_auto: bool,
        margin_main_end_auto: bool,
        margin_cross_start: f32,
        margin_cross_end: f32,
        margin_cross_auto: bool,
        base_main_outer: f32,
    }

    let mut flex_items: Vec<FlexItem> = Vec::with_capacity(items.len());
    for item in items {
        let ist = &ctx.styles[item.0];
        let iem = ist.font_size;
        let margin = resolve_edges(&ist.margin, inner_w, iem, ctx.rem_px, ctx.vw, ctx.vh);
        let ml = if ist.margin[3] == Length::Auto { 0.0 } else { margin[3] };
        let mr = if ist.margin[1] == Length::Auto { 0.0 } else { margin[1] };
        let mt = if ist.margin[0] == Length::Auto { 0.0 } else { margin[0] };
        let mb = if ist.margin[2] == Length::Auto { 0.0 } else { margin[2] };

        let lb = if matches!(ctx.doc.get(item).kind, NodeKind::Text(_)) {
            let txt = ctx.doc.text_content(item);
            let font = create_font(&ist.font_family, ist.font_size, ist.font_weight, ist.font_italic);
            let (tw, fm) = ctx.glyphs.measure(font, txt.trim());
            let lh = ist.line_height.unwrap_or(fm.line_height);
            LayoutBox {
                node: Some(item),
                kind: BoxKind::TextRun(txt.trim().to_string()),
                rect: Rect::new(0.0, 0.0, tw, lh),
                content_rect: Rect::new(0.0, 0.0, tw, lh),
                padding: [0.0; 4],
                border: [0.0; 4],
                radii: [0.0; 4],
                style_idx: item.0,
                z_index: 0,
                is_fixed: false,
                children: Vec::new(),
            }
        } else if is_row {
            let basis = resolve_definite(&ist.flex_basis, Some(inner_w), iem, ctx.rem_px, ctx.vw, ctx.vh)
                .or_else(|| resolve_definite(&ist.width, Some(inner_w), iem, ctx.rem_px, ctx.vw, ctx.vh));
            let forced_w = basis.map(|b| {
                if ist.flex_basis != Length::Auto && ist.box_sizing == BoxSizing::ContentBox {
                    let ip = resolve_edges(&ist.padding, inner_w, iem, ctx.rem_px, ctx.vw, ctx.vh);
                    b + ip[1] + ip[3] + ist.border_width[1] + ist.border_width[3]
                } else {
                    b
                }
            });
            layout_block_element(
                ctx,
                item,
                0.0,
                0.0,
                BlockConstraints {
                    avail_w: (inner_w - ml - mr).max(0.0),
                    avail_h: container_explicit_h,
                    forced_w,
                    forced_h: None,
                    shrink_to_fit: forced_w.is_none(),
                    ignore_auto_h_margins: true,
                },
                out_abs,
            )
        } else {
            let align = ist.align_self.unwrap_or(st.align_items);
            let col_stretch = align == AlignItems::Stretch && ist.width == Length::Auto;
            let raw_basis_h = resolve_definite(&ist.flex_basis, container_explicit_h, iem, ctx.rem_px, ctx.vw, ctx.vh)
                .or_else(|| resolve_definite(&ist.height, container_explicit_h, iem, ctx.rem_px, ctx.vw, ctx.vh));
            let forced_h = match raw_basis_h {
                Some(bh) if bh > 0.5 => Some(bh),
                Some(_) if container_explicit_h.is_some() && ist.overflow_y != Overflow::Visible => Some(0.0),
                _ => None,
            };
            layout_block_element(
                ctx,
                item,
                0.0,
                0.0,
                BlockConstraints {
                    avail_w: (inner_w - ml - mr).max(0.0),
                    avail_h: container_explicit_h,
                    forced_w: None,
                    forced_h,
                    shrink_to_fit: !col_stretch && ist.width == Length::Auto,
                    ignore_auto_h_margins: true,
                },
                out_abs,
            )
        };

        let (m_start, m_end, m_start_auto, m_end_auto, c_start, c_end, c_auto) = if is_row {
            (
                ml,
                mr,
                ist.margin[3] == Length::Auto,
                ist.margin[1] == Length::Auto,
                mt,
                mb,
                ist.margin[0] == Length::Auto && ist.margin[2] == Length::Auto,
            )
        } else {
            (
                mt,
                mb,
                ist.margin[0] == Length::Auto,
                ist.margin[2] == Length::Auto,
                ml,
                mr,
                ist.margin[3] == Length::Auto && ist.margin[1] == Length::Auto,
            )
        };
        let main_size = if is_row { lb.rect.w } else { lb.rect.h };
        flex_items.push(FlexItem {
            node: item,
            lb,
            margin: [mt, mr, mb, ml],
            margin_main_start: m_start,
            margin_main_end: m_end,
            margin_main_start_auto: m_start_auto,
            margin_main_end_auto: m_end_auto,
            margin_cross_start: c_start,
            margin_cross_end: c_end,
            margin_cross_auto: c_auto,
            base_main_outer: main_size + m_start + m_end,
        });
    }

    // Partition into flex lines.
    let max_main_opt = if is_row { Some(inner_w) } else { container_explicit_h };
    let mut lines: Vec<Vec<usize>> = Vec::new();
    let mut cur_line = Vec::new();
    let mut cur_used = 0.0f32;
    for (idx, fi) in flex_items.iter().enumerate() {
        let m = fi.base_main_outer;
        let gap_add = if cur_line.is_empty() { 0.0 } else { main_gap };
        if wrap
            && !cur_line.is_empty()
            && max_main_opt.is_some_and(|lim| cur_used + gap_add + m > lim + 0.5)
        {
            lines.push(std::mem::take(&mut cur_line));
            cur_used = 0.0;
        }
        cur_used += if cur_line.is_empty() { m } else { main_gap + m };
        cur_line.push(idx);
    }
    if !cur_line.is_empty() {
        lines.push(cur_line);
    }

    let mut out = Vec::new();
    let mut cross_cursor = 0.0f32;

    for line in lines {
        let gaps_total = main_gap * (line.len().saturating_sub(1) as f32);
        let sum_base: f32 = line.iter().map(|&i| flex_items[i].base_main_outer).sum();
        let line_target_main = if is_row {
            Some(inner_w)
        } else {
            container_grow_target_h
        };

        if let Some(target_main) = line_target_main {
            let remaining = target_main - sum_base - gaps_total;
            if remaining > 0.5 {
                let total_grow: f32 = line
                    .iter()
                    .map(|&i| ctx.styles[flex_items[i].node.0].flex_grow)
                    .sum();
                if total_grow > 0.0 {
                    for &i in &line {
                        let item_id = flex_items[i].node;
                        let g = ctx.styles[item_id.0].flex_grow;
                        if g > 0.0 {
                            let delta = remaining * (g / total_grow);
                            if is_row {
                                let new_w = (flex_items[i].lb.rect.w + delta).max(0.0);
                                if matches!(ctx.doc.get(item_id).kind, NodeKind::Element(_)) {
                                    flex_items[i].lb = layout_block_element(
                                        ctx,
                                        item_id,
                                        0.0,
                                        0.0,
                                        BlockConstraints {
                                            avail_w: new_w,
                                            avail_h: container_explicit_h,
                                            forced_w: Some(new_w),
                                            forced_h: None,
                                            shrink_to_fit: false,
                                            ignore_auto_h_margins: true,
                                        },
                                        out_abs,
                                    );
                                } else {
                                    flex_items[i].lb.rect.w = new_w;
                                }
                                flex_items[i].base_main_outer =
                                    flex_items[i].lb.rect.w + flex_items[i].margin_main_start + flex_items[i].margin_main_end;
                            } else {
                                let new_h = (flex_items[i].lb.rect.h + delta).max(0.0);
                                if matches!(ctx.doc.get(item_id).kind, NodeKind::Element(_)) {
                                    flex_items[i].lb = layout_block_element(
                                        ctx,
                                        item_id,
                                        0.0,
                                        0.0,
                                        BlockConstraints {
                                            avail_w: (inner_w - flex_items[i].margin[3] - flex_items[i].margin[1]).max(0.0),
                                            avail_h: container_explicit_h,
                                            forced_w: None,
                                            forced_h: Some(new_h),
                                            shrink_to_fit: false,
                                            ignore_auto_h_margins: true,
                                        },
                                        out_abs,
                                    );
                                } else {
                                    flex_items[i].lb.rect.h = new_h;
                                }
                                flex_items[i].base_main_outer =
                                    flex_items[i].lb.rect.h + flex_items[i].margin_main_start + flex_items[i].margin_main_end;
                            }
                        }
                    }
                }
            } else if remaining < -0.5 && (is_row || container_explicit_h.is_some()) {
                let total_shrink: f32 = line
                    .iter()
                    .map(|&i| {
                        let m = if is_row {
                            flex_items[i].lb.rect.w
                        } else {
                            flex_items[i].lb.rect.h
                        };
                        ctx.styles[flex_items[i].node.0].flex_shrink * m.max(1.0)
                    })
                    .sum();
                if total_shrink > 0.0 {
                    for &i in &line {
                        let item_id = flex_items[i].node;
                        let item_m = if is_row {
                            flex_items[i].lb.rect.w
                        } else {
                            flex_items[i].lb.rect.h
                        };
                        let w_shrink = ctx.styles[item_id.0].flex_shrink * item_m.max(1.0);
                        if w_shrink > 0.0 {
                            let new_m = (item_m + remaining * (w_shrink / total_shrink)).max(0.0);
                            if is_row {
                                if matches!(ctx.doc.get(item_id).kind, NodeKind::Element(_)) {
                                    flex_items[i].lb = layout_block_element(
                                        ctx,
                                        item_id,
                                        0.0,
                                        0.0,
                                        BlockConstraints {
                                            avail_w: new_m,
                                            avail_h: container_explicit_h,
                                            forced_w: Some(new_m),
                                            forced_h: None,
                                            shrink_to_fit: false,
                                            ignore_auto_h_margins: true,
                                        },
                                        out_abs,
                                    );
                                } else {
                                    flex_items[i].lb.rect.w = new_m;
                                }
                                flex_items[i].base_main_outer =
                                    flex_items[i].lb.rect.w + flex_items[i].margin_main_start + flex_items[i].margin_main_end;
                            } else {
                                if matches!(ctx.doc.get(item_id).kind, NodeKind::Element(_)) {
                                    flex_items[i].lb = layout_block_element(
                                        ctx,
                                        item_id,
                                        0.0,
                                        0.0,
                                        BlockConstraints {
                                            avail_w: (inner_w - flex_items[i].margin[3] - flex_items[i].margin[1]).max(0.0),
                                            avail_h: container_explicit_h,
                                            forced_w: None,
                                            forced_h: Some(new_m),
                                            shrink_to_fit: false,
                                            ignore_auto_h_margins: true,
                                        },
                                        out_abs,
                                    );
                                } else {
                                    flex_items[i].lb.rect.h = new_m;
                                }
                                flex_items[i].base_main_outer =
                                    flex_items[i].lb.rect.h + flex_items[i].margin_main_start + flex_items[i].margin_main_end;
                            }
                        }
                    }
                }
            }
        }

        let final_sum: f32 = line.iter().map(|&i| flex_items[i].base_main_outer).sum();
        let line_cross = if !is_row && !wrap {
            inner_w.max(
                line.iter()
                    .map(|&i| flex_items[i].lb.rect.w + flex_items[i].margin_cross_start + flex_items[i].margin_cross_end)
                    .fold(0.0f32, f32::max),
            )
        } else {
            line.iter()
                .map(|&i| {
                    let c = if is_row {
                        flex_items[i].lb.rect.h
                    } else {
                        flex_items[i].lb.rect.w
                    };
                    c + flex_items[i].margin_cross_start + flex_items[i].margin_cross_end
                })
                .fold(0.0f32, f32::max)
        };

        let container_main = if is_row {
            inner_w
        } else {
            container_explicit_h.unwrap_or(final_sum + gaps_total)
        };
        let free_space = (container_main - final_sum - gaps_total).max(0.0);

        let auto_margin_count: usize = line
            .iter()
            .map(|&i| {
                (flex_items[i].margin_main_start_auto as usize)
                    + (flex_items[i].margin_main_end_auto as usize)
            })
            .sum();

        let (mut main_pos, extra_gap, per_auto_margin) = if auto_margin_count > 0 {
            (0.0, main_gap, free_space / auto_margin_count as f32)
        } else {
            let (p, g) = match st.justify_content {
                JustifyContent::Center => (free_space * 0.5, main_gap),
                JustifyContent::FlexEnd => (free_space, main_gap),
                JustifyContent::SpaceBetween if line.len() > 1 => {
                    (0.0, main_gap + free_space / (line.len() - 1) as f32)
                }
                JustifyContent::SpaceAround => {
                    let step = free_space / line.len() as f32;
                    (step * 0.5, main_gap + step)
                }
                JustifyContent::SpaceEvenly => {
                    let step = free_space / (line.len() + 1) as f32;
                    (step, main_gap + step)
                }
                _ => (0.0, main_gap),
            };
            (p, g, 0.0)
        };

        for &i in &line {
            let item_id = flex_items[i].node;
            let ist = &ctx.styles[item_id.0];
            let align = ist.align_self.unwrap_or(st.align_items);
            let fi_ms_auto = flex_items[i].margin_main_start_auto;
            let fi_me_auto = flex_items[i].margin_main_end_auto;
            let fi_m_start = flex_items[i].margin_main_start + if fi_ms_auto { per_auto_margin } else { 0.0 };
            let fi_m_end = flex_items[i].margin_main_end + if fi_me_auto { per_auto_margin } else { 0.0 };
            let fi_c_start = flex_items[i].margin_cross_start;
            let fi_c_end = flex_items[i].margin_cross_end;
            let fi_c_auto = flex_items[i].margin_cross_auto;
            let base_outer = flex_items[i].base_main_outer;
            let mut lb = std::mem::replace(&mut flex_items[i].lb, empty_box(item_id));

            let avail_cross = (line_cross - fi_c_start - fi_c_end).max(0.0);
            let item_cross = if is_row { lb.rect.h } else { lb.rect.w };
            let cross_off = if fi_c_auto {
                fi_c_start + ((avail_cross - item_cross) * 0.5).max(0.0)
            } else {
                fi_c_start
                    + match align {
                        AlignItems::Center => ((avail_cross - item_cross) * 0.5).max(0.0),
                        AlignItems::FlexEnd => (avail_cross - item_cross).max(0.0),
                        AlignItems::Stretch => {
                            if is_row && ist.height == Length::Auto && avail_cross > lb.rect.h {
                                let dh = avail_cross - lb.rect.h;
                                lb.rect.h = avail_cross;
                                lb.content_rect.h += dh;
                            } else if !is_row && ist.width == Length::Auto && avail_cross > lb.rect.w {
                                let dw = avail_cross - lb.rect.w;
                                lb.rect.w = avail_cross;
                                lb.content_rect.w += dw;
                            }
                            0.0
                        }
                        _ => 0.0,
                    }
            };

            let (tx, ty) = if is_row {
                (cx + main_pos + fi_m_start, cy + cross_cursor + cross_off)
            } else {
                (cx + cross_cursor + cross_off, cy + main_pos + fi_m_start)
            };
            let (css_tx, css_ty) = css_translate_offset(ctx, ist, lb.rect.w, lb.rect.h);
            let dx = tx - (lb.rect.x - css_tx);
            let dy = ty - (lb.rect.y - css_ty);
            translate_box(&mut lb, dx, dy);
            let used_outer = (base_outer - flex_items[i].margin_main_start - flex_items[i].margin_main_end)
                + fi_m_start
                + fi_m_end;
            main_pos += used_outer + extra_gap;
            out.push(lb);
        }

        cross_cursor += line_cross + cross_gap;
    }

    let total_h = if is_row {
        (cross_cursor - cross_gap).max(0.0)
    } else {
        let max_y = out.iter().map(|b| b.rect.y + b.rect.h).fold(cy, f32::max);
        (max_y - cy).max(0.0)
    };
    (out, total_h)
}

fn layout_grid_container(
    ctx: &mut LayoutCtx<'_>,
    node: NodeId,
    cx: f32,
    cy: f32,
    inner_w: f32,
    avail_h: Option<f32>,
    out_abs: &mut Vec<DeferredAbs>,
) -> (Vec<LayoutBox>, f32) {
    let st = &ctx.styles[node.0];
    let em = st.font_size;
    let col_gap = st
        .column_gap
        .resolve_or(inner_w, em, ctx.rem_px, ctx.vw, ctx.vh, 0.0);
    let row_gap = st
        .row_gap
        .resolve_or(avail_h.unwrap_or(0.0), em, ctx.rem_px, ctx.vw, ctx.vh, 0.0);

    let mut items: Vec<NodeId> = Vec::new();
    for c in ctx.doc.children(node) {
        if matches!(ctx.doc.get(c).kind, NodeKind::Element(_)) {
            let cst = &ctx.styles[c.0];
            if cst.display == Display::None {
                continue;
            }
            if cst.position == Position::Fixed {
                ctx.fixed_nodes.push(c);
                continue;
            }
            if cst.position == Position::Absolute {
                out_abs.push(DeferredAbs {
                    node: c,
                    static_x: cx,
                    static_y: cy,
                });
                continue;
            }
            items.push(c);
        }
    }
    if items.is_empty() {
        return (Vec::new(), 0.0);
    }

    let col_widths = resolve_grid_columns(&st.grid_template_columns, inner_w, col_gap, items.len());
    let num_cols = col_widths.len().max(1);

    let mut out = Vec::new();
    let mut col = 0usize;
    let mut row_y = cy;
    let mut row_boxes: Vec<(usize, LayoutBox)> = Vec::new();
    let mut row_h = 0.0f32;

    for item in items {
        let span = ctx.styles[item.0].grid_column_span.min(num_cols).max(1);
        if col + span > num_cols && !row_boxes.is_empty() {
            flush_grid_row(&mut row_boxes, &mut out, row_h, ctx.styles);
            row_y += row_h + row_gap;
            row_h = 0.0;
            col = 0;
        }
        let cell_x = cx + col_widths[..col].iter().sum::<f32>() + col_gap * col as f32;
        let cell_w = col_widths[col..(col + span).min(num_cols)]
            .iter()
            .sum::<f32>()
            + col_gap * (span - 1) as f32;

        let lb = layout_block_element(
            ctx,
            item,
            cell_x,
            row_y,
            BlockConstraints::flow(cell_w, avail_h),
            out_abs,
        );
        row_h = row_h.max(lb.rect.h);
        row_boxes.push((col, lb));
        col += span;
    }
    if !row_boxes.is_empty() {
        flush_grid_row(&mut row_boxes, &mut out, row_h, ctx.styles);
        row_y += row_h;
    }

    (out, (row_y - cy).max(0.0))
}

fn flush_grid_row(
    row_boxes: &mut Vec<(usize, LayoutBox)>,
    out: &mut Vec<LayoutBox>,
    row_h: f32,
    styles: &[ComputedStyle],
) {
    for (_, mut lb) in row_boxes.drain(..) {
        if styles[lb.style_idx].height == Length::Auto && lb.rect.h < row_h {
            let dh = row_h - lb.rect.h;
            lb.rect.h = row_h;
            lb.content_rect.h += dh;
        }
        out.push(lb);
    }
}

fn resolve_grid_columns(tmpl: &GridTemplate, inner_w: f32, gap: f32, item_count: usize) -> Vec<f32> {
    match tmpl {
        GridTemplate::None => vec![inner_w],
        GridTemplate::AutoRepeat { min, .. } => {
            let min_w = match min {
                GridTrack::Px(p) => *p,
                GridTrack::Percent(p) => inner_w * (*p / 100.0),
                _ => 200.0,
            }
            .max(40.0);
            let cols = (((inner_w + gap) / (min_w + gap)).floor() as usize).clamp(1, item_count.max(1));
            let w = ((inner_w - gap * (cols - 1) as f32) / cols as f32).max(20.0);
            vec![w; cols]
        }
        GridTemplate::Tracks(tracks) => {
            if tracks.is_empty() {
                return vec![inner_w];
            }
            let total_gap = gap * tracks.len().saturating_sub(1) as f32;
            let mut fixed = 0.0f32;
            let mut fr_sum = 0.0f32;
            let mut widths = vec![0.0f32; tracks.len()];
            for (i, t) in tracks.iter().enumerate() {
                match t {
                    GridTrack::Px(p) => {
                        widths[i] = *p;
                        fixed += *p;
                    }
                    GridTrack::Percent(p) => {
                        let w = inner_w * (*p / 100.0);
                        widths[i] = w;
                        fixed += w;
                    }
                    GridTrack::Fr(f) => fr_sum += *f,
                    GridTrack::Auto => fr_sum += 1.0,
                    GridTrack::MinMax(_, max) => {
                        if let GridTrack::Fr(f) = **max {
                            fr_sum += f;
                        } else {
                            fr_sum += 1.0;
                        }
                    }
                }
            }
            let rem = (inner_w - total_gap - fixed).max(0.0);
            for (i, t) in tracks.iter().enumerate() {
                let f = match t {
                    GridTrack::Fr(f) => *f,
                    GridTrack::Auto => 1.0,
                    GridTrack::MinMax(_, max) => {
                        if let GridTrack::Fr(f) = **max {
                            f
                        } else {
                            1.0
                        }
                    }
                    _ => 0.0,
                };
                if f > 0.0 && fr_sum > 0.0 {
                    widths[i] = rem * (f / fr_sum);
                }
            }
            widths
        }
    }
}

fn layout_table(
    ctx: &mut LayoutCtx<'_>,
    table_node: NodeId,
    cx: f32,
    cy: f32,
    inner_w: f32,
    shrink_table: bool,
    out_abs: &mut Vec<DeferredAbs>,
) -> (Vec<LayoutBox>, f32, f32) {
    let mut rows = Vec::new();
    collect_table_rows(ctx.doc, table_node, &mut rows);
    if rows.is_empty() {
        return (Vec::new(), 0.0, 0.0);
    }

    let mut row_cells: Vec<Vec<(NodeId, usize)>> = Vec::with_capacity(rows.len());
    let mut max_cols = 1usize;
    for r in rows {
        let mut cells = Vec::new();
        let mut row_col_sum = 0usize;
        for c in ctx.doc.children(r) {
            if let Some(el) = ctx.doc.element(c) {
                if (el.tag == "td" || el.tag == "th") && ctx.styles[c.0].display != Display::None {
                    let colspan = el
                        .get_attr("colspan")
                        .and_then(|s| s.trim().parse::<usize>().ok())
                        .unwrap_or(1)
                        .max(1);
                    cells.push((c, colspan));
                    row_col_sum += colspan;
                }
            }
        }
        max_cols = max_cols.max(row_col_sum);
        row_cells.push(cells);
    }

    let mut col_prefs = vec![0.0f32; max_cols];
    let mut col_mins = vec![0.0f32; max_cols];
    for cells in &row_cells {
        let mut ci = 0usize;
        for &(cell, colspan) in cells {
            let pref = measure_shrink_width(ctx, cell, inner_w, 0).max(20.0);
            let min_w = measure_min_width(ctx, cell, 0).max(20.0);
            if colspan == 1 && ci < max_cols {
                col_prefs[ci] = col_prefs[ci].max(pref);
                col_mins[ci] = col_mins[ci].max(min_w);
            } else {
                let per = pref / colspan as f32;
                let per_min = min_w / colspan as f32;
                for c in ci..(ci + colspan).min(max_cols) {
                    col_prefs[c] = col_prefs[c].max(per);
                    col_mins[c] = col_mins[c].max(per_min);
                }
            }
            ci += colspan;
        }
    }
    for (cp, cm) in col_prefs.iter_mut().zip(col_mins.iter_mut()) {
        if *cp < 1.0 {
            *cp = 40.0;
        }
        *cm = (*cm).min(*cp);
    }

    let pref_sum: f32 = col_prefs.iter().sum();
    let min_sum: f32 = col_mins.iter().sum();
    let target_w = if shrink_table {
        pref_sum.min(inner_w)
    } else {
        inner_w
    };
    let mut col_widths = col_prefs.clone();
    if pref_sum > target_w && pref_sum > 0.0 {
        let slack_sum: f32 = col_prefs.iter().zip(col_mins.iter()).map(|(p, m)| (p - m).max(0.0)).sum();
        if target_w >= min_sum && slack_sum > 0.5 {
            let keep_slack = target_w - min_sum;
            let k = keep_slack / slack_sum;
            for ((cw, cp), cm) in col_widths.iter_mut().zip(col_prefs.iter()).zip(col_mins.iter()) {
                *cw = cm + (cp - cm).max(0.0) * k;
            }
        } else {
            let scale = target_w / pref_sum;
            for cw in &mut col_widths {
                *cw *= scale;
            }
        }
    } else if !shrink_table && target_w > pref_sum && pref_sum > 0.0 {
        let scale = target_w / pref_sum;
        for cw in &mut col_widths {
            *cw *= scale;
        }
    }
    let used_table_w: f32 = col_widths.iter().sum();

    let mut out = Vec::new();
    let mut y = cy;
    for cells in row_cells {
        let mut ci = 0usize;
        let mut row_h = 0.0f32;
        let mut row_boxes = Vec::new();
        for (cell, colspan) in cells {
            let start_c = ci.min(max_cols.saturating_sub(1));
            let end_c = (ci + colspan).min(max_cols);
            let cell_x = cx + col_widths[..start_c].iter().sum::<f32>();
            let cell_w = col_widths[start_c..end_c].iter().sum::<f32>().max(16.0);
            let lb = layout_block_element(
                ctx,
                cell,
                cell_x,
                y,
                BlockConstraints {
                    avail_w: cell_w,
                    avail_h: None,
                    forced_w: Some(cell_w),
                    forced_h: None,
                    shrink_to_fit: false,
                    ignore_auto_h_margins: true,
                },
                out_abs,
            );
            row_h = row_h.max(lb.rect.h);
            row_boxes.push(lb);
            ci += colspan;
        }
        for mut b in row_boxes {
            if b.rect.h < row_h {
                let dh = row_h - b.rect.h;
                b.rect.h = row_h;
                b.content_rect.h += dh;
            }
            out.push(b);
        }
        y += row_h;
    }
    (out, (y - cy).max(0.0), used_table_w)
}

fn collect_table_rows(doc: &Document, node: NodeId, out: &mut Vec<NodeId>) {
    for c in doc.children(node) {
        if let Some(el) = doc.element(c) {
            if el.tag == "tr" {
                out.push(c);
            } else if matches!(el.tag.as_str(), "thead" | "tbody" | "tfoot") {
                collect_table_rows(doc, c, out);
            }
        }
    }
}

fn measure_min_width(ctx: &mut LayoutCtx<'_>, node: NodeId, depth: usize) -> f32 {
    if depth > 48 {
        return 0.0;
    }
    let st = &ctx.styles[node.0];
    if st.display == Display::None || matches!(st.position, Position::Absolute | Position::Fixed) {
        return 0.0;
    }
    let em = st.font_size;
    let pad = resolve_edges(&st.padding, 0.0, em, ctx.rem_px, ctx.vw, ctx.vh);
    let extra = pad[1] + pad[3] + st.border_width[1] + st.border_width[3];
    if let NodeKind::Text(t) = &ctx.doc.get(node).kind {
        let font = create_font(&st.font_family, st.font_size, st.font_weight, st.font_italic);
        return t
            .split_whitespace()
            .map(|w| ctx.glyphs.measure(font, w).0)
            .fold(0.0f32, f32::max);
    }
    if let Length::Px(px) = st.min_width {
        if px > 0.0 {
            return px + extra;
        }
    }
    let mut best = 0.0f32;
    for c in ctx.doc.children(node) {
        best = best.max(measure_min_width(ctx, c, depth + 1));
    }
    best + extra
}

fn measure_words_width(glyphs: &mut GlyphCache, st: &ComputedStyle, text: &str) -> (f32, f32) {
    let font = create_font(&st.font_family, st.font_size, st.font_weight, st.font_italic);
    // Sum word-by-word identically to `collect_inline_pieces` so shrink-to-fit never false-wraps the last word.
    let space_w = glyphs.measure(font, " ").0;
    let mut tw = 0.0f32;
    let mut words = text.split_whitespace();
    if let Some(first) = words.next() {
        tw += glyphs.measure(font, first).0;
        for w in words {
            tw += space_w + glyphs.measure(font, w).0;
        }
    }
    (tw, space_w)
}

fn measure_shrink_width(ctx: &mut LayoutCtx<'_>, node: NodeId, max_w: f32, depth: usize) -> f32 {
    if depth > 48 {
        return max_w;
    }
    let st = &ctx.styles[node.0];
    let em = st.font_size;
    let pad = resolve_edges(&st.padding, max_w, em, ctx.rem_px, ctx.vw, ctx.vh);
    let border = st.border_width;
    let outer_extra = pad[1] + pad[3] + border[1] + border[3];

    if let Some(w) = resolve_definite(&st.width, Some(max_w), em, ctx.rem_px, ctx.vw, ctx.vh) {
        let mut bw = if st.box_sizing == BoxSizing::BorderBox {
            w
        } else {
            w + outer_extra
        };
        if let Some(mx) = resolve_definite(&st.max_width, Some(max_w), em, ctx.rem_px, ctx.vw, ctx.vh) {
            bw = bw.min(mx);
        }
        if let Some(mn) = resolve_definite(&st.min_width, Some(max_w), em, ctx.rem_px, ctx.vw, ctx.vh) {
            bw = bw.max(mn);
        }
        return bw.min(max_w).max(0.0);
    }

    if let NodeKind::Text(t) = &ctx.doc.get(node).kind {
        let (tw, _) = measure_words_width(ctx.glyphs, st, t);
        return (tw + 0.5 + outer_extra).min(max_w);
    }

    if let Some(el) = ctx.doc.element(node) {
        if el.tag == "svg" {
            let (cw, _) = measure_svg_size(ctx, node, el, st, max_w, None);
            return (cw + outer_extra).min(max_w);
        }
        if el.tag == "img" {
            let (cw, _) = measure_img_size(ctx, node, max_w, None);
            return (cw + outer_extra).min(max_w);
        }
        if matches!(el.tag.as_str(), "input" | "textarea" | "select")
            || (el.tag == "button" && !has_element_children(ctx.doc, node))
        {
            return layout_atomic_form_control(ctx, node, el, st, max_w, None)
                .rect
                .w
                .min(max_w);
        }
    }

    let inner_cap = (max_w - outer_extra).max(0.0);
    let mut best_inner = 0.0f32;
    let is_flex_row = matches!(st.display, Display::Flex | Display::InlineFlex)
        && matches!(st.flex_direction, FlexDirection::Row | FlexDirection::RowReverse);

    if is_flex_row || st.display == Display::TableRow {
        let gap = if is_flex_row {
            st.column_gap
                .resolve_or(inner_cap, em, ctx.rem_px, ctx.vw, ctx.vh, 0.0)
        } else {
            0.0
        };
        let mut sum = 0.0f32;
        let mut cnt = 0usize;
        for c in ctx.doc.children(node) {
            let cst = &ctx.styles[c.0];
            if matches!(ctx.doc.get(c).kind, NodeKind::Element(_)) {
                if cst.display == Display::None
                    || matches!(cst.position, Position::Absolute | Position::Fixed)
                {
                    continue;
                }
                let cm = resolve_edges(&cst.margin, inner_cap, cst.font_size, ctx.rem_px, ctx.vw, ctx.vh);
                let ml = if cst.margin[3] == Length::Auto { 0.0 } else { cm[3] };
                let mr = if cst.margin[1] == Length::Auto { 0.0 } else { cm[1] };
                sum += measure_shrink_width(ctx, c, inner_cap, depth + 1) + ml + mr;
                cnt += 1;
            } else if matches!(ctx.doc.get(c).kind, NodeKind::Text(ref t) if !t.trim().is_empty()) {
                sum += measure_shrink_width(ctx, c, inner_cap, depth + 1);
                cnt += 1;
            }
        }
        best_inner = sum + gap * cnt.saturating_sub(1) as f32;
    } else {
        let mut inline_line = 0.0f32;
        let mut saw_inline_space = false;
        for c in ctx.doc.children(node) {
            match &ctx.doc.get(c).kind {
                NodeKind::Comment(_) => continue,
                NodeKind::Text(t) => {
                    let s = collapse_ws(t);
                    if s.is_empty() {
                        if inline_line > 0.0 {
                            saw_inline_space = true;
                        }
                        continue;
                    }
                    let cst = &ctx.styles[c.0];
                    let (tw, space_w) = measure_words_width(ctx.glyphs, cst, t);
                    let leading_space = if saw_inline_space || (inline_line > 0.0 && t.starts_with(char::is_whitespace)) {
                        space_w
                    } else {
                        0.0
                    };
                    inline_line += leading_space + tw;
                    saw_inline_space = t.ends_with(char::is_whitespace);
                    best_inner = best_inner.max(inline_line + 0.5);
                }
                NodeKind::Element(el) => {
                    let cst = &ctx.styles[c.0];
                    if cst.display == Display::None
                        || matches!(cst.position, Position::Absolute | Position::Fixed)
                    {
                        continue;
                    }
                    if el.tag == "br" {
                        best_inner = best_inner.max(inline_line);
                        inline_line = 0.0;
                        saw_inline_space = false;
                        continue;
                    }
                    let is_inline_like = matches!(
                        cst.display,
                        Display::Inline
                            | Display::InlineBlock
                            | Display::InlineFlex
                            | Display::InlineGrid
                    ) || el.tag == "img"
                        || el.tag == "svg"
                        || is_form_element(&el.tag);
                    let cm = resolve_edges(&cst.margin, inner_cap, cst.font_size, ctx.rem_px, ctx.vw, ctx.vh);
                    let ml = if cst.margin[3] == Length::Auto { 0.0 } else { cm[3] };
                    let mr = if cst.margin[1] == Length::Auto { 0.0 } else { cm[1] };
                    let cw = measure_shrink_width(ctx, c, inner_cap, depth + 1) + ml + mr;
                    if is_inline_like {
                        let gap = if saw_inline_space && inline_line > 0.0 {
                            let font = create_font(&cst.font_family, cst.font_size, cst.font_weight, cst.font_italic);
                            ctx.glyphs.measure(font, " ").0
                        } else {
                            0.0
                        };
                        inline_line += gap + cw;
                        saw_inline_space = false;
                        best_inner = best_inner.max(inline_line);
                    } else {
                        best_inner = best_inner.max(inline_line).max(cw);
                        inline_line = 0.0;
                        saw_inline_space = false;
                    }
                }
                _ => {}
            }
        }
    }

    let mut total = best_inner + outer_extra;
    if let Some(mx) = resolve_definite(&st.max_width, Some(max_w), em, ctx.rem_px, ctx.vw, ctx.vh) {
        total = total.min(mx);
    }
    if let Some(mn) = resolve_definite(&st.min_width, Some(max_w), em, ctx.rem_px, ctx.vw, ctx.vh) {
        total = total.max(mn);
    }
    total.min(max_w).max(0.0)
}

fn collapse_ws(s: &str) -> String {
    let mut out = String::new();
    let mut last_ws = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !last_ws && !out.is_empty() {
                out.push(' ');
                last_ws = true;
            }
        } else {
            last_ws = false;
            out.push(ch);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn compute_block_width(
    ctx: &mut LayoutCtx<'_>,
    node: NodeId,
    st: &ComputedStyle,
    bc: &BlockConstraints,
    margin: [f32; 4],
    padding: [f32; 4],
    border: [f32; 4],
    em: f32,
) -> (f32, f32, f32) {
    let ml_auto = st.margin[3] == Length::Auto;
    let mr_auto = st.margin[1] == Length::Auto;
    let ml = if ml_auto { 0.0 } else { margin[3] };
    let mr = if mr_auto { 0.0 } else { margin[1] };

    let mut w = if let Some(fw) = bc.forced_w {
        fw
    } else if let Some(explicit) = resolve_definite(&st.width, Some(bc.avail_w), em, ctx.rem_px, ctx.vw, ctx.vh) {
        if st.box_sizing == BoxSizing::BorderBox {
            explicit
        } else {
            explicit + padding[1] + padding[3] + border[1] + border[3]
        }
    } else if bc.shrink_to_fit {
        measure_shrink_width(ctx, node, (bc.avail_w - ml - mr).max(0.0), 0)
    } else {
        (bc.avail_w - ml - mr).max(0.0)
    };

    if bc.forced_w.is_none() {
        if let Some(max_w) = resolve_definite(&st.max_width, Some(bc.avail_w), em, ctx.rem_px, ctx.vw, ctx.vh) {
            let mw = if st.box_sizing == BoxSizing::BorderBox {
                max_w
            } else {
                max_w + padding[1] + padding[3] + border[1] + border[3]
            };
            w = w.min(mw);
        }
        if let Some(min_w) = resolve_definite(&st.min_width, Some(bc.avail_w), em, ctx.rem_px, ctx.vw, ctx.vh) {
            let mnw = if st.box_sizing == BoxSizing::BorderBox {
                min_w
            } else {
                min_w + padding[1] + padding[3] + border[1] + border[3]
            };
            w = w.max(mnw);
        }
    }

    if bc.ignore_auto_h_margins || bc.shrink_to_fit {
        return (w.max(0.0), ml, mr);
    }

    let rem_x = (bc.avail_w - w).max(0.0);
    let (final_ml, final_mr) = match (ml_auto, mr_auto) {
        (true, true) => (rem_x * 0.5, rem_x * 0.5),
        (true, false) => ((rem_x - mr).max(0.0), mr),
        (false, true) => (ml, (rem_x - ml).max(0.0)),
        (false, false) => (ml, mr),
    };
    (w.max(0.0), final_ml, final_mr)
}

fn measure_svg_size(
    ctx: &LayoutCtx<'_>,
    node: NodeId,
    el: &ElementData,
    st: &ComputedStyle,
    avail_w: f32,
    avail_h: Option<f32>,
) -> (f32, f32) {
    let em = st.font_size;
    let ser = ctx.doc.serialize_outer_html(node);
    let (nat_w, nat_h) = svg_intrinsic_size(ser.as_bytes());
    let html_w = el
        .get_attr("width")
        .and_then(parse_html_length)
        .and_then(|l| resolve_definite(&l, Some(avail_w), em, ctx.rem_px, ctx.vw, ctx.vh));
    let html_h = el
        .get_attr("height")
        .and_then(parse_html_length)
        .and_then(|l| resolve_definite(&l, avail_h, em, ctx.rem_px, ctx.vw, ctx.vh));

    let css_w = resolve_definite(&st.width, Some(avail_w), em, ctx.rem_px, ctx.vw, ctx.vh);
    let css_h = resolve_definite(&st.height, avail_h, em, ctx.rem_px, ctx.vw, ctx.vh);

    let w_given = css_w.or(html_w);
    let h_given = css_h.or(html_h);

    let (w, h) = match (w_given, h_given, nat_w, nat_h) {
        (Some(w), Some(h), _, _) => (w, h),
        (Some(w), None, Some(nw), Some(nh)) if nw > 0.0 => (w, w * (nh / nw)),
        (None, Some(h), Some(nw), Some(nh)) if nh > 0.0 => (h * (nw / nh), h),
        (Some(w), None, _, _) => (w, w),
        (None, Some(h), _, _) => (h, h),
        (None, None, Some(nw), Some(nh)) => (nw, nh),
        (None, None, Some(nw), None) => (nw, nw),
        (None, None, None, Some(nh)) => (nh, nh),
        (None, None, None, None) => (24.0, 24.0),
    };
    (w.max(0.0).min(avail_w.max(24.0)), h.max(0.0))
}

fn measure_img_size(
    ctx: &LayoutCtx<'_>,
    node: NodeId,
    avail_w: f32,
    avail_h: Option<f32>,
) -> (f32, f32) {
    let st = &ctx.styles[node.0];
    let em = st.font_size;
    let el = ctx.doc.element(node);
    let src = el.and_then(|e| e.effective_img_src()).unwrap_or("");
    let loaded = ctx
        .images
        .get(src)
        .map(|i| (i.width as f32, i.height as f32));

    let html_w = el
        .and_then(|e| e.get_attr("width"))
        .and_then(parse_html_length)
        .and_then(|l| resolve_definite(&l, Some(avail_w), em, ctx.rem_px, ctx.vw, ctx.vh));
    let html_h = el
        .and_then(|e| e.get_attr("height"))
        .and_then(parse_html_length)
        .and_then(|l| resolve_definite(&l, avail_h, em, ctx.rem_px, ctx.vw, ctx.vh));

    let css_w = resolve_definite(&st.width, Some(avail_w), em, ctx.rem_px, ctx.vw, ctx.vh);
    let css_h = resolve_definite(&st.height, avail_h, em, ctx.rem_px, ctx.vw, ctx.vh);
    let w_opt = css_w.or(html_w);
    let h_opt = css_h.or(html_h);

    let (mut w, mut h) = match (w_opt, h_opt, loaded) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some((nw, nh))) => (w, w * (nh / nw.max(1.0))),
        (None, Some(h), Some((nw, nh))) => (h * (nw / nh.max(1.0)), h),
        (None, None, Some((nw, nh))) => {
            let cw = nw.min(avail_w);
            (cw, cw * (nh / nw.max(1.0)))
        }
        (Some(w), None, None) => (w, 0.0),
        (None, Some(h), None) => (0.0, h),
        (None, None, None) => (0.0, 0.0),
    };

    if let Some(mw) = resolve_definite(&st.max_width, Some(avail_w), em, ctx.rem_px, ctx.vw, ctx.vh) {
        if w > mw && w > 0.0 {
            h *= mw / w;
            w = mw;
        }
    }
    if let Some(mh) = resolve_definite(&st.max_height, avail_h, em, ctx.rem_px, ctx.vw, ctx.vh) {
        if h > mh && h > 0.0 {
            w *= mh / h;
            h = mh;
        }
    }
    (w.max(0.0), h.max(0.0))
}

fn resolve_edges(arr: &[Length; 4], base: f32, em: f32, rem: f32, vw: f32, vh: f32) -> [f32; 4] {
    [
        arr[0].resolve_or(base, em, rem, vw, vh, 0.0),
        arr[1].resolve_or(base, em, rem, vw, vh, 0.0),
        arr[2].resolve_or(base, em, rem, vw, vh, 0.0),
        arr[3].resolve_or(base, em, rem, vw, vh, 0.0),
    ]
}

fn resolve_radii(
    arr: &[Length; 4],
    border_w: f32,
    border_h: f32,
    em: f32,
    rem: f32,
    vw: f32,
    vh: f32,
) -> [f32; 4] {
    let base = border_w.min(border_h).max(0.0);
    let max_r = base * 0.5;
    [
        arr[0].resolve_or(base, em, rem, vw, vh, 0.0).min(max_r).max(0.0),
        arr[1].resolve_or(base, em, rem, vw, vh, 0.0).min(max_r).max(0.0),
        arr[2].resolve_or(base, em, rem, vw, vh, 0.0).min(max_r).max(0.0),
        arr[3].resolve_or(base, em, rem, vw, vh, 0.0).min(max_r).max(0.0),
    ]
}

fn css_translate_offset(ctx: &LayoutCtx<'_>, st: &ComputedStyle, w: f32, h: f32) -> (f32, f32) {
    if matches!(st.position, Position::Absolute | Position::Fixed) {
        return (0.0, 0.0);
    }
    let tx = resolve_definite(&st.translate_x, Some(w), st.font_size, ctx.rem_px, ctx.vw, ctx.vh).unwrap_or(0.0);
    let ty = resolve_definite(&st.translate_y, Some(h), st.font_size, ctx.rem_px, ctx.vw, ctx.vh).unwrap_or(0.0);
    (tx, ty)
}

fn translate_box(lb: &mut LayoutBox, dx: f32, dy: f32) {
    if dx == 0.0 && dy == 0.0 {
        return;
    }
    lb.rect.x += dx;
    lb.rect.y += dy;
    lb.content_rect.x += dx;
    lb.content_rect.y += dy;
    for ch in &mut lb.children {
        translate_box(ch, dx, dy);
    }
}

fn is_form_element(tag: &str) -> bool {
    matches!(tag, "input" | "button" | "textarea" | "select")
}

fn empty_box(node: NodeId) -> LayoutBox {
    LayoutBox {
        node: Some(node),
        kind: BoxKind::Block,
        rect: Rect::default(),
        content_rect: Rect::default(),
        padding: [0.0; 4],
        border: [0.0; 4],
        radii: [0.0; 4],
        style_idx: node.0,
        z_index: 0,
        is_fixed: false,
        children: Vec::new(),
    }
}

pub fn hit_test(
    root: &LayoutBox,
    doc: &Document,
    styles: &[ComputedStyle],
    x: f32,
    y: f32,
    scroll_y: f32,
) -> HitResult {
    let mut best: Option<NodeId> = None;
    let view_h = 800.0f32;
    let mut neg_overlays = Vec::new();
    collect_neg_stacking_hit(root, styles, &mut neg_overlays, scroll_y, view_h, 0.0);
    if !neg_overlays.is_empty() {
        hit_overlays(&mut neg_overlays, styles, x, y, scroll_y, view_h, &mut best, false);
    }
    let mut overlays = Vec::new();
    hit_recursive(root, styles, x, y, scroll_y, view_h, &mut best, &mut overlays, true, true, false, 0.0);
    hit_overlays(&mut overlays, styles, x, y, scroll_y, view_h, &mut best, false);

    let mut link_href = None;
    let mut clickable = None;
    let mut cursor = CursorKind::Default;

    if let Some(leaf) = best {
        let mut cur = Some(leaf);
        while let Some(id) = cur {
            if let Some(el) = doc.element(id) {
                let role_clickable = el.get_attr("role").is_some_and(|r| {
                    matches!(
                        r.to_ascii_lowercase().as_str(),
                        "button" | "link" | "tab" | "menuitem" | "option" | "switch" | "checkbox" | "radio"
                    )
                });
                let has_tabindex = el.get_attr("tabindex").is_some_and(|t| t.trim() != "-1");
                if clickable.is_none()
                    && (el.tag == "button"
                        || el.tag == "input"
                        || el.tag == "textarea"
                        || el.tag == "select"
                        || el.tag == "label"
                        || el.get_attr("onclick").is_some()
                        || role_clickable
                        || has_tabindex)
                {
                    clickable = Some(id);
                }
                if role_clickable && cursor == CursorKind::Default {
                    cursor = CursorKind::Pointer;
                }
                if link_href.is_none() && el.tag == "a" {
                    if let Some(href) = el.get_attr("href") {
                        link_href = Some(href.to_string());
                        if clickable.is_none() {
                            clickable = Some(id);
                        }
                        cursor = CursorKind::Pointer;
                    }
                }
            }
            if cursor == CursorKind::Default && id.0 < styles.len() {
                if styles[id.0].cursor_pointer {
                    cursor = CursorKind::Pointer;
                } else if styles[id.0].cursor_text {
                    cursor = CursorKind::Text;
                }
            }
            cur = doc.get(id).parent;
        }
    }

    HitResult {
        node: best,
        link_href,
        cursor,
        clickable,
    }
}

pub(crate) fn sticky_vertical_offset(
    st: &ComputedStyle,
    box_y: f32,
    scroll_y: f32,
    view_h: f32,
    effective_fixed: bool,
) -> f32 {
    if effective_fixed || st.position != Position::Sticky {
        return 0.0;
    }
    let top_off = match st.top {
        Length::Px(p) => Some(p),
        Length::Rem(r) => Some(r * 16.0),
        Length::Em(e) => Some(e * st.font_size),
        Length::Percent(p) => Some(p * 0.01 * view_h),
        _ => None,
    };
    match top_off {
        Some(t) => ((scroll_y + t) - box_y).max(0.0),
        None => 0.0,
    }
}

fn collect_neg_stacking_hit<'a>(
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
            collect_neg_stacking_hit(ch, styles, out_neg, scroll_y, view_h, next_sticky);
        }
    }
}

fn hit_overlays<'a>(
    overlays: &mut Vec<(&'a LayoutBox, f32)>,
    styles: &[ComputedStyle],
    x: f32,
    y: f32,
    scroll_y: f32,
    view_h: f32,
    best: &mut Option<NodeId>,
    in_fixed: bool,
) {
    overlays.sort_by_key(|(b, _)| (b.z_index, b.is_fixed));
    for (ov, base_sticky) in overlays.drain(..) {
        let mut neg = Vec::new();
        let st = &styles[ov.style_idx.min(styles.len().saturating_sub(1))];
        let ov_sticky = base_sticky + sticky_vertical_offset(st, ov.rect.y + base_sticky, scroll_y, view_h, in_fixed || ov.is_fixed);
        collect_neg_stacking_hit(ov, styles, &mut neg, scroll_y, view_h, ov_sticky);
        if !neg.is_empty() {
            hit_overlays(&mut neg, styles, x, y, scroll_y, view_h, best, in_fixed || ov.is_fixed);
        }
        let mut nested = Vec::new();
        hit_recursive(ov, styles, x, y, scroll_y, view_h, best, &mut nested, false, false, in_fixed || ov.is_fixed, base_sticky);
        if !nested.is_empty() {
            hit_overlays(&mut nested, styles, x, y, scroll_y, view_h, best, in_fixed || ov.is_fixed);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn hit_recursive<'a>(
    lb: &'a LayoutBox,
    styles: &[ComputedStyle],
    x: f32,
    y: f32,
    scroll_y: f32,
    view_h: f32,
    best: &mut Option<NodeId>,
    out_overlays: &mut Vec<(&'a LayoutBox, f32)>,
    check_stacking: bool,
    skip_neg: bool,
    in_fixed: bool,
    sticky_dy: f32,
) {
    let st = &styles[lb.style_idx.min(styles.len().saturating_sub(1))];
    if st.sr_clip_hidden || st.scale_zero || st.opacity <= 0.001 {
        return;
    }
    if check_stacking {
        if lb.z_index < 0 {
            if !skip_neg {
                out_overlays.push((lb, sticky_dy));
            }
            return;
        }
        if lb.is_fixed || lb.z_index > 0 {
            out_overlays.push((lb, sticky_dy));
            return;
        }
    }

    let effective_fixed = in_fixed || lb.is_fixed;
    let total_sticky = sticky_dy + sticky_vertical_offset(st, lb.rect.y + sticky_dy, scroll_y, view_h, effective_fixed);
    let test_y = if effective_fixed { y } else { y + scroll_y - total_sticky };
    let clip_x = matches!(st.overflow_x, Overflow::Hidden | Overflow::Scroll | Overflow::Auto);
    let clip_y = matches!(st.overflow_y, Overflow::Hidden | Overflow::Scroll | Overflow::Auto);
    if (clip_x && (x < lb.rect.x || x >= lb.rect.x + lb.rect.w))
        || (clip_y && (test_y < lb.rect.y || test_y >= lb.rect.y + lb.rect.h))
    {
        return;
    }

    if !st.visibility_hidden && !st.pointer_events_none && lb.rect.contains(x, test_y) {
        if let Some(nid) = lb.node {
            *best = Some(nid);
        }
    }

    if clip_x || clip_y {
        let mut neg = Vec::new();
        collect_neg_stacking_hit(lb, styles, &mut neg, scroll_y, view_h, total_sticky);
        if !neg.is_empty() {
            hit_overlays(&mut neg, styles, x, y, scroll_y, view_h, best, effective_fixed);
        }
        let mut local_overlays = Vec::new();
        for ch in &lb.children {
            hit_recursive(ch, styles, x, y, scroll_y, view_h, best, &mut local_overlays, true, true, effective_fixed, total_sticky);
        }
        if !local_overlays.is_empty() {
            hit_overlays(&mut local_overlays, styles, x, y, scroll_y, view_h, best, effective_fixed);
        }
    } else {
        for ch in &lb.children {
            hit_recursive(ch, styles, x, y, scroll_y, view_h, best, out_overlays, true, skip_neg, effective_fixed, total_sticky);
        }
    }
}
