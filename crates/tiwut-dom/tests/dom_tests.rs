use tiwut_dom::css::{compute_styles, matches_selector_str, parse_stylesheet, CssColor, Display};
use tiwut_dom::html::parse_html;
use tiwut_dom::ua::ua_stylesheet;

#[test]
fn html_parse_entities_and_implicit_close() {
    let html = r#"<!doctype html><html><head><title>Tiwut &amp; Web</title></head>
        <body><p>First<p>Second &mdash; &#x2713;<ul><li>One<li>Two</ul></body></html>"#;
    let doc = parse_html(html);
    assert_eq!(doc.title(), "Tiwut & Web");
    let ps = doc.find_by_tag("p");
    assert_eq!(ps.len(), 2);
    assert_eq!(doc.text_content(ps[0]), "First");
    assert_eq!(doc.text_content(ps[1]), "Second — ✓");
    assert_eq!(doc.find_by_tag("li").len(), 2);
}

#[test]
fn css_cascade_vars_calc_and_selectors() {
    let html = r##"
    <html><body>
      <div id="app" class="card active" style="--accent: #3584e4;">
        <p class="lead">Hello</p>
        <p>World</p>
      </div>
    </body></html>"##;
    let doc = parse_html(html);
    let css = r#"
      #app { display: flex; width: calc(100% - 20px); }
      div.card > p:first-child { color: var(--accent); font-weight: bold; }
      div.card > p:not(:first-child) { color: rgb(200, 100, 50); }
    "#;
    let sheet = parse_stylesheet(css);
    let ua = ua_stylesheet(false);
    let styles = compute_styles(&doc, &ua, &[sheet], 1000.0, 800.0, false);

    let app = doc.find_by_id("app").unwrap();
    assert_eq!(styles[app.0].display, Display::Flex);

    let ps = doc.find_by_tag("p");
    assert_eq!(styles[ps[0].0].color, CssColor::rgba(0x35, 0x84, 0xe4, 255));
    assert_eq!(styles[ps[0].0].font_weight, 700);
    assert_eq!(styles[ps[1].0].color, CssColor::rgba(200, 100, 50, 255));
    assert!(matches_selector_str(&doc, ps[0], "div.card > p.lead"));
    assert!(!matches_selector_str(&doc, ps[1], "div.card > p.lead"));
}

#[test]
fn utf8_multibyte_and_noscript_safety() {
    // Regression test: multi-byte replacement char + stray slash in tag + <noscript><style>body{display:none}</style></noscript>
    let html = "<!doctype html><html><head><noscript><style>body{display:none}</style></noscript></head>\
        <body><div / >\u{FFFD}Über</div><p>Visible &mdash; \u{FFFD}</p></body></html>";
    let doc = parse_html(html);
    let ua = ua_stylesheet(true);
    let styles = compute_styles(&doc, &ua, &[], 800.0, 600.0, true);
    let body = doc.body().unwrap();
    assert_eq!(styles[body.0].display, Display::Block);
    assert!(doc.text_content(body).contains("Visible"));
}

