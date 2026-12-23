//! Original custom vector icons designed specifically for Tiwut Browser.
//! All icons use a 24x24 geometric coordinate grid and render via `tiwut-gfx`'s
//! own Bezier flattening and scanline anti-aliased rasterizer.

use crate::color::Color;
use crate::svg::{rasterize_fill, rasterize_stroke, FillRule, LineCap, LineJoin, VectorPath};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconId {
    Back,
    Forward,
    Reload,
    Stop,
    Home,
    NewTab,
    Close,
    Settings,
    ShieldLock,
    ShieldWarn,
    Search,
    Bookmark,
    BookmarkFilled,
    History,
    Check,
    Globe,
    TiwutMark,
}

enum StrokeOrFill {
    Stroke { d: &'static str, width: f32 },
    Fill { d: &'static str },
}

fn icon_layers(id: IconId) -> &'static [StrokeOrFill] {
    use StrokeOrFill::{Fill, Stroke};
    match id {
        IconId::Back => &[
            Stroke { d: "M 18 12 H 6.5", width: 2.1 },
            Stroke { d: "M 11.5 6.8 L 6 12 L 11.5 17.2", width: 2.1 },
        ],
        IconId::Forward => &[
            Stroke { d: "M 6 12 H 17.5", width: 2.1 },
            Stroke { d: "M 12.5 6.8 L 18 12 L 12.5 17.2", width: 2.1 },
        ],
        IconId::Reload => &[
            Stroke { d: "M 18.6 9.5 A 7 7 0 1 0 18.8 14.5", width: 2.1 },
            Stroke { d: "M 15.2 9.8 L 19.2 9.8 L 19.2 5.8", width: 2.0 },
        ],
        IconId::Stop => &[
            Stroke { d: "M 7 7 L 17 17", width: 2.1 },
            Stroke { d: "M 17 7 L 7 17", width: 2.1 },
        ],
        IconId::Home => &[
            Stroke { d: "M 4.5 11.2 L 12 4.8 L 19.5 11.2", width: 2.0 },
            Stroke { d: "M 6.8 10.2 V 18.8 H 17.2 V 10.2", width: 2.0 },
            Stroke { d: "M 10.4 18.8 V 14.2 H 13.6 V 18.8", width: 1.8 },
        ],
        IconId::NewTab => &[
            Stroke { d: "M 12 5.8 V 18.2", width: 2.1 },
            Stroke { d: "M 5.8 12 H 18.2", width: 2.1 },
        ],
        IconId::Close => &[
            Stroke { d: "M 7.5 7.5 L 16.5 16.5", width: 2.0 },
            Stroke { d: "M 16.5 7.5 L 7.5 16.5", width: 2.0 },
        ],
        IconId::Settings => &[
            Stroke { d: "M 5 7.5 H 19", width: 1.9 },
            Stroke { d: "M 5 12 H 19", width: 1.9 },
            Stroke { d: "M 5 16.5 H 19", width: 1.9 },
            Fill { d: "M 9.5 5.4 A 2.1 2.1 0 1 1 9.49 5.4 Z" },
            Fill { d: "M 14.5 9.9 A 2.1 2.1 0 1 1 14.49 9.9 Z" },
            Fill { d: "M 10.2 14.4 A 2.1 2.1 0 1 1 10.19 14.4 Z" },
        ],
        IconId::ShieldLock => &[
            Stroke { d: "M 12 3.8 L 18.4 6.2 V 11.8 C 18.4 16 15.6 19.2 12 20.6 C 8.4 19.2 5.6 16 5.6 11.8 V 6.2 Z", width: 1.9 },
            Stroke { d: "M 9.4 12.1 L 11.3 14 L 15 10", width: 2.0 },
        ],
        IconId::ShieldWarn => &[
            Stroke { d: "M 12 4.2 L 19.5 18.2 H 4.5 Z", width: 1.9 },
            Stroke { d: "M 12 9.5 V 13.5", width: 2.0 },
            Fill { d: "M 12 15.4 A 1.1 1.1 0 1 1 11.99 15.4 Z" },
        ],
        IconId::Search => &[
            Stroke { d: "M 10.8 4.8 A 6 6 0 1 1 10.79 4.8 Z", width: 2.0 },
            Stroke { d: "M 15.2 15.2 L 19.2 19.2", width: 2.2 },
        ],
        IconId::Bookmark => &[
            Stroke { d: "M 7 4.8 H 17 V 19.6 L 12 16.2 L 7 19.6 Z", width: 1.9 },
        ],
        IconId::BookmarkFilled => &[
            Fill { d: "M 6.5 4.4 H 17.5 V 20 L 12 16.3 L 6.5 20 Z" },
        ],
        IconId::History => &[
            Stroke { d: "M 12 5.2 A 6.8 6.8 0 1 1 6.2 8.4", width: 1.9 },
            Stroke { d: "M 5.4 5.4 V 9 H 9", width: 1.9 },
            Stroke { d: "M 12 8.6 V 12.3 L 14.8 14", width: 1.9 },
        ],
        IconId::Check => &[
            Stroke { d: "M 6.2 12.4 L 10.2 16.4 L 17.8 8.2", width: 2.3 },
        ],
        IconId::Globe => &[
            Stroke { d: "M 12 4.5 A 7.5 7.5 0 1 1 11.99 4.5 Z", width: 1.8 },
            Stroke { d: "M 4.8 12 H 19.2", width: 1.6 },
            Stroke { d: "M 12 4.5 C 14.5 7.2 14.5 16.8 12 19.5", width: 1.6 },
            Stroke { d: "M 12 4.5 C 9.5 7.2 9.5 16.8 12 19.5", width: 1.6 },
        ],
        IconId::TiwutMark => &[
            Stroke { d: "M 12 3.5 A 8.5 8.5 0 1 1 11.99 3.5 Z", width: 2.0 },
            Stroke { d: "M 5.2 13.8 C 8.2 9.5 15.8 9.5 18.8 13.8", width: 2.0 },
            Fill { d: "M 12 6.6 L 14.1 11.8 L 12 10.6 L 9.9 11.8 Z" },
        ],
    }
}

/// Caches white alpha masks for custom vector icons at `(IconId, pixel_size)`.
#[derive(Default)]
pub struct IconCache {
    masks: HashMap<(IconId, u32), Vec<u8>>,
}

impl IconCache {
    pub fn get_or_render(&mut self, id: IconId, px_size: u32) -> &[u8] {
        let size = px_size.clamp(8, 256);
        self.masks.entry((id, size)).or_insert_with(|| {
            let mut bgra = vec![0u8; (size as usize) * (size as usize) * 4];
            let scale = size as f32 / 24.0;
            for layer in icon_layers(id) {
                match layer {
                    StrokeOrFill::Stroke { d, width } => {
                        let vp = VectorPath::from_svg_d(d);
                        rasterize_stroke(
                            &mut bgra,
                            size,
                            size,
                            &vp.subpaths,
                            0.0,
                            0.0,
                            scale,
                            scale,
                            *width,
                            LineCap::Round,
                            LineJoin::Round,
                            Color::WHITE,
                        );
                    }
                    StrokeOrFill::Fill { d } => {
                        let vp = VectorPath::from_svg_d(d);
                        rasterize_fill(
                            &mut bgra,
                            size,
                            size,
                            &vp.subpaths,
                            0.0,
                            0.0,
                            scale,
                            scale,
                            Color::WHITE,
                            FillRule::NonZero,
                        );
                    }
                }
            }
            // Extract alpha channel as compact 8-bit coverage mask.
            bgra.chunks_exact(4).map(|px| px[3]).collect()
        })
    }
}
