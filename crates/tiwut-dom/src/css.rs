//! From-scratch CSS3 parser, selector engine, cascade, custom properties, and computed styles.

use crate::dom::{Document, ElementData, NodeId, NodeKind};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CssColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl CssColor {
    pub const TRANSPARENT: Self = Self { r: 0, g: 0, b: 0, a: 0 };
    pub const BLACK: Self = Self { r: 0, g: 0, b: 0, a: 255 };
    pub const WHITE: Self = Self { r: 255, g: 255, b: 255, a: 255 };

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Length {
    Auto,
    None,
    Px(f32),
    Percent(f32),
    Em(f32),
    Rem(f32),
    Vw(f32),
    Vh(f32),
    Vmin(f32),
    Vmax(f32),
    Calc(Box<CalcTerm>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum CalcTerm {
    Val(Length),
    Num(f32),
    Add(Box<CalcTerm>, Box<CalcTerm>),
    Sub(Box<CalcTerm>, Box<CalcTerm>),
    Mul(Box<CalcTerm>, Box<CalcTerm>),
    Div(Box<CalcTerm>, Box<CalcTerm>),
    Min(Vec<CalcTerm>),
    Max(Vec<CalcTerm>),
    Clamp(Box<CalcTerm>, Box<CalcTerm>, Box<CalcTerm>),
}

impl Length {
    pub fn resolve(&self, base_px: f32, em_px: f32, rem_px: f32, vw: f32, vh: f32) -> Option<f32> {
        match self {
            Length::Auto | Length::None => None,
            Length::Px(v) => Some(*v),
            Length::Percent(p) => Some(base_px * (*p / 100.0)),
            Length::Em(e) => Some(em_px * *e),
            Length::Rem(r) => Some(rem_px * *r),
            Length::Vw(v) => Some(vw * (*v / 100.0)),
            Length::Vh(v) => Some(vh * (*v / 100.0)),
            Length::Vmin(v) => Some(vw.min(vh) * (*v / 100.0)),
            Length::Vmax(v) => Some(vw.max(vh) * (*v / 100.0)),
            Length::Calc(expr) => Some(expr.eval(base_px, em_px, rem_px, vw, vh)),
        }
    }

    pub fn resolve_or(&self, base_px: f32, em_px: f32, rem_px: f32, vw: f32, vh: f32, default: f32) -> f32 {
        self.resolve(base_px, em_px, rem_px, vw, vh).unwrap_or(default)
    }
}

impl CalcTerm {
    fn eval(&self, base_px: f32, em_px: f32, rem_px: f32, vw: f32, vh: f32) -> f32 {
        match self {
            CalcTerm::Val(l) => l.resolve(base_px, em_px, rem_px, vw, vh).unwrap_or(0.0),
            CalcTerm::Num(n) => *n,
            CalcTerm::Add(a, b) => a.eval(base_px, em_px, rem_px, vw, vh) + b.eval(base_px, em_px, rem_px, vw, vh),
            CalcTerm::Sub(a, b) => a.eval(base_px, em_px, rem_px, vw, vh) - b.eval(base_px, em_px, rem_px, vw, vh),
            CalcTerm::Mul(a, b) => a.eval(base_px, em_px, rem_px, vw, vh) * b.eval(base_px, em_px, rem_px, vw, vh),
            CalcTerm::Div(a, b) => {
                let d = b.eval(base_px, em_px, rem_px, vw, vh);
                if d.abs() < 1e-6 { 0.0 } else { a.eval(base_px, em_px, rem_px, vw, vh) / d }
            }
            CalcTerm::Min(items) => items
                .iter()
                .map(|it| it.eval(base_px, em_px, rem_px, vw, vh))
                .fold(f32::INFINITY, f32::min),
            CalcTerm::Max(items) => items
                .iter()
                .map(|it| it.eval(base_px, em_px, rem_px, vw, vh))
                .fold(f32::NEG_INFINITY, f32::max),
            CalcTerm::Clamp(lo, mid, hi) => {
                let lo_v = lo.eval(base_px, em_px, rem_px, vw, vh);
                let hi_v = hi.eval(base_px, em_px, rem_px, vw, vh);
                let mid_v = mid.eval(base_px, em_px, rem_px, vw, vh);
                mid_v.min(hi_v).max(lo_v)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    Block,
    Inline,
    InlineBlock,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
    Table,
    TableRow,
    TableCell,
    ListItem,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Position {
    Static,
    Relative,
    Absolute,
    Fixed,
    Sticky,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxSizing {
    ContentBox,
    BorderBox,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexDirection {
    Row,
    RowReverse,
    Column,
    ColumnReverse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexWrap {
    NoWrap,
    Wrap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JustifyContent {
    FlexStart,
    Center,
    FlexEnd,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignItems {
    Stretch,
    FlexStart,
    Center,
    FlexEnd,
    Baseline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextDecoration {
    None,
    Underline,
    LineThrough,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhiteSpace {
    Normal,
    NoWrap,
    Pre,
    PreWrap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overflow {
    Visible,
    Hidden,
    Scroll,
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Float {
    None,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clear {
    None,
    Left,
    Right,
    Both,
}

#[derive(Debug, Clone, PartialEq)]
pub enum GridTrack {
    Px(f32),
    Percent(f32),
    Fr(f32),
    Auto,
    MinMax(Box<GridTrack>, Box<GridTrack>),
}

#[derive(Debug, Clone)]
pub enum GridTemplate {
    None,
    Tracks(Vec<GridTrack>),
    AutoRepeat { auto_fit: bool, min: GridTrack, max: GridTrack },
}

#[derive(Debug, Clone)]
pub struct LinearGradient {
    pub angle_deg: f32,
    pub stops: Vec<(f32, CssColor)>,
}

#[derive(Debug, Clone)]
pub struct BoxShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: CssColor,
}

#[derive(Debug, Clone)]
pub struct ComputedStyle {
    pub display: Display,
    pub position: Position,
    pub float: Float,
    pub clear: Clear,
    pub box_sizing: BoxSizing,
    pub visibility_hidden: bool,
    pub sr_clip_hidden: bool,
    pub opacity: f32,
    pub z_index: Option<i32>,
    pub translate_x: Length,
    pub translate_y: Length,
    pub scale_zero: bool,

    pub width: Length,
    pub height: Length,
    pub min_width: Length,
    pub max_width: Length,
    pub min_height: Length,
    pub max_height: Length,

    pub top: Length,
    pub right: Length,
    pub bottom: Length,
    pub left: Length,

    pub margin: [Length; 4], // top, right, bottom, left
    pub padding: [Length; 4],
    pub border_width: [f32; 4],
    pub border_color: [CssColor; 4],
    pub border_radius: [Length; 4],

    pub color: CssColor,
    pub background_color: CssColor,
    pub background_gradient: Option<LinearGradient>,
    pub background_image: Option<String>,
    pub mask_image: Option<String>,
    pub box_shadow: Option<BoxShadow>,

    pub font_family: String,
    pub font_size: f32,
    pub font_weight: i32,
    pub font_italic: bool,
    pub line_height: Option<f32>,
    pub text_align: TextAlign,
    pub text_decoration: TextDecoration,
    pub white_space: WhiteSpace,

    pub overflow_x: Overflow,
    pub overflow_y: Overflow,
    pub cursor_pointer: bool,
    pub cursor_text: bool,
    pub pointer_events_none: bool,

    pub flex_direction: FlexDirection,
    pub flex_wrap: FlexWrap,
    pub justify_content: JustifyContent,
    pub align_items: AlignItems,
    pub align_self: Option<AlignItems>,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: Length,
    pub order: i32,

    pub row_gap: Length,
    pub column_gap: Length,
    pub grid_template_columns: GridTemplate,
    pub grid_template_rows: GridTemplate,
    pub grid_column_span: usize,
    pub grid_row_span: usize,

    pub list_disc: bool,
    pub vars: HashMap<String, String>,
}

impl Default for ComputedStyle {
    fn default() -> Self {
        Self {
            display: Display::Inline,
            position: Position::Static,
            float: Float::None,
            clear: Clear::None,
            box_sizing: BoxSizing::ContentBox,
            visibility_hidden: false,
            sr_clip_hidden: false,
            opacity: 1.0,
            z_index: None,
            translate_x: Length::Px(0.0),
            translate_y: Length::Px(0.0),
            scale_zero: false,
            width: Length::Auto,
            height: Length::Auto,
            min_width: Length::Px(0.0),
            max_width: Length::None,
            min_height: Length::Px(0.0),
            max_height: Length::None,
            top: Length::Auto,
            right: Length::Auto,
            bottom: Length::Auto,
            left: Length::Auto,
            margin: [Length::Px(0.0), Length::Px(0.0), Length::Px(0.0), Length::Px(0.0)],
            padding: [Length::Px(0.0), Length::Px(0.0), Length::Px(0.0), Length::Px(0.0)],
            border_width: [0.0; 4],
            border_color: [CssColor::BLACK; 4],
            border_radius: [Length::Px(0.0), Length::Px(0.0), Length::Px(0.0), Length::Px(0.0)],
            color: CssColor::BLACK,
            background_color: CssColor::TRANSPARENT,
            background_gradient: None,
            background_image: None,
            mask_image: None,
            box_shadow: None,
            font_family: "system-ui".to_string(),
            font_size: 16.0,
            font_weight: 400,
            font_italic: false,
            line_height: None,
            text_align: TextAlign::Left,
            text_decoration: TextDecoration::None,
            white_space: WhiteSpace::Normal,
            overflow_x: Overflow::Visible,
            overflow_y: Overflow::Visible,
            cursor_pointer: false,
            cursor_text: false,
            pointer_events_none: false,
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::NoWrap,
            justify_content: JustifyContent::FlexStart,
            align_items: AlignItems::Stretch,
            align_self: None,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Length::Auto,
            order: 0,
            row_gap: Length::Px(0.0),
            column_gap: Length::Px(0.0),
            grid_template_columns: GridTemplate::None,
            grid_template_rows: GridTemplate::None,
            grid_column_span: 1,
            grid_row_span: 1,
            list_disc: false,
            vars: HashMap::new(),
        }
    }
}

impl ComputedStyle {
    pub fn inherited_from(parent: &ComputedStyle) -> Self {
        Self {
            color: parent.color,
            font_family: parent.font_family.clone(),
            font_size: parent.font_size,
            font_weight: parent.font_weight,
            font_italic: parent.font_italic,
            line_height: parent.line_height,
            text_align: parent.text_align,
            text_decoration: parent.text_decoration,
            white_space: parent.white_space,
            visibility_hidden: parent.visibility_hidden,
            cursor_pointer: parent.cursor_pointer,
            cursor_text: parent.cursor_text,
            pointer_events_none: parent.pointer_events_none,
            list_disc: parent.list_disc,
            vars: parent.vars.clone(),
            ..Default::default()
        }
    }
}

// -----------------------------------------------------------------------------
// Stylesheet & Selector AST
// -----------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Declaration {
    pub name: String,
    pub value: String,
    pub important: bool,
}

#[derive(Debug, Clone)]
pub struct StyleRule {
    pub selectors: Vec<ComplexSelector>,
    pub declarations: Vec<Declaration>,
    pub media: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Stylesheet {
    pub rules: Vec<StyleRule>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Specificity(pub u16, pub u16, pub u16);

#[derive(Debug, Clone)]
pub struct ComplexSelector {
    pub parts: Vec<(Combinator, CompoundSelector)>,
    pub specificity: Specificity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Combinator {
    None,
    Descendant,
    Child,
    AdjacentSibling,
    GeneralSibling,
}

#[derive(Debug, Clone, Default)]
pub struct CompoundSelector {
    pub tag: Option<String>,
    pub universal: bool,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub attrs: Vec<AttrSelector>,
    pub pseudos: Vec<PseudoSelector>,
}

#[derive(Debug, Clone)]
pub struct AttrSelector {
    pub name: String,
    pub op: Option<AttrOp>,
    pub val: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttrOp {
    Exact,
    Includes,
    Dash,
    Prefix,
    Suffix,
    Substring,
}

#[derive(Debug, Clone)]
pub enum PseudoSelector {
    Root,
    Hover,
    Focus,
    Active,
    Link,
    Visited,
    Checked,
    Disabled,
    Enabled,
    FirstChild,
    LastChild,
    OnlyChild,
    Empty,
    NthChild(i32, i32),
    Not(Vec<ComplexSelector>),
    Is(Vec<ComplexSelector>),
    Where(Vec<ComplexSelector>),
}

// -----------------------------------------------------------------------------
// CSS Parser
// -----------------------------------------------------------------------------

pub fn parse_stylesheet(css: &str) -> Stylesheet {
    let clean = strip_css_comments(css);
    let mut rules = Vec::new();
    parse_rule_list(&clean, None, &mut rules);
    Stylesheet { rules }
}

pub fn parse_inline_declarations(style_attr: &str) -> Vec<Declaration> {
    parse_declarations(style_attr)
}

fn strip_css_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let bytes = css.as_bytes();
    let mut i = 0;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        if let Some(q) = quote {
            out.push(bytes[i] as char);
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                out.push(bytes[i + 1] as char);
                i += 2;
                continue;
            }
            if bytes[i] == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            quote = Some(bytes[i]);
            out.push(bytes[i] as char);
            i += 1;
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else {
            let ch = css[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn parse_rule_list(src: &str, media: Option<String>, out: &mut Vec<StyleRule>) {
    let bytes = src.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'@' {
            let at_start = i;
            let brace = find_matching_block_start(src, i);
            let semi = find_top_level_char(src, i, b';');
            match (brace, semi) {
                (Some(b), s) if s.is_none_or(|si| b < si) => {
                    let header = src[at_start..b].trim();
                    let block_end = find_matching_brace(src, b);
                    let inner = &src[b + 1..block_end];
                    let hl = header.to_ascii_lowercase();
                    if hl.starts_with("@media") {
                        let cond = header[6..].trim().to_string();
                        parse_rule_list(inner, match &media {
                            Some(outer) => Some(format!("{outer} and {cond}")),
                            None => Some(cond),
                        }, out);
                    } else if hl.starts_with("@layer") || hl.starts_with("@supports") {
                        parse_rule_list(inner, media.clone(), out);
                    }
                    i = block_end + 1;
                }
                (_, Some(si)) => {
                    i = si + 1;
                }
                _ => break,
            }
            continue;
        }

        let Some(b) = find_matching_block_start(src, i) else {
            break;
        };
        let sel_text = src[i..b].trim();
        let end = find_matching_brace(src, b);
        let body = &src[b + 1..end];
        i = end + 1;

        if sel_text.is_empty() {
            continue;
        }
        let selectors = parse_selector_list(sel_text);
        if selectors.is_empty() {
            continue;
        }
        let declarations = parse_declarations(body);
        if !declarations.is_empty() {
            out.push(StyleRule {
                selectors,
                declarations,
                media: media.clone(),
            });
        }
    }
}

fn find_matching_block_start(src: &str, from: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut i = from;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        if let Some(q) = quote {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == q {
                quote = None;
            }
        } else if bytes[i] == b'"' || bytes[i] == b'\'' {
            quote = Some(bytes[i]);
        } else if bytes[i] == b'{' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_top_level_char(src: &str, from: usize, target: u8) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut i = from;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        if let Some(q) = quote {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == q {
                quote = None;
            }
        } else if bytes[i] == b'"' || bytes[i] == b'\'' {
            quote = Some(bytes[i]);
        } else if bytes[i] == target {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_matching_brace(src: &str, open: usize) -> usize {
    let bytes = src.as_bytes();
    let mut depth = 0i32;
    let mut i = open;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        if let Some(q) = quote {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == q {
                quote = None;
            }
        } else if bytes[i] == b'"' || bytes[i] == b'\'' {
            quote = Some(bytes[i]);
        } else if bytes[i] == b'{' {
            depth += 1;
        } else if bytes[i] == b'}' {
            depth -= 1;
            if depth == 0 {
                return i;
            }
        }
        i += 1;
    }
    bytes.len()
}

fn parse_declarations(body: &str) -> Vec<Declaration> {
    let mut decls = Vec::new();
    for item in split_top_level(body, b';') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let Some((k, v)) = item.split_once(':') else {
            continue;
        };
        let name = k.trim();
        let name = if name.starts_with("--") {
            name.to_string()
        } else {
            name.to_ascii_lowercase()
        };
        let mut val = v.trim();
        let mut important = false;
        if let Some(stripped) = val.strip_suffix("!important") {
            important = true;
            val = stripped.trim();
        } else if val.to_ascii_lowercase().ends_with("!important") {
            important = true;
            val = val[..val.len() - 10].trim();
        }
        if !name.is_empty() && !val.is_empty() {
            decls.push(Declaration {
                name,
                value: val.to_string(),
                important,
            });
        }
    }
    decls
}

fn split_top_level(s: &str, sep: u8) -> Vec<&str> {
    let mut parts = Vec::new();
    let bytes = s.as_bytes();
    let mut start = 0usize;
    let mut paren = 0i32;
    let mut brack = 0i32;
    let mut quote: Option<u8> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(q) = quote {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == q {
                quote = None;
            }
        } else {
            match bytes[i] {
                b'"' | b'\'' => quote = Some(bytes[i]),
                b'(' => paren += 1,
                b')' => paren = (paren - 1).max(0),
                b'[' => brack += 1,
                b']' => brack = (brack - 1).max(0),
                c if c == sep && paren == 0 && brack == 0 => {
                    parts.push(&s[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
        i += 1;
    }
    parts.push(&s[start..]);
    parts
}

// -----------------------------------------------------------------------------
// Selector Parsing & Matching
// -----------------------------------------------------------------------------

pub fn parse_selector_list(input: &str) -> Vec<ComplexSelector> {
    split_top_level(input, b',')
        .into_iter()
        .filter_map(|s| parse_complex_selector(s.trim()))
        .collect()
}

fn parse_complex_selector(input: &str) -> Option<ComplexSelector> {
    if input.is_empty() {
        return None;
    }
    let bytes = input.as_bytes();
    let mut i = 0usize;
    let mut parts: Vec<(Combinator, CompoundSelector)> = Vec::new();
    let mut next_comb = Combinator::None;

    while i < bytes.len() {
        let mut had_ws = false;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            had_ws = true;
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'>' || bytes[i] == b'+' || bytes[i] == b'~' {
            next_comb = match bytes[i] {
                b'>' => Combinator::Child,
                b'+' => Combinator::AdjacentSibling,
                _ => Combinator::GeneralSibling,
            };
            i += 1;
            continue;
        }
        if had_ws && !parts.is_empty() && next_comb == Combinator::None {
            next_comb = Combinator::Descendant;
        }
        let (comp, ni) = parse_compound_selector(input, i)?;
        i = ni;
        parts.push((next_comb, comp));
        next_comb = Combinator::None;
    }

    if parts.is_empty() {
        return None;
    }
    let spec = compute_specificity(&parts);
    Some(ComplexSelector {
        parts,
        specificity: spec,
    })
}

fn parse_compound_selector(input: &str, start: usize) -> Option<(CompoundSelector, usize)> {
    let bytes = input.as_bytes();
    let mut i = start;
    let mut comp = CompoundSelector::default();
    let mut matched_any = false;

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() || b == b'>' || b == b'+' || b == b'~' {
            break;
        }
        matched_any = true;
        match b {
            b'*' => {
                comp.universal = true;
                i += 1;
            }
            b'#' => {
                i += 1;
                let s = i;
                while i < bytes.len() && is_ident_byte(bytes[i]) {
                    i += 1;
                }
                comp.id = Some(input[s..i].to_string());
            }
            b'.' => {
                i += 1;
                let s = i;
                while i < bytes.len() && is_ident_byte(bytes[i]) {
                    i += 1;
                }
                if i > s {
                    comp.classes.push(input[s..i].to_string());
                }
            }
            b'[' => {
                let close = find_top_level_char(input, i + 1, b']')?;
                if let Some(asel) = parse_attr_selector(&input[i + 1..close]) {
                    comp.attrs.push(asel);
                }
                i = close + 1;
            }
            b':' => {
                i += 1;
                let is_pseudo_el = i < bytes.len() && bytes[i] == b':';
                if is_pseudo_el {
                    i += 1;
                }
                let s = i;
                while i < bytes.len() && is_ident_byte(bytes[i]) {
                    i += 1;
                }
                let pname = input[s..i].to_ascii_lowercase();
                let arg = if i < bytes.len() && bytes[i] == b'(' {
                    let close = find_matching_paren(input, i)?;
                    let inner = input[i + 1..close].trim().to_string();
                    i = close + 1;
                    Some(inner)
                } else {
                    None
                };
                if is_pseudo_el {
                    return None;
                }
                match pname.as_str() {
                        "root" => comp.pseudos.push(PseudoSelector::Root),
                        "hover" => comp.pseudos.push(PseudoSelector::Hover),
                        "focus" | "focus-visible" | "focus-within" => comp.pseudos.push(PseudoSelector::Focus),
                        "active" => comp.pseudos.push(PseudoSelector::Active),
                        "link" | "any-link" => comp.pseudos.push(PseudoSelector::Link),
                        "visited" => comp.pseudos.push(PseudoSelector::Visited),
                        "checked" => comp.pseudos.push(PseudoSelector::Checked),
                        "disabled" => comp.pseudos.push(PseudoSelector::Disabled),
                        "enabled" => comp.pseudos.push(PseudoSelector::Enabled),
                        "first-child" | "first-of-type" => comp.pseudos.push(PseudoSelector::FirstChild),
                        "last-child" | "last-of-type" => comp.pseudos.push(PseudoSelector::LastChild),
                        "only-child" => comp.pseudos.push(PseudoSelector::OnlyChild),
                        "empty" => comp.pseudos.push(PseudoSelector::Empty),
                        "nth-child" | "nth-of-type" => {
                            if let Some((a, b)) = arg.as_deref().and_then(parse_nth_expr) {
                                comp.pseudos.push(PseudoSelector::NthChild(a, b));
                            }
                        }
                        "not" => {
                            if let Some(inner) = arg {
                                comp.pseudos.push(PseudoSelector::Not(parse_selector_list(&inner)));
                            }
                        }
                        "is" => {
                            if let Some(inner) = arg {
                                comp.pseudos.push(PseudoSelector::Is(parse_selector_list(&inner)));
                            }
                        }
                        "where" => {
                            if let Some(inner) = arg {
                                comp.pseudos.push(PseudoSelector::Where(parse_selector_list(&inner)));
                            }
                        }
                        _ => return None,
                }
            }
            _ if is_ident_byte(b) => {
                let s = i;
                while i < bytes.len() && is_ident_byte(bytes[i]) {
                    i += 1;
                }
                comp.tag = Some(input[s..i].to_ascii_lowercase());
            }
            _ => return None,
        }
    }

    if !matched_any {
        return None;
    }
    Some((comp, i))
}

fn find_matching_paren(src: &str, open: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut depth = 0i32;
    let mut i = open;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        if let Some(q) = quote {
            if bytes[i] == q {
                quote = None;
            }
        } else if bytes[i] == b'"' || bytes[i] == b'\'' {
            quote = Some(bytes[i]);
        } else if bytes[i] == b'(' {
            depth += 1;
        } else if bytes[i] == b')' {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn parse_attr_selector(s: &str) -> Option<AttrSelector> {
    let s = s.trim();
    for (pat, op) in [
        ("~=", AttrOp::Includes),
        ("|=", AttrOp::Dash),
        ("^=", AttrOp::Prefix),
        ("$=", AttrOp::Suffix),
        ("*=", AttrOp::Substring),
        ("=", AttrOp::Exact),
    ] {
        if let Some((k, v)) = s.split_once(pat) {
            let mut val_raw = v.trim();
            if val_raw.ends_with(" i") || val_raw.ends_with(" I") || val_raw.ends_with(" s") || val_raw.ends_with(" S") {
                val_raw = val_raw[..val_raw.len() - 2].trim();
            }
            let val = val_raw
                .trim_matches('"')
                .trim_matches('\'')
                .to_string();
            return Some(AttrSelector {
                name: k.trim().to_ascii_lowercase(),
                op: Some(op),
                val,
            });
        }
    }
    if s.is_empty() {
        None
    } else {
        Some(AttrSelector {
            name: s.to_ascii_lowercase(),
            op: None,
            val: String::new(),
        })
    }
}

fn parse_nth_expr(s: &str) -> Option<(i32, i32)> {
    let t = s.trim().to_ascii_lowercase().replace(' ', "");
    if t == "odd" {
        return Some((2, 1));
    }
    if t == "even" {
        return Some((2, 0));
    }
    if let Ok(b) = t.parse::<i32>() {
        return Some((0, b));
    }
    if let Some((a_part, b_part)) = t.split_once('n') {
        let a = match a_part {
            "" | "+" => 1,
            "-" => -1,
            other => other.parse::<i32>().ok()?,
        };
        let b = if b_part.is_empty() {
            0
        } else {
            b_part.parse::<i32>().ok()?
        };
        return Some((a, b));
    }
    None
}

fn compute_specificity(parts: &[(Combinator, CompoundSelector)]) -> Specificity {
    let (mut a, mut b, mut c) = (0u16, 0u16, 0u16);
    for (_, comp) in parts {
        if comp.id.is_some() {
            a += 1;
        }
        b += comp.classes.len() as u16;
        b += comp.attrs.len() as u16;
        for p in &comp.pseudos {
            match p {
                PseudoSelector::Where(_) => {}
                PseudoSelector::Not(list) | PseudoSelector::Is(list) => {
                    if let Some(max) = list.iter().map(|s| s.specificity).max() {
                        a += max.0;
                        b += max.1;
                        c += max.2;
                    }
                }
                _ => b += 1,
            }
        }
        if comp.tag.is_some() {
            c += 1;
        }
    }
    Specificity(a, b, c)
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

pub fn matches_selector_str(doc: &Document, node: NodeId, sel: &str) -> bool {
    let list = parse_selector_list(sel);
    list.iter().any(|s| matches_complex(doc, node, s))
}

pub fn matches_complex(doc: &Document, node: NodeId, sel: &ComplexSelector) -> bool {
    let Some((_, last)) = sel.parts.last() else {
        return false;
    };
    if !matches_compound(doc, node, last) {
        return false;
    }
    matches_complex_idx(doc, node, &sel.parts, sel.parts.len() - 1)
}

fn matches_complex_idx(
    doc: &Document,
    node: NodeId,
    parts: &[(Combinator, CompoundSelector)],
    idx: usize,
) -> bool {
    if idx == 0 {
        return true;
    }
    let comb = parts[idx].0;
    let prev_comp = &parts[idx - 1].1;
    match comb {
        Combinator::None => true,
        Combinator::Child => {
            let Some(p) = doc.get(node).parent else { return false };
            matches_compound(doc, p, prev_comp) && matches_complex_idx(doc, p, parts, idx - 1)
        }
        Combinator::Descendant => {
            let mut cur = doc.get(node).parent;
            while let Some(anc) = cur {
                if matches_compound(doc, anc, prev_comp) && matches_complex_idx(doc, anc, parts, idx - 1) {
                    return true;
                }
                cur = doc.get(anc).parent;
            }
            false
        }
        Combinator::AdjacentSibling => {
            let mut cur = doc.get(node).prev_sibling;
            while let Some(sib) = cur {
                if matches!(doc.get(sib).kind, NodeKind::Element(_)) {
                    return matches_compound(doc, sib, prev_comp)
                        && matches_complex_idx(doc, sib, parts, idx - 1);
                }
                cur = doc.get(sib).prev_sibling;
            }
            false
        }
        Combinator::GeneralSibling => {
            let mut cur = doc.get(node).prev_sibling;
            while let Some(sib) = cur {
                if matches!(doc.get(sib).kind, NodeKind::Element(_))
                    && matches_compound(doc, sib, prev_comp)
                    && matches_complex_idx(doc, sib, parts, idx - 1)
                {
                    return true;
                }
                cur = doc.get(sib).prev_sibling;
            }
            false
        }
    }
}

fn matches_compound(doc: &Document, node: NodeId, comp: &CompoundSelector) -> bool {
    let Some(el) = doc.element(node) else {
        return false;
    };
    if let Some(tag) = &comp.tag {
        if &el.tag != tag {
            return false;
        }
    }
    if let Some(id) = &comp.id {
        if el.id.as_deref() != Some(id.as_str()) {
            return false;
        }
    }
    for cls in &comp.classes {
        if !el.has_class(cls) {
            return false;
        }
    }
    for attr in &comp.attrs {
        if !matches_attr(el, attr) {
            return false;
        }
    }
    for p in &comp.pseudos {
        if !matches_pseudo(doc, node, el, p) {
            return false;
        }
    }
    true
}

fn matches_attr(el: &ElementData, a: &AttrSelector) -> bool {
    let Some(actual) = el.get_attr(&a.name) else {
        return false;
    };
    let Some(op) = a.op else {
        return true;
    };
    match op {
        AttrOp::Exact => actual == a.val,
        AttrOp::Includes => actual.split_whitespace().any(|w| w == a.val),
        AttrOp::Dash => actual == a.val || actual.starts_with(&format!("{}-", a.val)),
        AttrOp::Prefix => !a.val.is_empty() && actual.starts_with(&a.val),
        AttrOp::Suffix => !a.val.is_empty() && actual.ends_with(&a.val),
        AttrOp::Substring => !a.val.is_empty() && actual.contains(&a.val),
    }
}

fn matches_pseudo(doc: &Document, node: NodeId, el: &ElementData, p: &PseudoSelector) -> bool {
    match p {
        PseudoSelector::Root => el.tag == "html",
        PseudoSelector::Hover => is_self_or_descendant_of(doc, doc.hovered, node),
        PseudoSelector::Focus => doc.focused == Some(node),
        PseudoSelector::Active => is_self_or_descendant_of(doc, doc.active, node),
        PseudoSelector::Link => el.tag == "a" && el.get_attr("href").is_some(),
        PseudoSelector::Visited => false,
        PseudoSelector::Checked => doc.is_checked(node),
        PseudoSelector::Disabled => el.get_attr("disabled").is_some(),
        PseudoSelector::Enabled => el.get_attr("disabled").is_none(),
        PseudoSelector::FirstChild => element_index(doc, node).0 == 1,
        PseudoSelector::LastChild => {
            let (idx, total) = element_index(doc, node);
            idx > 0 && idx == total
        }
        PseudoSelector::OnlyChild => {
            let (idx, total) = element_index(doc, node);
            idx == 1 && total == 1
        }
        PseudoSelector::Empty => doc.children(node).is_empty(),
        PseudoSelector::NthChild(a, b) => {
            let (idx, _) = element_index(doc, node);
            if *a == 0 {
                idx == *b
            } else {
                let diff = idx - *b;
                diff % *a == 0 && diff / *a >= 0
            }
        }
        PseudoSelector::Not(list) => !list.iter().any(|s| matches_complex(doc, node, s)),
        PseudoSelector::Is(list) | PseudoSelector::Where(list) => {
            list.iter().any(|s| matches_complex(doc, node, s))
        }
    }
}

fn is_self_or_descendant_of(doc: &Document, leaf: Option<NodeId>, target: NodeId) -> bool {
    let mut cur = leaf;
    while let Some(id) = cur {
        if id == target {
            return true;
        }
        cur = doc.get(id).parent;
    }
    false
}

fn element_index(doc: &Document, node: NodeId) -> (i32, i32) {
    let Some(parent) = doc.get(node).parent else {
        return (0, 0);
    };
    let mut idx = 0i32;
    let mut total = 0i32;
    for ch in doc.children(parent) {
        if matches!(doc.get(ch).kind, NodeKind::Element(_)) {
            total += 1;
            if ch == node {
                idx = total;
            }
        }
    }
    (idx, total)
}

// -----------------------------------------------------------------------------
// Cascade & Property Resolution
// -----------------------------------------------------------------------------

pub fn compute_styles(
    doc: &Document,
    ua_sheet: &Stylesheet,
    author_sheets: &[Stylesheet],
    vw: f32,
    vh: f32,
    dark_mode: bool,
) -> Vec<ComputedStyle> {
    let n = doc.nodes.len();
    let mut styles = vec![ComputedStyle::default(); n];
    let mut root_font_size = 16.0f32;

    if let Some(root_el) = doc.document_element() {
        apply_node_cascade(
            doc,
            root_el,
            None,
            ua_sheet,
            author_sheets,
            vw,
            vh,
            dark_mode,
            16.0,
            &mut styles,
        );
        root_font_size = styles[root_el.0].font_size;
    }

    let mut stack: Vec<(NodeId, Option<NodeId>)> = Vec::new();
    for c in doc.children(doc.root).into_iter().rev() {
        stack.push((c, None));
    }
    while let Some((id, parent)) = stack.pop() {
        let already_root = doc.document_element() == Some(id);
        if !already_root {
            apply_node_cascade(
                doc,
                id,
                parent,
                ua_sheet,
                author_sheets,
                vw,
                vh,
                dark_mode,
                root_font_size,
                &mut styles,
            );
        }
        let children = doc.children(id);
        for c in children.into_iter().rev() {
            stack.push((c, Some(id)));
        }
    }
    styles
}

#[allow(clippy::too_many_arguments)]
fn apply_node_cascade(
    doc: &Document,
    id: NodeId,
    parent: Option<NodeId>,
    ua_sheet: &Stylesheet,
    author_sheets: &[Stylesheet],
    vw: f32,
    vh: f32,
    dark_mode: bool,
    rem_px: f32,
    styles: &mut [ComputedStyle],
) {
    let base = match parent {
        Some(p) => ComputedStyle::inherited_from(&styles[p.0]),
        None => ComputedStyle::default(),
    };
    let mut st = base;

    let NodeKind::Element(ref el) = doc.get(id).kind else {
        styles[id.0] = st;
        return;
    };

    // Collect matched declarations with (important, origin, specificity, order)
    let mut matched: Vec<((bool, u8, Specificity, usize), &Declaration)> = Vec::new();
    let mut order = 0usize;

    for rule in &ua_sheet.rules {
        if !media_matches(rule.media.as_deref(), vw, dark_mode) {
            continue;
        }
        if let Some(best) = rule
            .selectors
            .iter()
            .filter(|s| matches_complex(doc, id, s))
            .map(|s| s.specificity)
            .max()
        {
            for d in &rule.declarations {
                order += 1;
                matched.push(((d.important, 0, best, order), d));
            }
        }
    }

    for sheet in author_sheets {
        for rule in &sheet.rules {
            if !media_matches(rule.media.as_deref(), vw, dark_mode) {
                continue;
            }
            if let Some(best) = rule
                .selectors
                .iter()
                .filter(|s| matches_complex(doc, id, s))
                .map(|s| s.specificity)
                .max()
            {
                for d in &rule.declarations {
                    order += 1;
                    matched.push(((d.important, 1, best, order), d));
                }
            }
        }
    }

    let inline_decls = el
        .get_attr("style")
        .map(parse_inline_declarations)
        .unwrap_or_default();
    for d in &inline_decls {
        order += 1;
        matched.push(((d.important, 2, Specificity(u16::MAX, 0, 0), order), d));
    }

    matched.sort_by(|a, b| a.0.cmp(&b.0));

    // Apply custom properties first so `var(--foo)` sees final values.
    for (_, decl) in &matched {
        if decl.name.starts_with("--") {
            st.vars.insert(decl.name.clone(), decl.value.clone());
        }
    }

    // Apply font-size / font shorthand first so `em` in other properties uses this element's font-size.
    let parent_fs = parent.map(|p| styles[p.0].font_size).unwrap_or(16.0);
    for (_, decl) in &matched {
        if decl.name == "font-size" {
            let val = resolve_vars(&decl.value, &st.vars, 0);
            if let Some(fs) = parse_font_size(&val, parent_fs, rem_px, vw, vh) {
                st.font_size = fs;
            }
        } else if decl.name == "font" {
            let val = resolve_vars(&decl.value, &st.vars, 0);
            apply_font_shorthand(&mut st, &val, parent_fs, rem_px, vw, vh);
        }
    }

    let mut has_explicit_color = false;
    let mut color_scheme_allows_dark = false;
    let mut has_mask_image = false;
    for (key, decl) in &matched {
        if decl.name.starts_with("--") || decl.name == "font-size" || decl.name == "font" {
            continue;
        }
        if decl.name == "color" && key.1 >= 1 {
            has_explicit_color = true;
        }
        if decl.name == "color-scheme" && decl.value.to_ascii_lowercase().contains("dark") {
            color_scheme_allows_dark = true;
        }
        let val = resolve_vars(&decl.value, &st.vars, 0);
        if decl.name == "mask-image" || decl.name == "-webkit-mask-image" {
            let vl = val.to_ascii_lowercase();
            has_mask_image = !vl.contains("none") && vl.contains("url(");
        }
        apply_declaration(&mut st, &decl.name, &val, rem_px, vw, vh, dark_mode);
    }
    if has_mask_image {
        st.background_color = CssColor::TRANSPARENT;
    }

    // Prevent invisible white-on-white or dark-on-dark text on root/body when dark color-scheme
    // or page background overrides Canvas without an explicit text color.
    if (el.tag == "html" || el.tag == "body") && !has_explicit_color {
        if dark_mode && color_scheme_allows_dark && el.tag == "html" {
            st.color = CssColor::rgba(242, 242, 242, 255);
        } else if st.background_color.a > 200 {
            let bg_lum = (0.299 * st.background_color.r as f32
                + 0.587 * st.background_color.g as f32
                + 0.114 * st.background_color.b as f32)
                / 255.0;
            let fg_lum = (0.299 * st.color.r as f32
                + 0.587 * st.color.g as f32
                + 0.114 * st.color.b as f32)
                / 255.0;
            if bg_lum > 0.6 && fg_lum > 0.55 {
                st.color = CssColor::rgba(30, 30, 30, 255);
            } else if bg_lum < 0.35 && fg_lum < 0.45 {
                st.color = CssColor::rgba(242, 242, 242, 255);
            }
        }
    }

    // HTML presentational attributes fallback (width/height/bgcolor/align)
    if let Some(w) = el.get_attr("width") {
        if st.width == Length::Auto {
            if let Some(l) = parse_length_or_num(w) {
                st.width = l;
            }
        }
    }
    if let Some(h) = el.get_attr("height") {
        if st.height == Length::Auto {
            if let Some(l) = parse_length_or_num(h) {
                st.height = l;
            }
        }
    }

    styles[id.0] = st;
}

fn media_matches(media: Option<&str>, vw: f32, dark_mode: bool) -> bool {
    let Some(m) = media else { return true };
    m.split(',').any(|q| single_media_matches(q.trim(), vw, dark_mode))
}

fn single_media_matches(q: &str, vw: f32, dark_mode: bool) -> bool {
    let lower = q.to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }
    if lower.contains("print") && !lower.contains("screen") && !lower.contains("all") && !lower.contains("not print") {
        return false;
    }
    if lower.contains("prefers-color-scheme: dark") || lower.contains("prefers-color-scheme:dark") {
        if !dark_mode {
            return false;
        }
    }
    if lower.contains("prefers-color-scheme: light") || lower.contains("prefers-color-scheme:light") {
        if dark_mode {
            return false;
        }
    }
    if lower.contains("forced-colors: active")
        || lower.contains("forced-colors:active")
        || lower.contains("inverted-colors: inverted")
        || lower.contains("inverted-colors:inverted")
        || lower.contains("hover: none")
        || lower.contains("hover:none")
        || lower.contains("pointer: coarse")
        || lower.contains("pointer:coarse")
    {
        return false;
    }
    if let Some(min_w) = extract_media_width(&lower, "min-width:") {
        if vw < min_w {
            return false;
        }
    }
    if let Some(max_w) = extract_media_width(&lower, "max-width:") {
        if vw > max_w {
            return false;
        }
    }
    true
}

fn extract_media_width(lower: &str, key: &str) -> Option<f32> {
    let idx = lower.find(key)?;
    let rest = lower[idx + key.len()..].trim_start();
    // Read until balanced closing ')' of `(min-width: ...)`
    let mut depth = 0i32;
    let mut end = rest.len();
    for (i, ch) in rest.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                if depth == 0 {
                    end = i;
                    break;
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    let expr = rest[..end].trim();
    parse_length(expr)?.resolve(0.0, 16.0, 16.0, 0.0, 0.0)
}

fn resolve_vars(input: &str, vars: &HashMap<String, String>, depth: u8) -> String {
    if !input.contains("var(") || depth > 8 {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < input.len() {
        if input[i..].starts_with("var(") {
            if let Some(close) = find_matching_paren(input, i + 3) {
                let inner = &input[i + 4..close];
                let mut parts = inner.splitn(2, ',');
                let name = parts.next().unwrap_or("").trim();
                let fallback = parts.next().map(|s| s.trim());
                if let Some(val) = vars.get(name) {
                    out.push_str(&resolve_vars(val, vars, depth + 1));
                } else if let Some(fb) = fallback {
                    out.push_str(&resolve_vars(fb, vars, depth + 1));
                }
                i = close + 1;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn apply_font_shorthand(st: &mut ComputedStyle, val: &str, parent_fs: f32, rem_px: f32, vw: f32, vh: f32) {
    let tokens = split_whitespace_parens(val);
    let mut found_size = false;
    let mut fam_parts = Vec::new();
    for tok in tokens {
        if !found_size {
            let tl = tok.to_ascii_lowercase();
            if tl == "italic" || tl == "oblique" {
                st.font_italic = true;
                continue;
            }
            if tl == "bold" || tl == "bolder" {
                st.font_weight = 700;
                continue;
            }
            if let Ok(w) = tl.parse::<i32>() {
                if (100..=1000).contains(&w) {
                    st.font_weight = w;
                    continue;
                }
            }
            if let Some((sz_s, lh_s)) = tok.split_once('/') {
                if let Some(fs) = parse_font_size(sz_s, parent_fs, rem_px, vw, vh) {
                    st.font_size = fs;
                    found_size = true;
                    if let Ok(mult) = lh_s.trim().parse::<f32>() {
                        st.line_height = Some(fs * mult);
                    } else if let Some(lh) = parse_px_only(lh_s.trim()) {
                        st.line_height = Some(lh);
                    }
                    continue;
                }
            } else if let Some(fs) = parse_font_size(tok, parent_fs, rem_px, vw, vh) {
                st.font_size = fs;
                found_size = true;
                continue;
            }
        } else {
            fam_parts.push(tok);
        }
    }
    if !fam_parts.is_empty() {
        let joined = fam_parts.join(" ");
        let fam = joined.split(',').next().unwrap_or("system-ui").trim().trim_matches('"').trim_matches('\'');
        if !fam.is_empty() {
            st.font_family = fam.to_string();
        }
    }
}

fn apply_declaration(st: &mut ComputedStyle, name: &str, val: &str, _rem_px: f32, _vw: f32, _vh: f32, dark_mode: bool) {
    let v = val.trim();
    match name {
        "display" => {
            st.display = match v.to_ascii_lowercase().as_str() {
                "none" => Display::None,
                "block" | "flow-root" | "-webkit-box" => Display::Block,
                "inline" => Display::Inline,
                "inline-block" | "-webkit-inline-box" => Display::InlineBlock,
                "flex" => Display::Flex,
                "inline-flex" => Display::InlineFlex,
                "grid" => Display::Grid,
                "inline-grid" => Display::InlineGrid,
                "table" | "inline-table" => Display::Table,
                "table-row" => Display::TableRow,
                "table-cell" => Display::TableCell,
                "list-item" => Display::ListItem,
                _ => st.display,
            };
        }
        "float" => {
            st.float = match v.to_ascii_lowercase().as_str() {
                "left" | "inline-start" => Float::Left,
                "right" | "inline-end" => Float::Right,
                "none" => Float::None,
                _ => st.float,
            };
        }
        "clear" => {
            st.clear = match v.to_ascii_lowercase().as_str() {
                "left" | "inline-start" => Clear::Left,
                "right" | "inline-end" => Clear::Right,
                "both" => Clear::Both,
                "none" => Clear::None,
                _ => st.clear,
            };
        }
        "clip" => {
            let low: String = v.to_ascii_lowercase().chars().filter(|c| !c.is_ascii_whitespace()).collect();
            if low.contains("rect(0,0,0,0)")
                || low.contains("rect(0px,0px,0px,0px)")
                || low.contains("rect(1px,1px,1px,1px)")
                || low.contains("rect(1,1,1,1)")
                || low.contains("rect(0000)")
                || low.contains("rect(0px0px0px0px)")
                || low.contains("rect(1111)")
                || low.contains("rect(1px1px1px1px)")
            {
                st.sr_clip_hidden = true;
            }
        }
        "clip-path" => {
            let low = v.to_ascii_lowercase().replace(' ', "");
            if low.contains("inset(50%)") || low.contains("inset(100%)") {
                st.sr_clip_hidden = true;
            }
        }
        "transform" => {
            let low = v.to_ascii_lowercase();
            st.translate_x = Length::Px(0.0);
            st.translate_y = Length::Px(0.0);
            st.scale_zero = false;
            if low != "none" {
                let mut pos = 0usize;
                while pos < low.len() {
                    if let Some(open) = low[pos..].find('(').map(|o| pos + o) {
                        let fname = low[pos..open].trim().split_whitespace().last().unwrap_or("");
                        let Some(close) = find_matching_paren(&low, open) else {
                            break;
                        };
                        let inner = &low[open + 1..close];
                        let args = split_top_level(inner, b',');
                        match fname {
                            "translatex" => {
                                if let Some(l) = args.first().and_then(|s| parse_length(s)) {
                                    st.translate_x = l;
                                }
                            }
                            "translatey" => {
                                if let Some(l) = args.first().and_then(|s| parse_length(s)) {
                                    st.translate_y = l;
                                }
                            }
                            "translate" | "translate3d" => {
                                if let Some(lx) = args.first().and_then(|s| parse_length(s)) {
                                    st.translate_x = lx;
                                }
                                if let Some(ly) = args.get(1).and_then(|s| parse_length(s)) {
                                    st.translate_y = ly;
                                }
                            }
                            "scale" | "scalex" | "scaley" | "scale3d" => {
                                let is_zero = !args.is_empty()
                                    && args.iter().take(2).any(|a| a.trim().parse::<f32>().ok().is_some_and(|n| n.abs() <= 0.0001));
                                if is_zero {
                                    st.scale_zero = true;
                                }
                            }
                            _ => {}
                        }
                        pos = close + 1;
                    } else {
                        break;
                    }
                }
            }
        }
        "position" => {
            st.position = match v.to_ascii_lowercase().as_str() {
                "static" => Position::Static,
                "relative" => Position::Relative,
                "absolute" => Position::Absolute,
                "fixed" => Position::Fixed,
                "sticky" => Position::Sticky,
                _ => st.position,
            };
        }
        "box-sizing" => {
            st.box_sizing = if v.eq_ignore_ascii_case("border-box") {
                BoxSizing::BorderBox
            } else {
                BoxSizing::ContentBox
            };
        }
        "visibility" => st.visibility_hidden = v.eq_ignore_ascii_case("hidden"),
        "content-visibility" => {
            if v.eq_ignore_ascii_case("hidden") {
                st.sr_clip_hidden = true;
            } else if v.eq_ignore_ascii_case("visible") || v.eq_ignore_ascii_case("auto") {
                st.sr_clip_hidden = false;
            }
        }
        "opacity" => {
            if let Ok(o) = v.parse::<f32>() {
                st.opacity = o.clamp(0.0, 1.0);
            }
        }
        "z-index" => {
            if v.eq_ignore_ascii_case("auto") {
                st.z_index = None;
            } else if let Ok(z) = v.parse::<i32>() {
                st.z_index = Some(z);
            }
        }
        "width" | "inline-size" => if let Some(l) = parse_length(v) { st.width = l; },
        "height" | "block-size" => if let Some(l) = parse_length(v) { st.height = l; },
        "min-width" | "min-inline-size" => if let Some(l) = parse_length(v) { st.min_width = l; },
        "max-width" | "max-inline-size" => if let Some(l) = parse_length(v) { st.max_width = l; },
        "min-height" | "min-block-size" => if let Some(l) = parse_length(v) { st.min_height = l; },
        "max-height" | "max-block-size" => if let Some(l) = parse_length(v) { st.max_height = l; },
        "top" => if let Some(l) = parse_length(v) { st.top = l; },
        "right" => if let Some(l) = parse_length(v) { st.right = l; },
        "bottom" => if let Some(l) = parse_length(v) { st.bottom = l; },
        "left" => if let Some(l) = parse_length(v) { st.left = l; },
        "inset" => {
            if let Some(q) = parse_four_lengths(v) {
                st.top = q[0].clone();
                st.right = q[1].clone();
                st.bottom = q[2].clone();
                st.left = q[3].clone();
            }
        }
        "margin" => if let Some(q) = parse_four_lengths(v) { st.margin = q; },
        "margin-top" | "margin-block-start" => if let Some(l) = parse_length(v) { st.margin[0] = l; },
        "margin-right" | "margin-inline-end" => if let Some(l) = parse_length(v) { st.margin[1] = l; },
        "margin-bottom" | "margin-block-end" => if let Some(l) = parse_length(v) { st.margin[2] = l; },
        "margin-left" | "margin-inline-start" => if let Some(l) = parse_length(v) { st.margin[3] = l; },
        "margin-inline" => if let Some(q) = parse_four_lengths(v) { st.margin[3] = q[0].clone(); st.margin[1] = q[1].clone(); },
        "margin-block" => if let Some(q) = parse_four_lengths(v) { st.margin[0] = q[0].clone(); st.margin[2] = q[1].clone(); },
        "padding" => if let Some(q) = parse_four_lengths(v) { st.padding = q; },
        "padding-top" | "padding-block-start" => if let Some(l) = parse_length(v) { st.padding[0] = l; },
        "padding-right" | "padding-inline-end" => if let Some(l) = parse_length(v) { st.padding[1] = l; },
        "padding-bottom" | "padding-block-end" => if let Some(l) = parse_length(v) { st.padding[2] = l; },
        "padding-left" | "padding-inline-start" => if let Some(l) = parse_length(v) { st.padding[3] = l; },
        "padding-inline" => if let Some(q) = parse_four_lengths(v) { st.padding[3] = q[0].clone(); st.padding[1] = q[1].clone(); },
        "padding-block" => if let Some(q) = parse_four_lengths(v) { st.padding[0] = q[0].clone(); st.padding[2] = q[1].clone(); },
        "border" => {
            let (bw, bc) = parse_border_shorthand(v, st.color, dark_mode);
            st.border_width = [bw; 4];
            st.border_color = [bc; 4];
        }
        "border-top" => { let (bw, bc) = parse_border_shorthand(v, st.color, dark_mode); st.border_width[0] = bw; st.border_color[0] = bc; }
        "border-right" => { let (bw, bc) = parse_border_shorthand(v, st.color, dark_mode); st.border_width[1] = bw; st.border_color[1] = bc; }
        "border-bottom" => { let (bw, bc) = parse_border_shorthand(v, st.color, dark_mode); st.border_width[2] = bw; st.border_color[2] = bc; }
        "border-left" => { let (bw, bc) = parse_border_shorthand(v, st.color, dark_mode); st.border_width[3] = bw; st.border_color[3] = bc; }
        "border-width" => if let Some(bw) = parse_px_only(v) { st.border_width = [bw; 4]; },
        "border-top-width" => if let Some(bw) = parse_px_only(v) { st.border_width[0] = bw; },
        "border-right-width" => if let Some(bw) = parse_px_only(v) { st.border_width[1] = bw; },
        "border-bottom-width" => if let Some(bw) = parse_px_only(v) { st.border_width[2] = bw; },
        "border-left-width" => if let Some(bw) = parse_px_only(v) { st.border_width[3] = bw; },
        "border-color" => if let Some(c) = parse_color_mode(v, st.color, dark_mode) { st.border_color = [c; 4]; },
        "border-top-color" => if let Some(c) = parse_color_mode(v, st.color, dark_mode) { st.border_color[0] = c; },
        "border-right-color" => if let Some(c) = parse_color_mode(v, st.color, dark_mode) { st.border_color[1] = c; },
        "border-bottom-color" => if let Some(c) = parse_color_mode(v, st.color, dark_mode) { st.border_color[2] = c; },
        "border-left-color" => if let Some(c) = parse_color_mode(v, st.color, dark_mode) { st.border_color[3] = c; },
        "border-style" => if v.eq_ignore_ascii_case("none") || v.eq_ignore_ascii_case("hidden") { st.border_width = [0.0; 4]; },
        "border-radius" => if let Some(q) = parse_four_lengths(v) { st.border_radius = q; },
        "border-top-left-radius" => if let Some(l) = parse_length(v) { st.border_radius[0] = l; },
        "border-top-right-radius" => if let Some(l) = parse_length(v) { st.border_radius[1] = l; },
        "border-bottom-right-radius" => if let Some(l) = parse_length(v) { st.border_radius[2] = l; },
        "border-bottom-left-radius" => if let Some(l) = parse_length(v) { st.border_radius[3] = l; },
        "color" => if let Some(c) = parse_color_mode(v, st.color, dark_mode) { st.color = c; },
        "background-color" => if let Some(c) = parse_color_mode(v, st.color, dark_mode) { st.background_color = c; },
        "background-image" => {
            if let Some(grad) = parse_linear_gradient(v, st.color) {
                st.background_gradient = Some(grad);
                st.background_image = None;
            } else if v.eq_ignore_ascii_case("none") {
                st.background_gradient = None;
                st.background_image = None;
            } else if let Some(url) = parse_css_url(v) {
                st.background_image = Some(url);
                st.background_gradient = None;
            }
        }
        "background" => {
            if v.eq_ignore_ascii_case("none") {
                st.background_color = CssColor::TRANSPARENT;
                st.background_gradient = None;
                st.background_image = None;
            } else {
                if let Some(grad) = parse_linear_gradient(v, st.color) {
                    st.background_gradient = Some(grad);
                    st.background_image = None;
                } else if let Some(url) = parse_css_url(v) {
                    st.background_image = Some(url);
                    st.background_gradient = None;
                } else {
                    st.background_gradient = None;
                    st.background_image = None;
                }
                if let Some(c) = parse_color_mode(v, st.color, dark_mode) {
                    st.background_color = c;
                } else {
                    for tok in split_whitespace_parens(v) {
                        if let Some(c) = parse_color_mode(tok, st.color, dark_mode) {
                            st.background_color = c;
                            break;
                        }
                    }
                }
            }
        }
        "mask" | "-webkit-mask" | "mask-image" | "-webkit-mask-image" => {
            if v.eq_ignore_ascii_case("none") {
                st.mask_image = None;
            } else if let Some(url) = parse_css_url(v) {
                st.mask_image = Some(url);
            }
        }
        "box-shadow" => {
            if v.eq_ignore_ascii_case("none") {
                st.box_shadow = None;
            } else if let Some(bs) = parse_box_shadow(v, st.color) {
                st.box_shadow = Some(bs);
            }
        }
        "font-family" => {
            let fam = v.split(',').next().unwrap_or("system-ui").trim().trim_matches('"').trim_matches('\'');
            if !fam.is_empty() {
                st.font_family = fam.to_string();
            }
        }
        "font-weight" => {
            st.font_weight = match v.to_ascii_lowercase().as_str() {
                "normal" => 400,
                "bold" => 700,
                "lighter" => 300,
                "bolder" => 700,
                other => other.parse::<i32>().unwrap_or(st.font_weight),
            };
        }
        "font-style" => st.font_italic = v.eq_ignore_ascii_case("italic") || v.eq_ignore_ascii_case("oblique"),
        "line-height" => {
            if v.eq_ignore_ascii_case("normal") {
                st.line_height = None;
            } else if let Ok(mult) = v.parse::<f32>() {
                st.line_height = Some(st.font_size * mult);
            } else if let Some(px) = parse_px_only(v) {
                st.line_height = Some(px);
            }
        }
        "text-align" => {
            st.text_align = match v.to_ascii_lowercase().as_str() {
                "center" => TextAlign::Center,
                "right" | "end" => TextAlign::Right,
                "justify" => TextAlign::Justify,
                _ => TextAlign::Left,
            };
        }
        "text-decoration" | "text-decoration-line" => {
            let low = v.to_ascii_lowercase();
            if low.contains("underline") {
                st.text_decoration = TextDecoration::Underline;
            } else if low.contains("line-through") {
                st.text_decoration = TextDecoration::LineThrough;
            } else if low.contains("none") {
                st.text_decoration = TextDecoration::None;
            }
        }
        "white-space" => {
            st.white_space = match v.to_ascii_lowercase().as_str() {
                "nowrap" => WhiteSpace::NoWrap,
                "pre" => WhiteSpace::Pre,
                "pre-wrap" => WhiteSpace::PreWrap,
                _ => WhiteSpace::Normal,
            };
        }
        "overflow" => {
            let pts: Vec<&str> = v.split_whitespace().collect();
            if pts.len() >= 2 {
                st.overflow_x = parse_overflow(pts[0]);
                st.overflow_y = parse_overflow(pts[1]);
            } else {
                let o = parse_overflow(v);
                st.overflow_x = o;
                st.overflow_y = o;
            }
        }
        "overflow-x" => st.overflow_x = parse_overflow(v),
        "overflow-y" => st.overflow_y = parse_overflow(v),
        "cursor" => {
            st.cursor_pointer = v.eq_ignore_ascii_case("pointer");
            st.cursor_text = v.eq_ignore_ascii_case("text");
        }
        "pointer-events" => {
            if v.eq_ignore_ascii_case("none") {
                st.pointer_events_none = true;
            } else if v.eq_ignore_ascii_case("auto") {
                st.pointer_events_none = false;
            }
        }
        "flex-direction" => {
            st.flex_direction = match v.to_ascii_lowercase().as_str() {
                "row-reverse" => FlexDirection::RowReverse,
                "column" => FlexDirection::Column,
                "column-reverse" => FlexDirection::ColumnReverse,
                _ => FlexDirection::Row,
            };
        }
        "flex-wrap" => {
            st.flex_wrap = if v.eq_ignore_ascii_case("wrap") {
                FlexWrap::Wrap
            } else {
                FlexWrap::NoWrap
            };
        }
        "flex-flow" => {
            for tok in v.split_whitespace() {
                apply_declaration(st, "flex-direction", tok, _rem_px, _vw, _vh, dark_mode);
                apply_declaration(st, "flex-wrap", tok, _rem_px, _vw, _vh, dark_mode);
            }
        }
        "justify-content" => {
            st.justify_content = match v.to_ascii_lowercase().as_str() {
                "center" => JustifyContent::Center,
                "flex-end" | "end" | "right" => JustifyContent::FlexEnd,
                "space-between" => JustifyContent::SpaceBetween,
                "space-around" => JustifyContent::SpaceAround,
                "space-evenly" => JustifyContent::SpaceEvenly,
                _ => JustifyContent::FlexStart,
            };
        }
        "align-items" => st.align_items = parse_align(v),
        "align-self" => {
            st.align_self = if v.eq_ignore_ascii_case("auto") {
                None
            } else {
                Some(parse_align(v))
            };
        }
        "flex-grow" => if let Ok(g) = v.parse::<f32>() { st.flex_grow = g.max(0.0); },
        "flex-shrink" => if let Ok(s) = v.parse::<f32>() { st.flex_shrink = s.max(0.0); },
        "flex-basis" => if let Some(l) = parse_length(v) { st.flex_basis = l; },
        "flex" => {
            let parts: Vec<&str> = v.split_whitespace().collect();
            if parts.len() == 1 {
                if parts[0].eq_ignore_ascii_case("none") {
                    st.flex_grow = 0.0;
                    st.flex_shrink = 0.0;
                } else if parts[0].eq_ignore_ascii_case("auto") {
                    st.flex_grow = 1.0;
                    st.flex_shrink = 1.0;
                    st.flex_basis = Length::Auto;
                } else if let Ok(n) = parts[0].parse::<f32>() {
                    st.flex_grow = n;
                    st.flex_shrink = 1.0;
                    st.flex_basis = Length::Px(0.0);
                } else if let Some(l) = parse_length(parts[0]) {
                    st.flex_basis = l;
                }
            } else if parts.len() >= 2 {
                if let Ok(g) = parts[0].parse::<f32>() {
                    st.flex_grow = g;
                }
                if let Ok(s) = parts[1].parse::<f32>() {
                    st.flex_shrink = s;
                }
                if parts.len() >= 3 {
                    if let Some(l) = parse_length(parts[2]) {
                        st.flex_basis = l;
                    }
                }
            }
        }
        "order" => if let Ok(o) = v.parse::<i32>() { st.order = o; },
        "gap" => {
            let pts: Vec<&str> = v.split_whitespace().collect();
            if pts.len() == 1 {
                if let Some(l) = parse_length(pts[0]) {
                    st.row_gap = l.clone();
                    st.column_gap = l;
                }
            } else if pts.len() >= 2 {
                if let Some(r) = parse_length(pts[0]) { st.row_gap = r; }
                if let Some(c) = parse_length(pts[1]) { st.column_gap = c; }
            }
        }
        "row-gap" => if let Some(l) = parse_length(v) { st.row_gap = l; },
        "column-gap" => if let Some(l) = parse_length(v) { st.column_gap = l; },
        "grid-template" => {
            if let Some((rows_s, cols_s)) = v.split_once('/') {
                st.grid_template_rows = parse_grid_template(rows_s);
                st.grid_template_columns = parse_grid_template(cols_s);
            }
        }
        "grid-template-columns" => st.grid_template_columns = parse_grid_template(v),
        "grid-template-rows" => st.grid_template_rows = parse_grid_template(v),
        "grid-column" => {
            if let Some(span) = parse_grid_span(v) {
                st.grid_column_span = span;
            }
        }
        "grid-row" => {
            if let Some(span) = parse_grid_span(v) {
                st.grid_row_span = span;
            }
        }
        "list-style" | "list-style-type" => {
            st.list_disc = !v.to_ascii_lowercase().contains("none");
        }
        _ => {}
    }
}

fn parse_align(v: &str) -> AlignItems {
    match v.to_ascii_lowercase().as_str() {
        "flex-start" | "start" => AlignItems::FlexStart,
        "center" => AlignItems::Center,
        "flex-end" | "end" => AlignItems::FlexEnd,
        "baseline" => AlignItems::Baseline,
        _ => AlignItems::Stretch,
    }
}

fn parse_overflow(v: &str) -> Overflow {
    match v.to_ascii_lowercase().as_str() {
        "hidden" | "clip" => Overflow::Hidden,
        "scroll" => Overflow::Scroll,
        "auto" => Overflow::Auto,
        _ => Overflow::Visible,
    }
}

fn parse_font_size(v: &str, parent_fs: f32, rem_px: f32, vw: f32, vh: f32) -> Option<f32> {
    match v.trim().to_ascii_lowercase().as_str() {
        "xx-small" => Some(9.0),
        "x-small" => Some(10.0),
        "small" => Some(13.0),
        "medium" => Some(16.0),
        "large" => Some(18.0),
        "x-large" => Some(24.0),
        "xx-large" => Some(32.0),
        "smaller" => Some(parent_fs * 0.85),
        "larger" => Some(parent_fs * 1.2),
        other => parse_length(other)?.resolve(parent_fs, parent_fs, rem_px, vw, vh),
    }
}

fn parse_length_or_num(v: &str) -> Option<Length> {
    if let Ok(n) = v.trim().parse::<f32>() {
        return Some(Length::Px(n));
    }
    parse_length(v)
}

pub fn parse_length(v: &str) -> Option<Length> {
    let t = v.trim().to_ascii_lowercase();
    if t == "auto" {
        return Some(Length::Auto);
    }
    if t == "none" {
        return Some(Length::None);
    }
    if t == "0" {
        return Some(Length::Px(0.0));
    }
    if let Some(inner) = t.strip_prefix("calc(").and_then(|s| s.strip_suffix(')')) {
        return parse_calc_expr(inner).map(|c| Length::Calc(Box::new(c)));
    }
    if t.starts_with("min(") || t.starts_with("max(") || t.starts_with("clamp(") {
        return parse_calc_expr(&t).map(|c| Length::Calc(Box::new(c)));
    }
    if let Some(s) = t.strip_suffix("px") {
        return s.trim().parse::<f32>().ok().map(Length::Px);
    }
    if let Some(s) = t.strip_suffix("rem") {
        return s.trim().parse::<f32>().ok().map(Length::Rem);
    }
    if let Some(s) = t.strip_suffix("em") {
        return s.trim().parse::<f32>().ok().map(Length::Em);
    }
    if let Some(s) = t.strip_suffix("dvmin").or_else(|| t.strip_suffix("vmin")) {
        return s.trim().parse::<f32>().ok().map(Length::Vmin);
    }
    if let Some(s) = t.strip_suffix("dvmax").or_else(|| t.strip_suffix("vmax")) {
        return s.trim().parse::<f32>().ok().map(Length::Vmax);
    }
    if let Some(s) = t
        .strip_suffix("dvw")
        .or_else(|| t.strip_suffix("svw"))
        .or_else(|| t.strip_suffix("lvw"))
        .or_else(|| t.strip_suffix("vw"))
    {
        return s.trim().parse::<f32>().ok().map(Length::Vw);
    }
    if let Some(s) = t
        .strip_suffix("dvh")
        .or_else(|| t.strip_suffix("svh"))
        .or_else(|| t.strip_suffix("lvh"))
        .or_else(|| t.strip_suffix("vh"))
    {
        return s.trim().parse::<f32>().ok().map(Length::Vh);
    }
    if let Some(s) = t.strip_suffix("pt") {
        return s.trim().parse::<f32>().ok().map(|p| Length::Px(p * 1.3333));
    }
    if let Some(s) = t.strip_suffix('%') {
        return s.trim().parse::<f32>().ok().map(Length::Percent);
    }
    None
}

fn parse_calc_expr(expr: &str) -> Option<CalcTerm> {
    let expr = expr.trim();
    if expr.starts_with('(') && expr.ends_with(')') && find_matching_paren(expr, 0) == Some(expr.len() - 1) {
        return parse_calc_expr(&expr[1..expr.len() - 1]);
    }
    if let Some(idx) = find_top_calc_op(expr, b'+') {
        return Some(CalcTerm::Add(
            Box::new(parse_calc_expr(&expr[..idx])?),
            Box::new(parse_calc_expr(&expr[idx + 1..])?),
        ));
    }
    if let Some(idx) = find_top_calc_op(expr, b'-') {
        return Some(CalcTerm::Sub(
            Box::new(parse_calc_expr(&expr[..idx])?),
            Box::new(parse_calc_expr(&expr[idx + 1..])?),
        ));
    }
    if let Some(idx) = find_top_calc_op(expr, b'*') {
        return Some(CalcTerm::Mul(
            Box::new(parse_calc_expr(&expr[..idx])?),
            Box::new(parse_calc_expr(&expr[idx + 1..])?),
        ));
    }
    if let Some(idx) = find_top_calc_op(expr, b'/') {
        return Some(CalcTerm::Div(
            Box::new(parse_calc_expr(&expr[..idx])?),
            Box::new(parse_calc_expr(&expr[idx + 1..])?),
        ));
    }
    if expr.starts_with("calc(") {
        let close = find_matching_paren(expr, 4)?;
        return if close + 1 == expr.len() { parse_calc_expr(&expr[5..close]) } else { None };
    }
    if expr.starts_with("min(") {
        let close = find_matching_paren(expr, 3)?;
        if close + 1 != expr.len() { return None; }
        let items: Vec<CalcTerm> = split_top_level(&expr[4..close], b',')
            .into_iter()
            .map(parse_calc_expr)
            .collect::<Option<Vec<_>>>()?;
        return (!items.is_empty()).then_some(CalcTerm::Min(items));
    }
    if expr.starts_with("max(") {
        let close = find_matching_paren(expr, 3)?;
        if close + 1 != expr.len() { return None; }
        let items: Vec<CalcTerm> = split_top_level(&expr[4..close], b',')
            .into_iter()
            .map(parse_calc_expr)
            .collect::<Option<Vec<_>>>()?;
        return (!items.is_empty()).then_some(CalcTerm::Max(items));
    }
    if expr.starts_with("clamp(") {
        let close = find_matching_paren(expr, 5)?;
        if close + 1 != expr.len() { return None; }
        let pts = split_top_level(&expr[6..close], b',');
        if pts.len() == 3 {
            return Some(CalcTerm::Clamp(
                Box::new(parse_calc_expr(pts[0])?),
                Box::new(parse_calc_expr(pts[1])?),
                Box::new(parse_calc_expr(pts[2])?),
            ));
        }
        return None;
    }
    if let Some(l) = parse_length(expr) {
        return Some(CalcTerm::Val(l));
    }
    expr.parse::<f32>().ok().map(CalcTerm::Num)
}

fn find_top_calc_op(s: &str, op: u8) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 0i32;
    for i in (0..bytes.len()).rev() {
        match bytes[i] {
            b')' => depth += 1,
            b'(' => depth -= 1,
            c if c == op && depth == 0 && i > 0 => {
                if (op == b'+' || op == b'-') && bytes[i - 1] != b' ' {
                    continue;
                }
                return Some(i);
            }
            _ => {}
        }
    }
    None
}

fn parse_px_only(v: &str) -> Option<f32> {
    match parse_length(v)? {
        Length::Px(p) => Some(p),
        Length::Em(e) => Some(e * 16.0),
        Length::Rem(r) => Some(r * 16.0),
        _ => None,
    }
}

fn parse_four_lengths(v: &str) -> Option<[Length; 4]> {
    let tokens = split_whitespace_parens(v);
    let parsed: Vec<Length> = tokens.into_iter().filter_map(parse_length).collect();
    match parsed.len() {
        1 => Some([parsed[0].clone(), parsed[0].clone(), parsed[0].clone(), parsed[0].clone()]),
        2 => Some([parsed[0].clone(), parsed[1].clone(), parsed[0].clone(), parsed[1].clone()]),
        3 => Some([parsed[0].clone(), parsed[1].clone(), parsed[2].clone(), parsed[1].clone()]),
        4 => Some([parsed[0].clone(), parsed[1].clone(), parsed[2].clone(), parsed[3].clone()]),
        _ => None,
    }
}

fn split_whitespace_parens(v: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = v.as_bytes();
    let mut i = 0;
    let mut depth = 0i32;
    let mut start = None;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'(' {
            if start.is_none() {
                start = Some(i);
            }
            depth += 1;
        } else if b == b')' {
            depth = (depth - 1).max(0);
        } else if b.is_ascii_whitespace() && depth == 0 {
            if let Some(s) = start.take() {
                out.push(&v[s..i]);
            }
        } else if start.is_none() {
            start = Some(i);
        }
        i += 1;
    }
    if let Some(s) = start {
        out.push(&v[s..]);
    }
    out
}

fn parse_border_shorthand(v: &str, current: CssColor, dark_mode: bool) -> (f32, CssColor) {
    let lower = v.to_ascii_lowercase();
    if lower == "none" || lower == "0" {
        return (0.0, CssColor::TRANSPARENT);
    }
    let mut width = 1.0f32;
    let mut color = current;
    let mut has_style = false;
    for tok in split_whitespace_parens(v) {
        let tl = tok.to_ascii_lowercase();
        if matches!(tl.as_str(), "solid" | "dashed" | "dotted" | "double") {
            has_style = true;
        } else if tl == "none" || tl == "hidden" {
            return (0.0, CssColor::TRANSPARENT);
        } else if let Some(px) = parse_px_only(tok) {
            width = px;
        } else if let Some(c) = parse_color_mode(tok, current, dark_mode) {
            color = c;
        }
    }
    if !has_style && width == 0.0 {
        return (0.0, CssColor::TRANSPARENT);
    }
    (width, color)
}

fn parse_grid_template(v: &str) -> GridTemplate {
    let t = v.trim();
    if t.eq_ignore_ascii_case("none") {
        return GridTemplate::None;
    }
    if let Some(inner) = t.strip_prefix("repeat(").and_then(|s| s.strip_suffix(')')) {
        if let Some((count_s, track_s)) = inner.split_once(',') {
            let cs = count_s.trim().to_ascii_lowercase();
            let ts = track_s.trim();
            if cs == "auto-fit" || cs == "auto-fill" {
                let (min, max) = parse_minmax_or_single(ts);
                return GridTemplate::AutoRepeat {
                    auto_fit: cs == "auto-fit",
                    min,
                    max,
                };
            }
            if let Ok(n) = cs.parse::<usize>() {
                let track = parse_single_track(ts);
                return GridTemplate::Tracks(vec![track; n.min(64)]);
            }
        }
    }
    let tracks = split_whitespace_parens(t)
        .into_iter()
        .map(parse_single_track)
        .collect();
    GridTemplate::Tracks(tracks)
}

fn parse_minmax_or_single(s: &str) -> (GridTrack, GridTrack) {
    let t = s.trim();
    if let Some(inner) = t.strip_prefix("minmax(").and_then(|x| x.strip_suffix(')')) {
        if let Some((a, b)) = inner.split_once(',') {
            return (parse_single_track(a), parse_single_track(b));
        }
    }
    let single = parse_single_track(t);
    (single.clone(), single)
}

fn parse_single_track(s: &str) -> GridTrack {
    let t = s.trim().to_ascii_lowercase();
    if t.starts_with("minmax(") {
        let (mn, mx) = parse_minmax_or_single(&t);
        return GridTrack::MinMax(Box::new(mn), Box::new(mx));
    }
    if t == "auto" {
        return GridTrack::Auto;
    }
    if let Some(fr) = t.strip_suffix("fr") {
        if let Ok(v) = fr.parse::<f32>() {
            return GridTrack::Fr(v.max(0.0));
        }
    }
    if let Some(p) = t.strip_suffix('%') {
        if let Ok(v) = p.parse::<f32>() {
            return GridTrack::Percent(v.max(0.0));
        }
    }
    if let Some(px) = parse_px_only(&t) {
        return GridTrack::Px(px.max(0.0));
    }
    GridTrack::Auto
}

fn parse_grid_span(v: &str) -> Option<usize> {
    let lower = v.to_ascii_lowercase();
    if let Some(idx) = lower.find("span") {
        let rest = &lower[idx + 4..];
        let num: String = rest
            .trim()
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        return num.parse::<usize>().ok().map(|n| n.max(1));
    }
    None
}

fn parse_css_url(v: &str) -> Option<String> {
    let lower = v.to_ascii_lowercase();
    let idx = lower.find("url(")?;
    let close = find_matching_paren(v, idx + 3)?;
    let raw = v[idx + 4..close]
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .trim();
    if raw.is_empty() || raw.starts_with('#') {
        None
    } else {
        Some(raw.to_string())
    }
}

fn parse_linear_gradient(v: &str, current: CssColor) -> Option<LinearGradient> {
    let lower = v.to_ascii_lowercase();
    let start = lower.find("linear-gradient(")?;
    let close = find_matching_paren(v, start + 15)?;
    let inner = &v[start + 16..close];
    let args = split_top_level(inner, b',');
    if args.is_empty() {
        return None;
    }
    let mut angle_deg = 180.0f32;
    let mut stop_start = 0usize;
    let first = args[0].trim().to_ascii_lowercase();
    if let Some(deg) = first.strip_suffix("deg") {
        if let Ok(a) = deg.trim().parse::<f32>() {
            angle_deg = a;
            stop_start = 1;
        }
    } else if first.starts_with("to ") {
        angle_deg = match first.as_str() {
            "to right" => 90.0,
            "to left" => 270.0,
            "to top" => 0.0,
            "to bottom right" => 135.0,
            _ => 180.0,
        };
        stop_start = 1;
    }
    let stop_args = &args[stop_start..];
    if stop_args.is_empty() {
        return None;
    }
    let mut stops = Vec::new();
    let count = stop_args.len();
    for (idx, s) in stop_args.iter().enumerate() {
        let parts = split_whitespace_parens(s.trim());
        let col = parts.first().and_then(|c| parse_color(c, current))?;
        let pos = parts
            .get(1)
            .and_then(|p| p.strip_suffix('%'))
            .and_then(|p| p.parse::<f32>().ok())
            .map(|p| p / 100.0)
            .unwrap_or_else(|| {
                if count <= 1 { 0.0 } else { idx as f32 / (count - 1) as f32 }
            });
        stops.push((pos, col));
    }
    Some(LinearGradient { angle_deg, stops })
}

fn parse_box_shadow(v: &str, current: CssColor) -> Option<BoxShadow> {
    let parts = split_whitespace_parens(v);
    let mut nums = Vec::new();
    let mut color = CssColor::rgba(0, 0, 0, 70);
    for p in parts {
        if p.eq_ignore_ascii_case("inset") {
            return None;
        }
        if let Some(c) = parse_color(p, current) {
            color = c;
        } else if let Some(px) = parse_px_only(p) {
            nums.push(px);
        }
    }
    if nums.len() < 2 {
        return None;
    }
    Some(BoxShadow {
        offset_x: nums[0],
        offset_y: nums[1],
        blur: nums.get(2).copied().unwrap_or(0.0),
        spread: nums.get(3).copied().unwrap_or(0.0),
        color,
    })
}

pub fn parse_color(v: &str, current: CssColor) -> Option<CssColor> {
    parse_color_mode(v, current, false)
}

pub fn parse_color_mode(v: &str, current: CssColor, dark_mode: bool) -> Option<CssColor> {
    let t = v.trim().to_ascii_lowercase();
    if let Some(inner) = t.strip_prefix("light-dark(").and_then(|s| s.strip_suffix(')')) {
        let args = split_top_level(inner, b',');
        if args.len() == 2 {
            let pick = if dark_mode { args[1] } else { args[0] };
            return parse_color_mode(pick, current, dark_mode);
        }
    }
    if t == "transparent" {
        return Some(CssColor::TRANSPARENT);
    }
    if t == "currentcolor" {
        return Some(current);
    }
    if let Some(hex) = t.strip_prefix('#') {
        return parse_hex_color(hex);
    }
    if let Some(inner) = t.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
        return parse_rgb_func(inner, false);
    }
    if let Some(inner) = t.strip_prefix("rgba(").and_then(|s| s.strip_suffix(')')) {
        return parse_rgb_func(inner, true);
    }
    if let Some(inner) = t.strip_prefix("hsl(").and_then(|s| s.strip_suffix(')')) {
        return parse_hsl_func(inner);
    }
    if let Some(inner) = t.strip_prefix("hsla(").and_then(|s| s.strip_suffix(')')) {
        return parse_hsl_func(inner);
    }
    named_css_color(&t)
}

fn parse_hex_color(hex: &str) -> Option<CssColor> {
    let b = hex.as_bytes();
    let d = |c: u8| -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        }
    };
    match b.len() {
        3 => Some(CssColor::rgba(d(b[0])? * 17, d(b[1])? * 17, d(b[2])? * 17, 255)),
        4 => Some(CssColor::rgba(d(b[0])? * 17, d(b[1])? * 17, d(b[2])? * 17, d(b[3])? * 17)),
        6 => Some(CssColor::rgba(
            d(b[0])? * 16 + d(b[1])?,
            d(b[2])? * 16 + d(b[3])?,
            d(b[4])? * 16 + d(b[5])?,
            255,
        )),
        8 => Some(CssColor::rgba(
            d(b[0])? * 16 + d(b[1])?,
            d(b[2])? * 16 + d(b[3])?,
            d(b[4])? * 16 + d(b[5])?,
            d(b[6])? * 16 + d(b[7])?,
        )),
        _ => None,
    }
}

fn parse_rgb_func(inner: &str, _has_alpha: bool) -> Option<CssColor> {
    let cleaned = inner.replace('/', " ");
    let parts: Vec<&str> = cleaned
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() < 3 {
        return None;
    }
    let ch = |s: &str| -> Option<u8> {
        if let Some(p) = s.strip_suffix('%') {
            Some(((p.parse::<f32>().ok()? / 100.0) * 255.0).round().clamp(0.0, 255.0) as u8)
        } else {
            Some(s.parse::<f32>().ok()?.round().clamp(0.0, 255.0) as u8)
        }
    };
    let a = if parts.len() >= 4 {
        let s = parts[3];
        if let Some(p) = s.strip_suffix('%') {
            ((p.parse::<f32>().ok()? / 100.0) * 255.0).round().clamp(0.0, 255.0) as u8
        } else {
            (s.parse::<f32>().ok()? * 255.0).round().clamp(0.0, 255.0) as u8
        }
    } else {
        255
    };
    Some(CssColor::rgba(ch(parts[0])?, ch(parts[1])?, ch(parts[2])?, a))
}

fn parse_hsl_func(inner: &str) -> Option<CssColor> {
    let cleaned = inner.replace('/', " ");
    let parts: Vec<&str> = cleaned
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() < 3 {
        return None;
    }
    let h = parts[0].trim_end_matches("deg").parse::<f32>().ok()?.rem_euclid(360.0) / 360.0;
    let s = parts[1].trim_end_matches('%').parse::<f32>().ok()? / 100.0;
    let l = parts[2].trim_end_matches('%').parse::<f32>().ok()? / 100.0;
    let a = parts.get(3).and_then(|x| x.parse::<f32>().ok()).unwrap_or(1.0);

    let (r, g, b) = if s == 0.0 {
        (l, l, l)
    } else {
        let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
        let p = 2.0 * l - q;
        let hue2rgb = |mut t: f32| -> f32 {
            if t < 0.0 { t += 1.0; }
            if t > 1.0 { t -= 1.0; }
            if t < 1.0 / 6.0 { return p + (q - p) * 6.0 * t; }
            if t < 0.5 { return q; }
            if t < 2.0 / 3.0 { return p + (q - p) * (2.0 / 3.0 - t) * 6.0; }
            p
        };
        (hue2rgb(h + 1.0 / 3.0), hue2rgb(h), hue2rgb(h - 1.0 / 3.0))
    };
    Some(CssColor::rgba(
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
        (a * 255.0).round().clamp(0.0, 255.0) as u8,
    ))
}

fn named_css_color(name: &str) -> Option<CssColor> {
    let rgb = match name {
        "black" => (0, 0, 0),
        "white" => (255, 255, 255),
        "red" => (255, 0, 0),
        "green" => (0, 128, 0),
        "lime" => (0, 255, 0),
        "blue" => (0, 0, 255),
        "yellow" => (255, 255, 0),
        "cyan" | "aqua" => (0, 255, 255),
        "magenta" | "fuchsia" => (255, 0, 255),
        "silver" => (192, 192, 192),
        "gray" | "grey" => (128, 128, 128),
        "maroon" => (128, 0, 0),
        "olive" => (128, 128, 0),
        "purple" => (128, 0, 128),
        "teal" => (0, 128, 128),
        "navy" => (0, 0, 128),
        "orange" => (255, 165, 0),
        "orangered" => (255, 69, 0),
        "coral" => (255, 127, 80),
        "tomato" => (255, 99, 71),
        "gold" => (255, 215, 0),
        "pink" => (255, 192, 203),
        "hotpink" => (255, 105, 180),
        "crimson" => (220, 20, 60),
        "indigo" => (75, 0, 130),
        "violet" => (238, 130, 238),
        "brown" => (165, 42, 42),
        "tan" => (210, 180, 140),
        "beige" => (245, 245, 220),
        "ivory" => (255, 255, 240),
        "whitesmoke" => (245, 245, 245),
        "lightgray" | "lightgrey" => (211, 211, 211),
        "darkgray" | "darkgrey" => (169, 169, 169),
        "dimgray" | "dimgrey" => (105, 105, 105),
        "slategray" | "slategrey" => (112, 128, 144),
        "darkslategray" | "darkslategrey" => (47, 79, 79),
        "steelblue" => (70, 130, 180),
        "royalblue" => (65, 105, 225),
        "dodgerblue" => (30, 144, 255),
        "deepskyblue" => (0, 191, 255),
        "skyblue" => (135, 206, 235),
        "lightblue" => (173, 216, 230),
        "darkblue" => (0, 0, 139),
        "midnightblue" => (25, 25, 112),
        "seagreen" => (46, 139, 87),
        "forestgreen" => (34, 139, 34),
        "darkgreen" => (0, 100, 0),
        "lightgreen" => (144, 238, 144),
        "rebeccapurple" => (102, 51, 153),
        _ => return None,
    };
    Some(CssColor::rgba(rgb.0, rgb.1, rgb.2, 255))
}
