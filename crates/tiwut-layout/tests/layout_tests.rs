use std::collections::HashMap;
use tiwut_dom::{compute_styles, parse_html, parse_stylesheet, ua_stylesheet};
use tiwut_gfx::{Canvas, GlyphCache};
use tiwut_layout::{build_layout, hit_test, paint_document};

#[test]
fn layout_flex_grid_and_paint() {
    let html = r##"
    <html><body style="margin:0;">
      <div id="row" style="display:flex; gap:10px; width:400px;">
        <div style="flex:1; height:40px; background:#3584e4;">A</div>
        <div style="flex:1; height:40px; background:#2ec27e;"><a href="https://tiwut.org">Link</a></div>
      </div>
      <div id="grid" style="display:grid; grid-template-columns: 1fr 1fr; gap: 10px; width: 400px;">
        <div style="height: 30px;">G1</div>
        <div style="height: 30px;">G2</div>
      </div>
    </body></html>"##;
    let doc = parse_html(html);
    let ua = ua_stylesheet(false);
    let styles = compute_styles(&doc, &ua, &[parse_stylesheet("")], 800.0, 600.0, false);
    let mut glyphs = GlyphCache::default();
    let images = HashMap::new();
    let root = build_layout(&doc, &styles, &images, &mut glyphs, 800.0, 600.0);
    assert!(root.rect.h >= 70.0);

    let hit = hit_test(&root, &doc, &styles, 212.0, 10.0, 0.0);
    assert_eq!(hit.link_href.as_deref(), Some("https://tiwut.org"));

    let mut buf = vec![0u8; 800 * 600 * 4];
    let mut canvas = Canvas::new(800, 600, 1.0, &mut buf);
    let mut svg_cache = HashMap::new();
    paint_document(&mut canvas, &mut glyphs, &doc, &styles, &root, &images, &mut svg_cache, 0.0, false);
}

fn find_box_by_id<'a>(doc: &tiwut_dom::dom::Document, lb: &'a tiwut_layout::LayoutBox, id: &str) -> Option<&'a tiwut_layout::LayoutBox> {
    if lb.node.and_then(|n| doc.element(n)).and_then(|e| e.id.as_deref()) == Some(id) {
        return Some(lb);
    }
    for ch in &lb.children {
        if let Some(found) = find_box_by_id(doc, ch, id) {
            return Some(found);
        }
    }
    None
}

#[test]
fn auto_height_parent_ignores_child_percent_height_and_shrinks_inline_block() {
    let html = r#"
    <html><body style="margin:0;">
      <div id="wrap" style="width: 600px;">
        <div id="inner" style="height: 100%;"><span id="txt">Hi</span></div>
      </div>
      <div id="ib" style="display: inline-block; padding: 4px 10px;">Pill</div>
      <div id="rel" style="position: relative; width: 200px; height: 100px;">
        <div id="static_mid" style="width: 150px;">
          <div id="abs_child" style="position: absolute; right: 10px; top: 20px; width: 30px; height: 30px;">X</div>
        </div>
      </div>
    </body></html>"#;
    let doc = parse_html(html);
    let ua = ua_stylesheet(false);
    let styles = compute_styles(&doc, &ua, &[parse_stylesheet("")], 800.0, 600.0, false);
    let mut glyphs = GlyphCache::default();
    let images = HashMap::new();
    let root = build_layout(&doc, &styles, &images, &mut glyphs, 800.0, 600.0);

    let wrap = find_box_by_id(&doc, &root, "wrap").expect("wrap");
    let inner = find_box_by_id(&doc, &root, "inner").expect("inner");
    assert!(inner.rect.h < 60.0, "height:100% inside auto-height parent should not expand to vh, got {}", inner.rect.h);
    assert!(wrap.rect.h < 60.0, "wrap should stay compact, got {}", wrap.rect.h);

    let ib = find_box_by_id(&doc, &root, "ib").expect("inline-block");
    assert!(ib.rect.w < 120.0, "inline-block should shrink-to-fit, got {}", ib.rect.w);

    let rel = find_box_by_id(&doc, &root, "rel").expect("rel");
    let abs = find_box_by_id(&doc, &root, "abs_child").expect("abs_child");
    assert!((abs.rect.x - (rel.rect.x + 200.0 - 10.0 - 30.0)).abs() < 1.5, "abs.x={} rel.x={}", abs.rect.x, rel.rect.x);
    assert!((abs.rect.y - (rel.rect.y + 20.0)).abs() < 1.5, "abs.y={} rel.y={}", abs.rect.y, rel.rect.y);
}