#[test]
fn css_pseudo_elements_clip_overflow_and_grid_template() {
    use tiwut_dom::css::{GridTemplate, GridTrack, Overflow};
    let html = r#"
    <!doctype html>
    <html style="color-scheme: light dark;">
      <body>
        <div id="grid" class="box">
          <a id="sr" href="\#">Skip</a>
          <div id="toc">TOC</div>
        </div>
      </body>
    </html>"#;
    let doc = parse_html(html);
    let css = r#"
      html { background: light-dark(#eee, #222); }
      .box { display: grid; grid-template: min-content 1fr / 12rem minmax(0, 1fr); }
      .box::after { height: 1px; background: #999; display: none; }
      #sr:not(:focus) { clip: rect(1px, 1px, 1px, 1px); }
      #toc { overflow: hidden auto; }
    "#;
    let sheet = parse_stylesheet(css);
    let ua = ua_stylesheet(true);
    let styles = compute_styles(&doc, &ua, &[sheet], 1200.0, 800.0, true);

    let root = doc.document_element().unwrap();
    assert_eq!(styles[root.0].background_color, CssColor::rgba(34, 34, 34, 255));
    assert!(styles[doc.body().unwrap().0].color.r > 200);

    let grid = doc.find_by_id("grid").unwrap();
    assert_eq!(styles[grid.0].display, Display::Grid);
    assert!(matches!(styles[grid.0].grid_template_columns, GridTemplate::Tracks(ref t) if t.len() == 2 && matches!(t[1], GridTrack::MinMax(_, _))));

    let sr = doc.find_by_id("sr").unwrap();
    assert!(styles[sr.0].sr_clip_hidden);

    let toc = doc.find_by_id("toc").unwrap();
    assert_eq!(styles[toc.0].overflow_x, Overflow::Hidden);
    assert_eq!(styles[toc.0].overflow_y, Overflow::Auto);
}

#[test]
fn css_forced_colors_media_logical_props_and_lazy_media() {
    use tiwut_dom::css::Length;
    let html = r#"
    <html><body>
      <div id="logo" class="b_logo" style="inline-size: 40px; block-size: 40px; margin-inline: 12px 24px; background: #fff url('/logo.svg') no-repeat center;"></div>
      <span id="clamp" style="display: -webkit-box; clip: rect(0px 0px 0px 0px);">Hidden</span>
      <img id="lazy" src="data:image/png;base64,iVBORw0KGgo=" data-src="https://example.com/real.webp">
      <div id="rms" class="rms_iac" data-src="/rp/pin.svg"></div>
    </body></html>"#;
    let doc = parse_html(html);
    let css = r#"
      .b_logo { background-color: transparent; }
      @media (forced-colors: active) {
        .b_logo { background-color: #000 !important; }
      }
    "#;
    let sheet = parse_stylesheet(css);
    let ua = ua_stylesheet(false);
    let styles = compute_styles(&doc, &ua, &[sheet], 1280.0, 800.0, false);

    let logo = doc.find_by_id("logo").unwrap();
    assert_ne!(styles[logo.0].background_color, CssColor::rgba(0, 0, 0, 255));
    assert_eq!(styles[logo.0].background_image.as_deref(), Some("/logo.svg"));
    assert_eq!(styles[logo.0].width, Length::Px(40.0));
    assert_eq!(styles[logo.0].height, Length::Px(40.0));
    assert_eq!(styles[logo.0].margin[3], Length::Px(12.0));
    assert_eq!(styles[logo.0].margin[1], Length::Px(24.0));

    let clamp = doc.find_by_id("clamp").unwrap();
    assert_eq!(styles[clamp.0].display, Display::Block);
    assert!(styles[clamp.0].sr_clip_hidden);

    let lazy = doc.element(doc.find_by_id("lazy").unwrap()).unwrap();
    assert_eq!(lazy.effective_img_src(), Some("https://example.com/real.webp"));

    let rms = doc.element(doc.find_by_id("rms").unwrap()).unwrap();
    assert_eq!(rms.block_media_src(), Some("/rp/pin.svg"));
}

#[test]
fn css_mask_and_content_visibility_hidden() {
    let html = r#"
    <html><body>
      <div id="ico" style="--m: url('data:image/svg+xml,%3Csvg/%3E'); -webkit-mask: var(--m) center/contain no-repeat; background-color: #111;"></div>
      <div id="hid" style="content-visibility: hidden;">Secret</div>
      <div id="vis" style="content-visibility: visible;">Shown</div>
    </body></html>"#;
    let doc = parse_html(html);
    let ua = ua_stylesheet(false);
    let styles = compute_styles(&doc, &ua, &[parse_stylesheet("")], 1280.0, 800.0, false);
    assert_eq!(
        styles[doc.find_by_id("ico").unwrap().0].mask_image.as_deref(),
        Some("data:image/svg+xml,%3Csvg/%3E")
    );
    assert!(styles[doc.find_by_id("hid").unwrap().0].sr_clip_hidden);
    assert!(!styles[doc.find_by_id("vis").unwrap().0].sr_clip_hidden);
}
