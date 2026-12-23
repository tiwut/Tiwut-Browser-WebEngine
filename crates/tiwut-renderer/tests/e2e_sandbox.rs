use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::Command;
use tiwut_ipc::{BrowserToRenderer, RendererToBrowser};
use tiwut_platform::ipc::UnixIpcSocket;
use tiwut_platform::shm::SharedMemory;

fn renderer_exe() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_BIN_EXE_tiwut-renderer"))
}

#[test]
fn sandbox_self_test_subprocess() {
    let out = Command::new(renderer_exe())
        .arg("--self-test-sandbox")
        .output()
        .expect("run tiwut-renderer --self-test-sandbox");
    assert!(
        out.status.success(),
        "sandbox self test failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("SANDBOX_SELF_TEST_OK"));
}

#[test]
fn multiprocess_ipc_shm_html_css_js_render() {
    let (mut parent_sock, child_fd) = UnixIpcSocket::socketpair().expect("socketpair");
    let mut cmd = Command::new(renderer_exe());
    cmd.arg("--ipc-fd").arg("3");
    unsafe {
        cmd.pre_exec(move || UnixIpcSocket::prepare_child_fd(child_fd, 3));
    }
    let mut child = cmd.spawn().expect("spawn sandboxed renderer");

    // 1. Expect Ready with Seatbelt active on macOS
    let ready_frame = parent_sock.recv_frame_blocking().expect("recv ready");
    let ready = RendererToBrowser::decode(&ready_frame.payload).expect("decode ready");
    match ready {
        RendererToBrowser::Ready { sandbox_active, sandbox_mechanism, .. } => {
            #[cfg(target_os = "macos")]
            assert!(sandbox_active, "expected Seatbelt active: {sandbox_mechanism}");
        }
        other => panic!("expected Ready, got {other:?}"),
    }

    // 2. Send SHM framebuffer via SCM_RIGHTS
    let w = 320u32;
    let h = 240u32;
    let shm = SharedMemory::create((w * h * 4) as usize).expect("shm create");
    parent_sock
        .send_frame(
            &BrowserToRenderer::SetFramebuffer { width: w, height: h, scale: 1.0 }.encode(),
            Some(shm.fd().as_raw_fd()),
        )
        .expect("send fb");

    // 3. Navigate & fulfill HTML+CSS+JS page
    parent_sock
        .send_frame(
            &BrowserToRenderer::Navigate {
                req_id: 1,
                url: "https://tiwut.test/".to_string(),
            }
            .encode(),
            None,
        )
        .expect("send nav");

    let mut sent_response = false;
    let mut saw_title = false;
    let mut saw_frame = false;

    for _ in 0..30 {
        let f = parent_sock.recv_frame_blocking().expect("recv msg");
        match RendererToBrowser::decode(&f.payload).expect("decode") {
            RendererToBrowser::RequestResource { req_id, is_top_level, .. } if is_top_level => {
                let html = br##"<!DOCTYPE html><html><head><title>E2E Title</title>
                    <style>body { margin: 0; background: #1e1e1e; } #box { width: 100px; height: 100px; background: #3584e4; }</style>
                    </head><body><div id="box"></div>
                    <script>document.title = "JS Mutated Title";</script></body></html>"##;
                parent_sock
                    .send_frame(
                        &BrowserToRenderer::ResourceResponse {
                            req_id,
                            status: 200,
                            final_url: "https://tiwut.test/".to_string(),
                            content_type: "text/html".to_string(),
                            headers: Vec::new(),
                            body: html.to_vec(),
                            is_tls: true,
                            tls_verified: true,
                        }
                        .encode(),
                        None,
                    )
                    .expect("send response");
                sent_response = true;
            }
            RendererToBrowser::TitleChanged(t) => {
                if sent_response {
                    assert_eq!(t, "JS Mutated Title");
                    saw_title = true;
                }
            }
            RendererToBrowser::FrameReady { width, height, .. } => {
                if sent_response {
                    assert_eq!(width, w);
                    assert_eq!(height, h);
                    saw_frame = true;
                    if saw_title {
                        break;
                    }
                }
            }
            _ => {}
        }
    }

    assert!(saw_title, "did not observe TitleChanged from JS mutation");
    assert!(saw_frame, "did not observe FrameReady");

    // Verify rendered BGRA pixels inside shared memory at (50, 50) are #3584e4 -> BGRA [0xe4, 0x84, 0x35, 0xff].
    let px_off = (50 * w as usize + 50) * 4;
    let slice = shm.as_slice();
    assert_eq!(&slice[px_off..px_off + 4], &[0xe4, 0x84, 0x35, 0xff]);

    let _ = parent_sock.send_frame(&BrowserToRenderer::Shutdown.encode(), None);
    let _ = child.wait();
}

#[test]
fn multiprocess_click_post_form_and_js_exec() {
    let (mut parent_sock, child_fd) = UnixIpcSocket::socketpair().expect("socketpair");
    let mut cmd = Command::new(renderer_exe());
    cmd.arg("--ipc-fd").arg("3");
    unsafe {
        cmd.pre_exec(move || UnixIpcSocket::prepare_child_fd(child_fd, 3));
    }
    let mut child = cmd.spawn().expect("spawn sandboxed renderer");

    let _ = parent_sock.recv_frame_blocking().expect("ready");
    let w = 400u32;
    let h = 300u32;
    let shm = SharedMemory::create((w * h * 4) as usize).expect("shm create");
    parent_sock
        .send_frame(
            &BrowserToRenderer::SetFramebuffer { width: w, height: h, scale: 1.0 }.encode(),
            Some(shm.fd().as_raw_fd()),
        )
        .expect("send fb");

    parent_sock
        .send_frame(
            &BrowserToRenderer::Navigate { req_id: 1, url: "https://tiwut.test/consent".into() }.encode(),
            None,
        )
        .expect("send nav");

    let mut sent_doc = false;
    let mut doc_loaded = false;
    let mut clicked = false;
    let mut got_post = None;

    for _ in 0..40 {
        let f = parent_sock.recv_frame_blocking().expect("recv msg");
        match RendererToBrowser::decode(&f.payload).expect("decode") {
            RendererToBrowser::RequestResource { req_id, is_top_level, .. } if is_top_level && !sent_doc => {
                let html = br#"<!DOCTYPE html><html><head><title>Consent Ready</title></head><body style="margin:0;">
                    <form action="/save" method="POST">
                      <input type="hidden" name="token" value="abc">
                      <button id="ok" type="submit" name="accept" value="yes" style="width:160px;height:40px;margin:0;" onclick="document.getElementById('h').value='mutated';">Accept</button>
                      <input id="h" type="hidden" name="js" value="init">
                    </form>
                </body></html>"#;
                parent_sock
                    .send_frame(
                        &BrowserToRenderer::ResourceResponse {
                            req_id,
                            status: 200,
                            final_url: "https://tiwut.test/consent".into(),
                            content_type: "text/html".into(),
                            headers: Vec::new(),
                            body: html.to_vec(),
                            is_tls: true,
                            tls_verified: true,
                        }
                        .encode(),
                        None,
                    )
                    .expect("send resp");
                sent_doc = true;
            }
            RendererToBrowser::RequestResource { req_id, .. } => {
                let _ = parent_sock.send_frame(
                    &BrowserToRenderer::ResourceError { req_id, message: "not found".into() }.encode(),
                    None,
                );
            }
            RendererToBrowser::TitleChanged(t) if sent_doc && t == "Consent Ready" => {
                doc_loaded = true;
            }
            RendererToBrowser::FrameReady { .. } if doc_loaded && !clicked => {
                clicked = true;
                parent_sock
                    .send_frame(
                        &BrowserToRenderer::MouseDown { button: 1, x: 40.0, y: 20.0 }.encode(),
                        None,
                    )
                    .expect("send click");
            }
            RendererToBrowser::NavigateForm { url, method, content_type, body } => {
                got_post = Some((url, method, content_type, String::from_utf8_lossy(&body).into_owned()));
                break;
            }
            _ => {}
        }
    }

    let post = got_post.expect("expected NavigateForm POST from submit click");
    assert_eq!(post.0, "https://tiwut.test/save");
    assert_eq!(post.1, "POST");
    assert_eq!(post.2, "application/x-www-form-urlencoded");
    assert!(post.3.contains("token=abc") && post.3.contains("accept=yes") && post.3.contains("js=mutated"), "body={}", post.3);

    let _ = parent_sock.send_frame(&BrowserToRenderer::Shutdown.encode(), None);
    let _ = child.wait();
}

#[test]
#[ignore]
fn live_google_consent_post_and_js_check() {
    use tiwut_dom::dom::{collect_form_submission, encode_form_urlencoded};
    use tiwut_dom::parse_html_with_scripting;
    use tiwut_js::{JsHost, JsRuntime};
    use tiwut_net::NetworkBroker;

    let broker = NetworkBroker::default();
    let r = broker
        .fetch("https://www.google.com/search?q=rust", "GET", &[], &[], None, "", true)
        .unwrap();
    let html = String::from_utf8_lossy(&r.body).into_owned();
    let doc = parse_html_with_scripting(&html, true);
    println!("INITIAL GOOGLE SEARCH -> {} ({:?})", r.final_url, doc.title());

    // Find "Alle akzeptieren" or "Accept all" submit form and POST it cleanly!
    let accept_form = doc.find_by_tag("form").into_iter().find(|&fid| {
        doc.element(fid).and_then(|e| e.get_attr("action")).is_some_and(|a| a.contains("/save"))
            && doc.serialize_outer_html(fid).contains("set_eom\" value=\"false\"")
    });
    if let Some(fid) = accept_form {
        let sub_btn = doc.find_by_tag("input").into_iter().find(|&iid| {
            tiwut_dom::dom::find_form_for_element(&doc, iid) == Some(fid)
                && doc.element(iid).is_some_and(|e| e.get_attr("type") == Some("submit"))
        });
        let sub = collect_form_submission(&doc, fid, sub_btn);
        let body = encode_form_urlencoded(&sub.fields);
        let post_resp = broker
            .fetch(
                &sub.action,
                &sub.method,
                &[("Content-Type".into(), "application/x-www-form-urlencoded".into())],
                body.as_bytes(),
                None,
                "",
                true,
            )
            .expect("POST consent");
        let post_html = String::from_utf8_lossy(&post_resp.body).into_owned();
        let post_doc = parse_html_with_scripting(&post_html, true);
        println!(
            "AFTER CONSENT POST -> status={} final={} title={:?} body_len={}",
            post_resp.status,
            post_resp.final_url,
            post_doc.title(),
            post_resp.body.len()
        );
        assert!(post_resp.status < 400, "consent POST failed with status {}", post_resp.status);
    }

    for url in [
        "https://www.google.com/",
        "https://duckduckgo.com/",
        "https://en.wikipedia.org/wiki/Rust",
    ] {
        let resp = broker.fetch(url, "GET", &[], &[], None, "", true).unwrap();
        let page = String::from_utf8_lossy(&resp.body).into_owned();
        let mut d = parse_html_with_scripting(&page, true);
        let mut js = JsRuntime::new();
        let mut ok_cnt = 0usize;
        let mut err_cnt = 0usize;
        for sid in d.find_by_tag("script") {
            let typ = d.element(sid).and_then(|e| e.get_attr("type")).unwrap_or("").to_ascii_lowercase();
            if !typ.is_empty() && !typ.contains("javascript") && typ != "module" {
                continue;
            }
            let code = d.text_content(sid);
            if code.trim().is_empty() {
                continue;
            }
            let mut host = JsHost::new(&mut d, resp.final_url.clone());
            match js.eval(&code, &mut host) {
                Ok(_) => ok_cnt += 1,
                Err(e) => {
                    err_cnt += 1;
                    if err_cnt <= 3 {
                        println!("  JS_ERR[{url}]: {e} | snippet={:?}", code.chars().take(100).collect::<String>());
                    }
                }
            }
        }
        println!("JS CHECK {url}: ok={ok_cnt} err={err_cnt}");
    }
}

#[test]
#[ignore]
fn live_fetch_and_render_google_and_ddg() {
    use std::collections::HashMap;
    use tiwut_dom::{compute_styles, parse_html_with_scripting, parse_stylesheet, ua_stylesheet};
    use tiwut_gfx::{Canvas, GlyphCache};
    use tiwut_layout::{build_layout, paint_document};
    use tiwut_net::NetworkBroker;

    let broker = NetworkBroker::default();
    for target in [
        "https://www.google.com/",
        "https://duckduckgo.com/",
        "https://www.bing.com/search?q=rust",
        "https://en.wikipedia.org/wiki/Rust",
        "https://example.com",
    ] {
        let resp = broker.fetch(target, "GET", &[], &[], None, "", true);
        match resp {
            Ok(r) => {
                let ct = r.content_type.to_ascii_lowercase();
                let html = if ct.contains("iso-8859-1") {
                    r.body.iter().map(|&b| b as char).collect::<String>()
                } else {
                    String::from_utf8_lossy(&r.body).into_owned()
                };
                let doc = parse_html_with_scripting(&html, true);
                let mut sheets = Vec::new();
                for sid in doc.find_by_tag("style") {
                    sheets.push(parse_stylesheet(&doc.text_content(sid)));
                }
                if let Ok(base_url) = tiwut_net::Url::parse(&r.final_url) {
                    for lid in doc.find_by_tag("link") {
                        if let Some(el) = doc.element(lid) {
                            let rel = el.get_attr("rel").unwrap_or("").to_ascii_lowercase();
                            if rel.contains("stylesheet") {
                                if let Some(href) = el.get_attr("href") {
                                    if let Ok(resolved) = base_url.resolve(href) {
                                        if let Ok(css_resp) = broker.fetch(&resolved.to_string(), "GET", &[], &[], Some(&base_url.origin()), &base_url.host, false) {
                                            sheets.push(parse_stylesheet(&String::from_utf8_lossy(&css_resp.body)));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                let ua = ua_stylesheet(true);
                let styles = compute_styles(&doc, &ua, &sheets, 1000.0, 700.0, true);
                let mut glyphs = GlyphCache::default();
                let imgs = HashMap::new();
                let lb = build_layout(&doc, &styles, &imgs, &mut glyphs, 1000.0, 700.0);
                let scroll_h = tiwut_layout::document_scroll_height(&lb, &styles);
                let mut buf = vec![0u8; 1000 * 700 * 4];
                let mut canvas = Canvas::new(1000, 700, 1.0, &mut buf);
                let mut svg_cache = HashMap::new();
                paint_document(&mut canvas, &mut glyphs, &doc, &styles, &lb, &imgs, &mut svg_cache, 0.0, true);

                let first = &buf[0..4];
                let non_uniform = buf.chunks_exact(4).filter(|p| *p != first).count();
                let body_txt = doc.body().map(|b| doc.text_content(b)).unwrap_or_default();
                let safe_name: String = target
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                    .collect();
                let out_path = format!(
                    "/Users/tiwut/.gemini/antigravity/brain/697d240f-5a31-4570-880a-c28cf46d0ace/scratch/{safe_name}.png"
                );
                let _ = std::fs::create_dir_all("/Users/tiwut/.gemini/antigravity/brain/697d240f-5a31-4570-880a-c28cf46d0ace/scratch");
                write_bgra_png(&out_path, 1000, 700, &buf);
                println!(
                    "URL={} -> final={} status={} bytes={} title={:?} layout_h={:.1} scroll_h={:.1} non_uniform_px={} body_txt_len={} png={}",
                    target, r.final_url, r.status, r.body.len(), doc.title(), lb.rect.h, scroll_h, non_uniform, body_txt.trim().len(), out_path
                );
                assert!(non_uniform > 100, "rendered page was completely blank for {target}!");
            }
            Err(e) => panic!("fetch failed for {target}: {e}"),
        }
    }
}

fn write_bgra_png(path: &str, w: u32, h: u32, bgra: &[u8]) {
    fn crc32(data: &[u8]) -> u32 {
        let mut c = 0xffff_ffffu32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if (c & 1) != 0 { (c >> 1) ^ 0xedb8_8320 } else { c >> 1 };
            }
        }
        !c
    }
    fn adler32(data: &[u8]) -> u32 {
        let (mut a, mut b) = (1u32, 0u32);
        for &byte in data {
            a = (a + byte as u32) % 65521;
            b = (b + a) % 65521;
        }
        (b << 16) | a
    }
    fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(data);
        let mut crc_in = Vec::with_capacity(4 + data.len());
        crc_in.extend_from_slice(tag);
        crc_in.extend_from_slice(data);
        out.extend_from_slice(&crc32(&crc_in).to_be_bytes());
    }

    let mut raw = Vec::with_capacity((w as usize * 4 + 1) * h as usize);
    for y in 0..h as usize {
        raw.push(0); // filter None
        let row = &bgra[y * w as usize * 4..(y + 1) * w as usize * 4];
        for px in row.chunks_exact(4) {
            raw.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
    }
    let mut zlib = Vec::new();
    zlib.extend_from_slice(&[0x78, 0x01]);
    let chunks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (idx, c) in chunks.iter().enumerate() {
        let last = if idx + 1 == chunks.len() { 1u8 } else { 0u8 };
        zlib.push(last);
        let len = c.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(c);
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = Vec::from(&b"\x89PNG\r\n\x1a\n"[..]);
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &zlib);
    chunk(&mut png, b"IEND", &[]);
    let _ = std::fs::write(path, png);
}

#[test]
#[ignore]
fn live_diagnose_tiwut_org() {
    use std::collections::HashMap;
    use tiwut_dom::{compute_styles, parse_html_with_scripting, parse_stylesheet, ua_stylesheet};
    use tiwut_gfx::{Canvas, GlyphCache};
    use tiwut_js::{JsHost, JsRuntime};
    use tiwut_layout::{build_layout, paint_document};
    use tiwut_net::NetworkBroker;

    let broker = NetworkBroker::default();
    let r = broker
        .fetch("https://tiwut.org", "GET", &[], &[], None, "", true)
        .expect("fetch https://tiwut.org");
    println!(
        "FETCH https://tiwut.org -> status={} final={} ct={} bytes={}",
        r.status,
        r.final_url,
        r.content_type,
        r.body.len()
    );
    let html = String::from_utf8_lossy(&r.body).into_owned();
    let mut doc = parse_html_with_scripting(&html, true);
    println!("TITLE={:?}", doc.title());
    println!("HTML HEAD/BODY SNIPPET:\n{}", html.chars().take(1500).collect::<String>());

    let base_url = tiwut_net::Url::parse(&r.final_url).unwrap();
    let mut sheets = Vec::new();
    for sid in doc.find_by_tag("style") {
        sheets.push(parse_stylesheet(&doc.text_content(sid)));
    }
    for lid in doc.find_by_tag("link") {
        if let Some(el) = doc.element(lid) {
            let rel = el.get_attr("rel").unwrap_or("").to_ascii_lowercase();
            let href = el.get_attr("href").unwrap_or("");
            println!("LINK rel={rel:?} href={href:?}");
            if rel.contains("stylesheet") && !href.is_empty() {
                if let Ok(resolved) = base_url.resolve(href) {
                    match broker.fetch(&resolved.to_string(), "GET", &[], &[], Some(&base_url.origin()), &base_url.host, false) {
                        Ok(css_resp) => {
                            println!("  CSS status={} bytes={}", css_resp.status, css_resp.body.len());
                            sheets.push(parse_stylesheet(&String::from_utf8_lossy(&css_resp.body)));
                        }
                        Err(e) => println!("  CSS ERR: {e}"),
                    }
                }
            }
        }
    }

    let mut js = JsRuntime::new();
    for (idx, sid) in doc.find_by_tag("script").into_iter().enumerate() {
        let typ = doc.element(sid).and_then(|e| e.get_attr("type")).unwrap_or("").to_ascii_lowercase();
        let src = doc.element(sid).and_then(|e| e.get_attr("src")).map(str::to_string);
        if !typ.is_empty() && !typ.contains("javascript") && typ != "module" {
            println!("SCRIPT[{idx}] SKIPPED type={typ:?} src={src:?}");
            continue;
        }
        let code = if let Some(ref s) = src {
            match base_url.resolve(s) {
                Ok(u) => match broker.fetch(&u.to_string(), "GET", &[], &[], Some(&base_url.origin()), &base_url.host, false) {
                    Ok(js_r) => {
                        println!("SCRIPT[{idx}] SRC {u} status={} bytes={}", js_r.status, js_r.body.len());
                        String::from_utf8_lossy(&js_r.body).into_owned()
                    }
                    Err(e) => {
                        println!("SCRIPT[{idx}] SRC {u} FETCH ERR: {e}");
                        continue;
                    }
                },
                Err(e) => {
                    println!("SCRIPT[{idx}] BAD SRC {s}: {e}");
                    continue;
                }
            }
        } else {
            doc.text_content(sid)
        };
        if code.trim().is_empty() {
            continue;
        }
        let mut host = JsHost::new(&mut doc, r.final_url.clone());
        match js.eval(&code, &mut host) {
            Ok(_) => println!("SCRIPT[{idx}] OK (console={:?} nav={:?})", host.console_logs, host.pending_navigations),
            Err(e) => {
                println!("SCRIPT[{idx}] JS ERR: {e}\n  snippet={:?}", code.chars().take(240).collect::<String>());
                if let Some((_, pos_str)) = e.rsplit_once('@') {
                    if let Ok(byte_pos) = pos_str.trim().parse::<usize>() {
                        let s = byte_pos.saturating_sub(140);
                        let epos = (byte_pos + 140).min(code.len());
                        let s = (0..=s).rev().find(|&k| code.is_char_boundary(k)).unwrap_or(0);
                        let epos = (epos..=code.len()).find(|&k| code.is_char_boundary(k)).unwrap_or(code.len());
                        println!("  EXACT SYNTAX CONTEXT @{byte_pos}: {:?}", &code[s..epos]);
                    }
                }
            }
        }
    }
    // Check stage classes before & after DOMContentLoaded + timer ticks
    let base_now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let logs = {
        let mut host = JsHost::new(&mut doc, r.final_url.clone());
        js.dispatch_document_event("DOMContentLoaded", &mut host);
        js.dispatch_document_event("load", &mut host);
        for tick in 0..4 {
            js.tick_timers(base_now + tick * 20, &mut host);
        }
        host.console_logs
    };
    let in_view_cnt = doc.find_by_tag("section").into_iter().filter(|&s| {
        doc.element(s).is_some_and(|e| e.classes.iter().any(|c| c == "in-view"))
    }).count();
    let total_sections = doc.find_by_tag("section").len();
    println!("AFTER DOMContentLoaded+timers: sections_in_view={in_view_cnt}/{total_sections} console={logs:?}");

    let ua = ua_stylesheet(true);
    let styles = compute_styles(&doc, &ua, &sheets, 1280.0, 800.0, true);
    let mut glyphs = GlyphCache::default();
    let mut imgs = HashMap::new();
    for iid in doc.find_by_tag("img") {
        if let Some(raw_src) = doc.element(iid).and_then(|e| e.get_attr("src")).map(str::to_string) {
            if let Ok(resolved) = base_url.resolve(&raw_src) {
                if let Ok(ir) = broker.fetch(&resolved.to_string(), "GET", &[], &[], Some(&base_url.origin()), &base_url.host, false) {
                    if let Some(img) = tiwut_gfx::decode_image(&ir.body, 512, 512) {
                        imgs.insert(raw_src, img);
                    }
                }
            }
        }
    }
    let lb = build_layout(&doc, &styles, &imgs, &mut glyphs, 1280.0, 800.0);
    let scroll_h = tiwut_layout::document_scroll_height(&lb, &styles);
    let mut buf = vec![0u8; 1280 * 800 * 4];
    let mut canvas = Canvas::new(1280, 800, 1.0, &mut buf);
    let mut svg_cache = HashMap::new();
    paint_document(&mut canvas, &mut glyphs, &doc, &styles, &lb, &imgs, &mut svg_cache, 0.0, true);
    let first = &buf[0..4];
    let non_uniform = buf.chunks_exact(4).filter(|p| *p != first).count();
    let body_txt = doc.body().map(|b| doc.text_content(b)).unwrap_or_default();
    let out_path = "/Users/tiwut/.gemini/antigravity/brain/697d240f-5a31-4570-880a-c28cf46d0ace/scratch/tiwut_org.png";
    write_bgra_png(out_path, 1280, 800, &buf);
    for (label, sy) in [
        ("mid", 1500.0f32),
        ("bot", (scroll_h - 800.0).max(0.0)),
    ] {
        let mut sbuf = vec![0u8; 1280 * 800 * 4];
        let mut scanvas = Canvas::new(1280, 800, 1.0, &mut sbuf);
        paint_document(&mut scanvas, &mut glyphs, &doc, &styles, &lb, &imgs, &mut svg_cache, sy, true);
        write_bgra_png(
            &format!("/Users/tiwut/.gemini/antigravity/brain/697d240f-5a31-4570-880a-c28cf46d0ace/scratch/tiwut_org_{label}.png"),
            1280,
            800,
            &sbuf,
        );
    }

    // Test interactive JS clicks: drawer button, AI FAB, and <a href="/os"> SPA navigation
    let drawer_btn = doc.find_by_id("drawer-toggle-btn").expect("drawer-toggle-btn");
    let ai_fab = doc.find_by_id("tiwut-ai-fab").expect("tiwut-ai-fab");
    {
        let mut host = JsHost::new(&mut doc, r.final_url.clone());
        let _ = js.dispatch_node_event(drawer_btn, "click", &mut host);
        let _ = js.dispatch_node_event(ai_fab, "click", &mut host);
    }
    let drawer_open = doc.element(doc.find_by_id("nav-drawer").unwrap()).unwrap().has_class("open");
    let ai_open = doc.element(doc.find_by_id("tiwut-ai-panel").unwrap()).unwrap().has_class("open");
    println!("INTERACTION drawer_open={drawer_open} ai_open={ai_open}");
    assert!(drawer_open && ai_open, "drawer or AI panel did not open on click");

    let os_link = doc
        .find_by_tag("a")
        .into_iter()
        .find(|&a| doc.element(a).and_then(|e| e.get_attr("href")) == Some("/os"))
        .expect("OS link");
    let click_now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let (prevented_os, pending_fetches) = {
        let mut host = JsHost::new(&mut doc, r.final_url.clone());
        let p = js.dispatch_node_event(os_link, "click", &mut host);
        js.tick_timers(click_now + 600, &mut host);
        (p, host.pending_fetches)
    };
    println!("OS LINK CLICK prevented={prevented_os} pending_fetches={}", pending_fetches.len());
    assert!(prevented_os, "SPA click listener did not preventDefault");
    let pf = pending_fetches.into_iter().next().expect("expected SPA fetch for /os");
    let resolved = base_url.resolve(&pf.url).unwrap().to_string();
    let os_r = broker.fetch(&resolved, "GET", &[], &[], Some(&base_url.origin()), &base_url.host, false).unwrap();
    let os_html = String::from_utf8_lossy(&os_r.body).into_owned();
    let mut host = JsHost::new(&mut doc, r.final_url.clone());
    js.resolve_fetch(pf.resolve_promise, os_html, os_r.status, &mut host);
    js.tick_timers(click_now + 1000, &mut host);
    let new_title = host.doc.title();
    let new_logs = host.console_logs.clone();
    println!("SPA FETCH -> title={new_title:?} logs={new_logs:?}");
    assert!(new_title.contains("OS") || new_title != "TIWUT", "expected SPA title update, got {new_title:?}");
    println!(
        "RENDER tiwut.org: layout_h={:.1} scroll_h={:.1} non_uniform_px={} body_txt_len={} body_preview={:?}",
        lb.rect.h,
        scroll_h,
        non_uniform,
        body_txt.split_whitespace().collect::<Vec<_>>().join(" ").len(),
        body_txt.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(400).collect::<String>()
    );
}

#[test]
#[ignore]
fn live_multiprocess_tiwut_org() {
    use tiwut_net::NetworkBroker;

    let (mut parent_sock, child_fd) = UnixIpcSocket::socketpair().expect("socketpair");
    let mut cmd = Command::new(renderer_exe());
    cmd.arg("--ipc-fd").arg("3");
    unsafe {
        cmd.pre_exec(move || UnixIpcSocket::prepare_child_fd(child_fd, 3));
    }
    let mut child = cmd.spawn().expect("spawn sandboxed renderer");
    let broker = NetworkBroker::default();

    let _ = parent_sock.recv_frame_blocking().expect("ready");
    let w = 2560u32;
    let h = 1600u32;
    let frame_bytes = (w * h * 4) as usize;
    let shm = SharedMemory::create(frame_bytes * 2).expect("double-buffer shm create");
    parent_sock
        .send_frame(
            &BrowserToRenderer::SetFramebuffer { width: w, height: h, scale: 2.0 }.encode(),
            Some(shm.fd().as_raw_fd()),
        )
        .expect("send fb");
    parent_sock
        .send_frame(&BrowserToRenderer::SetTheme { dark_mode: true }.encode(), None)
        .expect("send theme");
    parent_sock
        .send_frame(
            &BrowserToRenderer::Navigate { req_id: 1, url: "https://tiwut.org".into() }.encode(),
            None,
        )
        .expect("send nav");

    let mut frame_seq = 0u64;
    let mut done_loading = false;
    let _ = parent_sock.set_nonblocking(true);

    for iter in 0..220 {
        let fd = parent_sock.raw_fd();
        let _ = tiwut_platform::ipc::poll_fds(&[fd], 30);
        while let Ok(Some(f)) = parent_sock.try_recv_frame() {
            match RendererToBrowser::decode(&f.payload).expect("decode") {
                RendererToBrowser::RequestResource {
                    req_id,
                    url,
                    method,
                    headers,
                    body,
                    is_top_level,
                    initiator_origin,
                } => {
                    let init_orig = tiwut_net::Url::parse(&initiator_origin).ok().map(|u| u.origin());
                    let top_host = tiwut_net::Url::parse("https://tiwut.org").map(|u| u.host).unwrap_or_default();
                    match broker.fetch(&url, &method, &headers, &body, init_orig.as_ref(), &top_host, is_top_level) {
                        Ok(r) => {
                            println!("IPC FETCH[{req_id}] {url} -> {} ({} bytes)", r.status, r.body.len());
                            let _ = parent_sock.send_frame(&BrowserToBrowserResp(req_id, r).encode(), None);
                        }
                        Err(e) => {
                            println!("IPC ERR[{req_id}] {url} -> {e}");
                            let _ = parent_sock.send_frame(
                                &BrowserToRenderer::ResourceError { req_id, message: e.to_string() }.encode(),
                                None,
                            );
                        }
                    }
                }
                RendererToBrowser::LoadingChanged { loading, .. } => {
                    if !loading {
                        done_loading = true;
                        let _ = parent_sock.send_frame(&BrowserToRenderer::Tick.encode(), None);
                    }
                }
                RendererToBrowser::TitleChanged(t) => println!("TITLECHANGED: {t:?}"),
                RendererToBrowser::FrameReady { seq, .. } => {
                    frame_seq = seq;
                }
                _ => {}
            }
        }
        if done_loading {
            if iter > 0 {
                let _ = parent_sock.send_frame(&BrowserToRenderer::Tick.encode(), None);
            }
            if frame_seq > 0 && iter >= 12 {
                break;
            }
        }
    }

    let slot0 = ((frame_seq.saturating_sub(1)) % 2) as usize * frame_bytes;
    let out_path = "/Users/tiwut/.gemini/antigravity/brain/697d240f-5a31-4570-880a-c28cf46d0ace/scratch/tiwut_org_real_ipc.png";
    write_bgra_png(out_path, w, h, &shm.as_slice()[slot0..slot0 + frame_bytes]);
    println!("REAL IPC SHM FRAMES={frame_seq} -> {out_path}");
    assert!(frame_seq >= 1, "expected at least 1 rendered SHM frame");

    // Measure scroll speed at Retina 2x in double-buffered SHM and verify zero blank/black flashes
    let t0 = std::time::Instant::now();
    for step in 0..8 {
        let dy = if step % 2 == 0 { -180.0 } else { -12.0 };
        let _ = parent_sock.send_frame(&BrowserToRenderer::Scroll { dx: 0.0, dy }.encode(), None);
        let fd = parent_sock.raw_fd();
        let _ = tiwut_platform::ipc::poll_fds(&[fd], 500);
        while let Ok(Some(f)) = parent_sock.try_recv_frame() {
            if let Ok(RendererToBrowser::FrameReady { seq, .. }) = RendererToBrowser::decode(&f.payload) {
                frame_seq = seq;
            }
        }
        let off = ((frame_seq.saturating_sub(1)) % 2) as usize * frame_bytes;
        let slot_slice = &shm.as_slice()[off..off + frame_bytes];
        let first = &slot_slice[0..4];
        let non_unif = slot_slice.chunks_exact(4).filter(|p| *p != first).count();
        println!("SCROLL step={step} seq={frame_seq} elapsed_ms={} non_uniform={non_unif}", t0.elapsed().as_millis());
        assert!(non_unif > 4000, "scrolled frame went blank/black at step {step}!");
    }
    let off = ((frame_seq.saturating_sub(1)) % 2) as usize * frame_bytes;
    write_bgra_png(
        "/Users/tiwut/.gemini/antigravity/brain/697d240f-5a31-4570-880a-c28cf46d0ace/scratch/tiwut_org_scrolled.png",
        w,
        h,
        &shm.as_slice()[off..off + frame_bytes],
    );
    let _ = parent_sock.send_frame(&BrowserToRenderer::Shutdown.encode(), None);
    let _ = child.wait();
}

#[test]
#[ignore = "hits live Bing endpoints over TLS in sandboxed multiprocess mode"]
fn live_multiprocess_bing_search_and_home() {
    use tiwut_net::NetworkBroker;
    for (url, out_name) in [
        ("https://www.bing.com/search?q=rust", "bing_search_after.png"),
        ("https://www.bing.com/", "bing_home_after.png"),
    ] {
        let (mut parent_sock, child_fd) = UnixIpcSocket::socketpair().expect("socketpair");
        let mut cmd = Command::new(renderer_exe());
        cmd.arg("--ipc-fd").arg("3");
        unsafe {
            cmd.pre_exec(move || UnixIpcSocket::prepare_child_fd(child_fd, 3));
        }
        let mut child = cmd.spawn().expect("spawn sandboxed renderer");
        let broker = NetworkBroker::default();
        let _ = parent_sock.recv_frame_blocking().expect("ready");

        let w = 2560u32;
        let h = 1600u32;
        let frame_bytes = (w * h * 4) as usize;
        let shm = SharedMemory::create(frame_bytes * 2).expect("shm create");
        parent_sock
            .send_frame(
                &BrowserToRenderer::SetFramebuffer { width: w, height: h, scale: 2.0 }.encode(),
                Some(shm.fd().as_raw_fd()),
            )
            .expect("send fb");
        parent_sock
            .send_frame(&BrowserToRenderer::SetTheme { dark_mode: false }.encode(), None)
            .expect("theme");
        parent_sock
            .send_frame(&BrowserToRenderer::Navigate { req_id: 1, url: url.into() }.encode(), None)
            .expect("nav");

        let mut frame_seq = 0u64;
        let mut fetched_imgs = 0usize;
        let mut done_loading = false;
        let _ = parent_sock.set_nonblocking(true);
        let top_host = tiwut_net::Url::parse(url).map(|u| u.host).unwrap_or_default();

        for iter in 0..240 {
            let _ = tiwut_platform::ipc::poll_fds(&[parent_sock.raw_fd()], 35);
            while let Ok(Some(f)) = parent_sock.try_recv_frame() {
                match RendererToBrowser::decode(&f.payload).expect("decode") {
                    RendererToBrowser::RequestResource {
                        req_id,
                        url: rurl,
                        method,
                        headers,
                        body,
                        is_top_level,
                        initiator_origin,
                    } => {
                        let init_orig = tiwut_net::Url::parse(&initiator_origin).ok().map(|u| u.origin());
                        match broker.fetch(&rurl, &method, &headers, &body, init_orig.as_ref(), &top_host, is_top_level) {
                            Ok(r) => {
                                let ct = r.content_type.to_ascii_lowercase();
                                if ct.starts_with("image/") {
                                    fetched_imgs += 1;
                                }
                                let _ = parent_sock.send_frame(&BrowserToBrowserResp(req_id, r).encode(), None);
                            }
                            Err(e) => {
                                let _ = parent_sock.send_frame(
                                    &BrowserToRenderer::ResourceError { req_id, message: e.to_string() }.encode(),
                                    None,
                                );
                            }
                        }
                    }
                    RendererToBrowser::LoadingChanged { loading, .. } => {
                        if !loading {
                            done_loading = true;
                        }
                    }
                    RendererToBrowser::FrameReady { seq, .. } => frame_seq = seq,
                    _ => {}
                }
            }
            if done_loading && frame_seq > 0 && iter >= 25 {
                break;
            }
        }
        let off = ((frame_seq.saturating_sub(1)) % 2) as usize * frame_bytes;
        let out_path = format!("/Users/tiwut/.gemini/antigravity/brain/697d240f-5a31-4570-880a-c28cf46d0ace/scratch/{out_name}");
        write_bgra_png(&out_path, w, h, &shm.as_slice()[off..off + frame_bytes]);
        println!("BING [{url}] frames={frame_seq} imgs_fetched={fetched_imgs} -> {out_path}");
        assert!(frame_seq >= 1, "expected Bing frame for {url}");
        let _ = parent_sock.send_frame(&BrowserToRenderer::Shutdown.encode(), None);
        let _ = child.wait();
    }
}

#[allow(non_snake_case)]
fn BrowserToBrowserResp(req_id: u64, r: tiwut_net::http::HttpResponse) -> BrowserToRenderer {
    BrowserToRenderer::ResourceResponse {
        req_id,
        status: r.status,
        final_url: r.final_url,
        content_type: r.content_type,
        headers: r.headers,
        body: r.body,
        is_tls: r.is_tls,
        tls_verified: r.tls_verified,
    }
}