#[test]
fn float_right_and_column_flex_grow_stretch() {
    let html = r#"
    <html><body style="margin:0;">
      <div id="page" style="width: 500px;">
        <div id="aside" style="float: right; width: 150px; height: 80px;">Side</div>
        <p id="para" style="margin:0;">Left flow beside float</p>
      </div>
      <div id="colflex" style="display: flex; flex-direction: column; width: 300px; height: 200px;">
        <div id="c1" style="height: 40px;">Top</div>
        <div id="c2" style="flex-grow: 1;">Grow</div>
      </div>
    </body></html>"#;
    let doc = parse_html(html);
    let ua = ua_stylesheet(false);
    let styles = compute_styles(&doc, &ua, &[parse_stylesheet("")], 800.0, 600.0, false);
    let mut glyphs = GlyphCache::default();
    let images = HashMap::new();
    let root = build_layout(&doc, &styles, &images, &mut glyphs, 800.0, 600.0);

    let page = find_box_by_id(&doc, &root, "page").expect("page");
    let aside = find_box_by_id(&doc, &root, "aside").expect("aside");
    assert!((aside.rect.x - (page.rect.x + 500.0 - 150.0)).abs() < 1.5);
    assert!(aside.rect.y >= page.rect.y - 0.5);

    let c2 = find_box_by_id(&doc, &root, "c2").expect("c2");
    assert!((c2.rect.h - 160.0).abs() < 1.5, "column flex-grow should fill 160px, got {}", c2.rect.h);
    assert!((c2.rect.w - 300.0).abs() < 1.5, "column flex stretch should fill 300px, got {}", c2.rect.w);
}

#[test]
fn sticky_position_and_aria_button_hit_test() {
    let html = r#"
    <html><body style="margin:0;">
      <div style="height: 100px;">Top</div>
      <div id="hdr" style="position: sticky; top: 10px; z-index: 5; width: 400px; height: 44px; background: #ff0000;">
        <div id="btn" role="button" tabindex="0" style="width: 80px; height: 30px;">Go</div>
      </div>
      <div style="height: 1200px;">Body</div>
    </body></html>"#;
    let doc = parse_html(html);
    let ua = ua_stylesheet(false);
    let styles = compute_styles(&doc, &ua, &[parse_stylesheet("")], 800.0, 600.0, false);
    let mut glyphs = GlyphCache::default();
    let images = HashMap::new();
    let root = build_layout(&doc, &styles, &images, &mut glyphs, 800.0, 600.0);

    // After scrolling down 300px, the sticky header (originally at y=100) should pin at y=10..54!
    let hit = hit_test(&root, &doc, &styles, 30.0, 22.0, 300.0);
    assert_eq!(hit.clickable, doc.find_by_id("btn"), "sticky ARIA button should hit-test when scrolled");
    assert_eq!(hit.cursor, tiwut_platform::window::CursorKind::Pointer);

    let mut fb = vec![0u8; 400 * 100 * 4];
    let mut canvas = Canvas::new(400, 100, 1.0, &mut fb);
    let mut svg_cache = HashMap::new();
    paint_document(&mut canvas, &mut glyphs, &doc, &styles, &root, &images, &mut svg_cache, 300.0, false);
    let idx = (20 * 400 + 200) * 4;
    // Sticky red header should be painted at y=20 even though scroll_y=300 passed y=100!
    assert_eq!((fb[idx + 2], fb[idx + 1], fb[idx]), (255, 0, 0));
}
