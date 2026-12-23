use tiwut_gfx::image::{decode_bmp, decode_png};
use tiwut_gfx::svg::render_svg_document;
use tiwut_gfx::{Canvas, Color, GlyphCache, IconCache, IconId, Rect};
use tiwut_platform::fonts::create_font;

#[test]
fn custom_icons_and_canvas_render() {
    let mut buf = vec![0u8; 200 * 200 * 4];
    let mut canvas = Canvas::new(200, 200, 2.0, &mut buf);
    canvas.clear(Color::rgb(30, 30, 30));
    canvas.fill_rounded_rect(Rect::new(10.0, 10.0, 80.0, 32.0), [8.0; 4], Color::rgb(53, 132, 228));

    let mut icons = IconCache::default();
    for icon in [
        IconId::Back,
        IconId::Forward,
        IconId::Home,
        IconId::Settings,
        IconId::ShieldLock,
        IconId::TiwutMark,
    ] {
        canvas.draw_icon(&mut icons, icon, Rect::new(16.0, 14.0, 20.0, 20.0), Color::WHITE);
    }

    let mut glyphs = GlyphCache::default();
    let font = create_font("system-ui", 14.0, 500, false);
    let adv = canvas.draw_text(&mut glyphs, font, "Tiwut", 44.0, 30.0, Color::WHITE);
    assert!(adv > 10.0);
}

#[test]
fn svg_and_bmp_decode() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="10" fill="#3584e4"/></svg>"##;
    let px = render_svg_document(svg, 32, 32).expect("svg render");
    let center = (16 * 32 + 16) * 4;
    assert!(px[center + 3] > 200);

    // Minimal 1x1 32bpp BMP
    let mut bmp = vec![0u8; 58];
    bmp[0..2].copy_from_slice(b"BM");
    bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
    bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
    bmp[18..22].copy_from_slice(&1i32.to_le_bytes());
    bmp[22..26].copy_from_slice(&1i32.to_le_bytes());
    bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
    bmp[28..30].copy_from_slice(&32u16.to_le_bytes());
    bmp[54..58].copy_from_slice(&[0xaa, 0xbb, 0xcc, 0xff]);
    let dec = decode_bmp(&bmp).expect("bmp");
    assert_eq!(dec.width, 1);
    assert_eq!(dec.rgba, [0xcc, 0xbb, 0xaa, 0xff]);

    // Ensure invalid PNG returns None cleanly without panicking.
    assert!(decode_png(b"not-a-png").is_none());
}

#[test]
fn svg_gradients_and_css_mask_tinting() {
    use tiwut_gfx::svg::render_svg_document;
    let svg = br##"
    <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20">
      <defs>
        <radialGradient id="g">
          <stop offset="0%" stop-color="#100820"/>
          <stop offset="100%" stop-color="#05030a"/>
        </radialGradient>
        <radialGradient id="missing" />
      </defs>
      <rect x="0" y="0" width="20" height="20" fill="url(#g)" />
      <rect x="0" y="0" width="20" height="20" fill="url(#unknown)" />
    </svg>"##;
    let px = render_svg_document(svg, 20, 20).expect("svg");
    // Center pixel should use resolved dark radial gradient (#0a0515 region), never opaque grey #787878.
    let mid = (10 * 20 + 10) * 4;
    assert!(px[mid] < 40 && px[mid + 2] < 40 && px[mid + 3] == 255);

    let mut fb = vec![0u8; 20 * 20 * 4];
    let mut canvas = Canvas::new(20, 20, 1.0, &mut fb);
    canvas.clear(Color::WHITE);
    let mut mask_rgba = vec![0u8; 4 * 4 * 4];
    // Center 2x2 opaque in mask, corners transparent
    for y in 1..3 {
        for x in 1..3 {
            let i = (y * 4 + x) * 4;
            mask_rgba[i + 3] = 255;
        }
    }
    canvas.draw_tinted_mask_rgba(
        Rect::new(0.0, 0.0, 20.0, 20.0),
        4,
        4,
        &mask_rgba,
        Color::rgb(20, 100, 220),
        [0.0; 4],
    );
    // Corner stays white; center receives tinted blue.
    assert_eq!(&fb[0..4], &[255, 255, 255, 255]);
    let center = (10 * 20 + 10) * 4;
    assert_eq!((fb[center + 2], fb[center + 1], fb[center]), (20, 100, 220));
}
