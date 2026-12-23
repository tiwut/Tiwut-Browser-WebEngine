use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::os::fd::RawFd;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};
use tiwut_dom::css::{ComputedStyle, Stylesheet};
use tiwut_dom::dom::{collect_form_submission, encode_form_urlencoded, find_form_for_element, Document, NodeId};
use tiwut_dom::{compute_styles, parse_html, parse_html_with_scripting, parse_stylesheet, ua_stylesheet};
use tiwut_gfx::{decode_image, Canvas, DecodedImage, GlyphCache};
use tiwut_ipc::{BrowserToRenderer, RendererToBrowser};
use tiwut_js::{JsHost, JsRuntime, PendingFetch, PendingNav, PromiseState};
use tiwut_layout::{build_layout, document_scroll_height, hit_test, paint_document, LayoutBox};
use tiwut_net::policy::CspPolicy;
use tiwut_net::url::Url;
use tiwut_platform::fonts::{create_font, shape_text};
use tiwut_platform::ipc::{poll_fds, UnixIpcSocket};
use tiwut_platform::sandbox::enter_renderer_sandbox;
use tiwut_platform::shm::SharedMemory;
use tiwut_platform::window::CursorKind;

#[derive(Clone)]
enum PendingKind {
    Document,
    Stylesheet,
    Script { ordered: bool },
    Image { raw_src: String },
    Favicon,
    JsFetch(Rc<RefCell<PromiseState>>),
}

enum ScriptEntry {
    Inline(String),
    External { req_id: u64, code: Option<String>, failed: bool },
}

struct Renderer {
    sock: UnixIpcSocket,
    shm: Option<SharedMemory>,
    fb_w: u32,
    fb_h: u32,
    scale: f32,
    seq: u64,
    dark_mode: bool,
    js_enabled: bool,

    doc: Document,
    current_url: String,
    parsed_url: Option<Url>,
    base_url: Option<Url>,
    csp: CspPolicy,
    ua_sheet: Stylesheet,
    ext_sheets: Vec<Stylesheet>,
    author_sheets: Vec<Stylesheet>,
    styles: Vec<ComputedStyle>,
    layout: Option<LayoutBox>,
    images: HashMap<String, DecodedImage>,
    svg_cache: HashMap<String, Vec<u8>>,
    glyphs: GlyphCache,
    js: JsRuntime,
    script_queue: VecDeque<ScriptEntry>,
    doc_loaded_fired: bool,

    pending: HashMap<u64, PendingKind>,
    requested_images: HashSet<String>,
    next_req_id: u64,
    scroll_y: f32,
    target_scroll_y: f32,
    max_scroll_y: f32,
    last_hover_link: Option<String>,
    last_cursor: CursorKind,
    dirty_style: bool,
    dirty_layout: bool,
    dirty_paint: bool,
}

impl Renderer {
    fn new(sock: UnixIpcSocket) -> Self {
        let dark_mode = true;
        Self {
            sock,
            shm: None,
            fb_w: 1,
            fb_h: 1,
            scale: 2.0,
            seq: 0,
            dark_mode,
            js_enabled: true,
            doc: parse_html("<html><body></body></html>"),
            current_url: "tiwut://newtab".to_string(),
            parsed_url: Url::parse("tiwut://newtab").ok(),
            base_url: Url::parse("tiwut://newtab").ok(),
            csp: CspPolicy::default(),
            ua_sheet: ua_stylesheet(dark_mode),
            ext_sheets: Vec::new(),
            author_sheets: Vec::new(),
            styles: Vec::new(),
            layout: None,
            images: HashMap::new(),
            svg_cache: HashMap::new(),
            glyphs: GlyphCache::default(),
            js: JsRuntime::new(),
            script_queue: VecDeque::new(),
            doc_loaded_fired: true,
            pending: HashMap::new(),
            requested_images: HashSet::new(),
            next_req_id: 1,
            scroll_y: 0.0,
            target_scroll_y: 0.0,
            max_scroll_y: 0.0,
            last_hover_link: None,
            last_cursor: CursorKind::Default,
            dirty_style: true,
            dirty_layout: true,
            dirty_paint: true,
        }
    }

    fn send(&self, msg: RendererToBrowser) {
        let _ = self.sock.send_frame(&msg.encode(), None);
    }

    fn request_subresource(&mut self, url: &str, kind: PendingKind) -> u64 {
        let req_id = self.next_req_id;
        self.next_req_id += 1;
        let orig = self
            .parsed_url
            .as_ref()
            .map(|u| u.origin().serialize())
            .unwrap_or_default();
        self.pending.insert(req_id, kind);
        self.send(RendererToBrowser::RequestResource {
            req_id,
            url: url.to_string(),
            method: "GET".to_string(),
            headers: Vec::new(),
            body: Vec::new(),
            is_top_level: false,
            initiator_origin: orig,
        });
        req_id
    }

    fn handle_msg(&mut self, msg: BrowserToRenderer, attached_fd: Option<RawFd>) -> bool {
        match msg {
            BrowserToRenderer::SetFramebuffer { width, height, scale } => {
                if let Some(fd) = attached_fd {
                    let size = (width as usize) * (height as usize) * 4;
                    if let Ok(shm) = SharedMemory::from_raw_fd_auto(fd, size) {
                        self.shm = Some(shm);
                        self.fb_w = width.max(1);
                        self.fb_h = height.max(1);
                        self.scale = scale.max(1.0);
                        self.dirty_style = true;
                        self.dirty_layout = true;
                        self.dirty_paint = true;
                    }
                }
            }
            BrowserToRenderer::Resize { width, height, scale } => {
                self.fb_w = width.max(1);
                self.fb_h = height.max(1);
                self.scale = scale.max(1.0);
                self.dirty_style = true;
                self.dirty_layout = true;
                self.dirty_paint = true;
            }
            BrowserToRenderer::Navigate { req_id, url } => {
                self.current_url = url.clone();
                self.parsed_url = Url::parse(&url).ok();
                self.base_url = self.parsed_url.clone();
                self.pending.clear();
                self.requested_images.clear();
                self.script_queue.clear();
                self.pending.insert(req_id, PendingKind::Document);
                self.scroll_y = 0.0;
                self.target_scroll_y = 0.0;
                self.send(RendererToBrowser::LoadingChanged { loading: true, progress: 0.15 });
                self.send(RendererToBrowser::RequestResource {
                    req_id,
                    url,
                    method: "GET".to_string(),
                    headers: Vec::new(),
                    body: Vec::new(),
                    is_top_level: true,
                    initiator_origin: String::new(),
                });
            }
            BrowserToRenderer::NavigateForm { req_id, url, method, content_type, body } => {
                let initiator_origin = self
                    .parsed_url
                    .as_ref()
                    .map(|u| u.origin().serialize())
                    .unwrap_or_default();
                self.current_url = url.clone();
                self.parsed_url = Url::parse(&url).ok();
                self.base_url = self.parsed_url.clone();
                self.pending.clear();
                self.requested_images.clear();
                self.script_queue.clear();
                self.pending.insert(req_id, PendingKind::Document);
                self.scroll_y = 0.0;
                self.target_scroll_y = 0.0;
                self.send(RendererToBrowser::LoadingChanged { loading: true, progress: 0.15 });
                let headers = if content_type.is_empty() {
                    Vec::new()
                } else {
                    vec![("Content-Type".to_string(), content_type)]
                };
                self.send(RendererToBrowser::RequestResource {
                    req_id,
                    url,
                    method,
                    headers,
                    body,
                    is_top_level: true,
                    initiator_origin,
                });
            }
            BrowserToRenderer::Reload => {
                let u = self.current_url.clone();
                let req_id = self.next_req_id;
                self.next_req_id += 1;
                self.handle_msg(BrowserToRenderer::Navigate { req_id, url: u }, None);
            }
            BrowserToRenderer::ResourceResponse {
                req_id,
                status,
                final_url,
                content_type,
                headers,
                body,
                is_tls,
                tls_verified,
            } => {
                let Some(kind) = self.pending.remove(&req_id) else {
                    return true;
                };
                match kind {
                    PendingKind::Document => {
                        self.on_document_loaded(
                            status,
                            &final_url,
                            &content_type,
                            &headers,
                            &body,
                            is_tls,
                            tls_verified,
                        );
                    }
                    PendingKind::Stylesheet => {
                        let css = String::from_utf8_lossy(&body);
                        self.ext_sheets.push(parse_stylesheet(&css));
                        self.rebuild_author_sheets();
                        self.dirty_style = true;
                        self.dirty_layout = true;
                        self.dirty_paint = true;
                    }
                    PendingKind::Script { ordered } => {
                        if self.js_enabled {
                            let code = String::from_utf8_lossy(&body).into_owned();
                            if ordered {
                                for entry in &mut self.script_queue {
                                    if let ScriptEntry::External { req_id: eid, code: slot, .. } = entry {
                                        if *eid == req_id {
                                            *slot = Some(code.clone());
                                            break;
                                        }
                                    }
                                }
                                self.drain_script_queue();
                            } else {
                                self.eval_js(&code);
                            }
                        }
                    }
                    PendingKind::Image { raw_src } => {
                        if let Some(img) = decode_image(&body, 768, 768) {
                            self.images.insert(raw_src, img);
                            self.dirty_layout = true;
                            self.dirty_paint = true;
                        }
                    }
                    PendingKind::Favicon => {
                        if let Some(img) = decode_image(&body, 32, 32) {
                            self.send(RendererToBrowser::FaviconReady {
                                width: img.width,
                                height: img.height,
                                rgba: img.rgba,
                            });
                        }
                    }
                    PendingKind::JsFetch(promise) => {
                        let txt = String::from_utf8_lossy(&body).into_owned();
                        self.sync_js_env();
                        let (dirty, fetches, navs) = {
                            let mut host = JsHost::new(&mut self.doc, self.current_url.clone());
                            self.js.resolve_fetch(promise, txt, status, &mut host);
                            (host.dom_dirty, host.pending_fetches, host.pending_navigations)
                        };
                        self.process_js_side_effects(dirty, fetches, navs);
                    }
                }
                if self.pending.is_empty() {
                    self.send(RendererToBrowser::LoadingChanged { loading: false, progress: 1.0 });
                } else {
                    self.send(RendererToBrowser::LoadingChanged { loading: true, progress: 0.75 });
                }
            }
            BrowserToRenderer::ResourceError { req_id, message } => {
                if let Some(kind) = self.pending.remove(&req_id) {
                    if let PendingKind::Script { ordered: true } = kind {
                        for entry in &mut self.script_queue {
                            if let ScriptEntry::External { req_id: eid, failed, .. } = entry {
                                if *eid == req_id {
                                    *failed = true;
                                    break;
                                }
                            }
                        }
                        self.drain_script_queue();
                    }
                    if matches!(kind, PendingKind::Document) {
                        let safe_msg = escape_html(&message);
                        let safe_url = escape_html(&self.current_url);
                        let err_html = format!(
                            r#"<!DOCTYPE html><html><head><title>Cannot Load Page</title>
                            <style>body {{ font-family: system-ui; max-width: 540px; margin: 72px auto; padding: 0 24px; line-height: 1.6; }}
                            .box {{ padding: 20px 24px; border-radius: 12px; background: rgba(128,128,128,0.1); border: 1px solid rgba(128,128,128,0.2); }}
                            h1 {{ font-size: 20px; margin: 0 0 8px 0; }} code {{ font-family: monospace; font-size: 13px; }}</style>
                            </head><body><div class="box"><h1>Unable to load page</h1><p><code>{safe_url}</code></p><p>{safe_msg}</p></div></body></html>"#
                        );
                        self.on_document_loaded(
                            500,
                            &self.current_url.clone(),
                            "text/html",
                            &[],
                            err_html.as_bytes(),
                            false,
                            false,
                        );
                    }
                    if self.pending.is_empty() {
                        self.send(RendererToBrowser::LoadingChanged { loading: false, progress: 1.0 });
                    }
                }
            }
            BrowserToRenderer::MouseMove { x, y } => {
                if let Some(ref lb) = self.layout {
                    let hit = hit_test(lb, &self.doc, &self.styles, x, y, self.scroll_y);
                    if hit.link_href != self.last_hover_link {
                        self.last_hover_link = hit.link_href.clone();
                        self.send(RendererToBrowser::HoverLink(hit.link_href));
                    }
                    if hit.cursor != self.last_cursor {
                        self.last_cursor = hit.cursor;
                        self.send(RendererToBrowser::CursorChanged(hit.cursor));
                    }
                    if self.doc.hovered != hit.node {
                        self.doc.hovered = hit.node;
                        self.dirty_style = true;
                        self.dirty_layout = true;
                        self.dirty_paint = true;
                    }
                }
            }
            BrowserToRenderer::MouseDown { button, x, y } => {
                if button == 1 {
                    let hit = self
                        .layout
                        .as_ref()
                        .map(|lb| hit_test(lb, &self.doc, &self.styles, x, y, self.scroll_y));
                    if let Some(hit) = hit {
                        self.handle_left_click(hit);
                    }
                }
            }
            BrowserToRenderer::MouseUp { .. } => {
                if self.doc.active.is_some() {
                    self.doc.active = None;
                    self.dirty_style = true;
                    self.dirty_paint = true;
                }
            }
            BrowserToRenderer::Scroll { dx: _, dy } => {
                let next_target = (self.target_scroll_y - dy).clamp(0.0, self.max_scroll_y);
                if (next_target - self.scroll_y).abs() > 0.1 || (next_target - self.target_scroll_y).abs() > 0.1 {
                    self.target_scroll_y = next_target;
                    if dy.abs() < 40.0 {
                        // Trackpad smooth gesture deltas already arrive per-vsync; apply directly.
                        self.scroll_y = next_target;
                    } else {
                        self.step_smooth_scroll();
                    }
                    self.dirty_paint = true;
                }
            }
            BrowserToRenderer::TextInput { text } => {
                if let Some(fid) = self.doc.focused {
                    if self.doc.element(fid).is_some_and(|e| e.tag == "input" || e.tag == "textarea") {
                        let mut val = self.doc.input_value(fid);
                        val.push_str(&text);
                        self.doc.input_values.insert(fid, val);
                        if self.js_enabled {
                            self.dispatch_js_event(fid, "input");
                        }
                        self.dirty_layout = true;
                        self.dirty_paint = true;
                    }
                }
            }
            BrowserToRenderer::KeyDown { key_code, .. } => {
                // Backspace (0x33 macOS) / Enter (0x24, 0x4c)
                if key_code == 0x33 {
                    if let Some(fid) = self.doc.focused {
                        if self.doc.element(fid).is_some_and(|e| e.tag == "input" || e.tag == "textarea") {
                            let mut val = self.doc.input_value(fid);
                            val.pop();
                            self.doc.input_values.insert(fid, val);
                            if self.js_enabled {
                                self.dispatch_js_event(fid, "input");
                            }
                            self.dirty_layout = true;
                            self.dirty_paint = true;
                        }
                    }
                } else if key_code == 0x24 || key_code == 0x4c {
                    if let Some(fid) = self.doc.focused {
                        if self.doc.element(fid).is_some_and(|e| {
                            e.tag == "input"
                                || (e.tag == "textarea"
                                    && (e.get_attr("rows").is_some_and(|r| r.trim() == "1")
                                        || e.get_attr("enterkeyhint").is_some()))
                        }) {
                            if let Some(form_id) = find_form_for_element(&self.doc, fid) {
                                let prevented = self.js_enabled && self.dispatch_js_event(form_id, "submit");
                                if !prevented {
                                    self.submit_form(form_id, None);
                                }
                            }
                        }
                    }
                }
            }
            BrowserToRenderer::SetTheme { dark_mode } => {
                if self.dark_mode != dark_mode {
                    self.dark_mode = dark_mode;
                    self.ua_sheet = ua_stylesheet(dark_mode);
                    self.dirty_style = true;
                    self.dirty_layout = true;
                    self.dirty_paint = true;
                }
            }
            BrowserToRenderer::SetJsEnabled { enabled } => {
                self.js_enabled = enabled;
            }
            BrowserToRenderer::Tick => {
                self.tick_timers();
            }
            BrowserToRenderer::Shutdown => return false,
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn on_document_loaded(
        &mut self,
        _status: u16,
        final_url: &str,
        content_type: &str,
        headers: &[(String, String)],
        body: &[u8],
        is_tls: bool,
        tls_verified: bool,
    ) {
        self.current_url = final_url.to_string();
        self.parsed_url = Url::parse(final_url).ok();
        self.send(RendererToBrowser::UrlChanged {
            url: self.current_url.clone(),
            is_tls,
            tls_verified,
        });

        self.csp = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-security-policy"))
            .map(|(_, v)| CspPolicy::parse(v))
            .unwrap_or_default();

        self.ext_sheets.clear();
        self.author_sheets.clear();
        self.images.clear();
        self.requested_images.clear();
        self.svg_cache.clear();
        self.js = JsRuntime::new();
        self.script_queue.clear();
        self.doc_loaded_fired = false;
        self.scroll_y = 0.0;
        self.target_scroll_y = 0.0;

        let ct_lower = content_type.to_ascii_lowercase();
        let html = decode_text_body(body, &ct_lower);
        if ct_lower.starts_with("image/") {
            let html = format!(
                "<!DOCTYPE html><html><body style='margin:0;display:flex;align-items:center;justify-content:center;min-height:100vh;'><img src='{}'></body></html>",
                escape_html(final_url)
            );
            self.doc = parse_html_with_scripting(&html, self.js_enabled);
            if let Some(img) = decode_image(body, 768, 768) {
                self.images.insert(final_url.to_string(), img);
            }
        } else if !ct_lower.contains("html") && !ct_lower.contains("xml") && !ct_lower.contains("svg") {
            let html = format!(
                "<!DOCTYPE html><html><body><pre style='white-space:pre-wrap;'>{}</pre></body></html>",
                escape_html(&html)
            );
            self.doc = parse_html_with_scripting(&html, self.js_enabled);
        } else {
            self.doc = parse_html_with_scripting(&html, self.js_enabled);
        }

        // Resolve <base href="..."> if declared in document head.
        self.base_url = self.parsed_url.clone();
        if let Some(base_id) = self.doc.find_by_tag("base").into_iter().next() {
            if let Some(href) = self.doc.element(base_id).and_then(|e| e.get_attr("href")) {
                if let Some(orig) = &self.parsed_url {
                    if let Ok(u) = orig.resolve(href) {
                        self.base_url = Some(u);
                    }
                } else if let Ok(u) = Url::parse(href) {
                    self.base_url = Some(u);
                }
            }
        }

        // Gather <style>, <link rel=stylesheet/icon>, <img>, and <script>
        self.rebuild_author_sheets();

        let mut ext_css = Vec::new();
        let mut ext_fav = None;
        for link_id in self.doc.find_by_tag("link") {
            if let Some(el) = self.doc.element(link_id) {
                let rel = el.get_attr("rel").unwrap_or("").to_ascii_lowercase();
                if let Some(href) = el.get_attr("href") {
                    if rel.contains("stylesheet") {
                        ext_css.push(href.to_string());
                    } else if rel.contains("icon") && ext_fav.is_none() {
                        ext_fav = Some(href.to_string());
                    }
                }
            }
        }
        for href in ext_css {
            if let Ok(resolved) = self.resolve_url(&href) {
                if self.csp_allows("style-src", &resolved) {
                    self.request_subresource(&resolved, PendingKind::Stylesheet);
                }
            }
        }
        if let Some(fav) = ext_fav {
            if let Ok(resolved) = self.resolve_url(&fav) {
                self.request_subresource(&resolved, PendingKind::Favicon);
            }
        } else if let Some(u) = &self.parsed_url {
            if u.scheme == "http" || u.scheme == "https" {
                if let Ok(def_ico) = u.resolve("/favicon.ico") {
                    self.request_subresource(&def_ico.to_string(), PendingKind::Favicon);
                }
            }
        }

        self.harvest_media();

        if self.js_enabled {
            let script_nodes = self.doc.find_by_tag("script");
            for sid in script_nodes {
                let (src_attr, typ, is_async) = if let Some(el) = self.doc.element(sid) {
                    (
                        el.get_attr("src").map(|s| s.to_string()),
                        el.get_attr("type").unwrap_or("").to_ascii_lowercase(),
                        el.get_attr("async").is_some(),
                    )
                } else {
                    (None, String::new(), false)
                };
                if !typ.is_empty() && !typ.contains("javascript") && typ != "module" {
                    continue;
                }
                if let Some(src) = src_attr {
                    if let Ok(resolved) = self.resolve_url(&src) {
                        if self.csp_allows("script-src", &resolved) {
                            if is_async {
                                self.request_subresource(&resolved, PendingKind::Script { ordered: false });
                            } else {
                                let req_id = self.request_subresource(&resolved, PendingKind::Script { ordered: true });
                                self.script_queue.push_back(ScriptEntry::External {
                                    req_id,
                                    code: None,
                                    failed: false,
                                });
                            }
                        }
                    }
                } else {
                    let inline = self.doc.text_content(sid);
                    if !inline.trim().is_empty() {
                        self.script_queue.push_back(ScriptEntry::Inline(inline));
                    }
                }
            }
            self.drain_script_queue();
        } else {
            self.doc_loaded_fired = true;
        }

        self.emit_current_title();

        self.dirty_style = true;
        self.dirty_layout = true;
        self.dirty_paint = true;
    }

    fn emit_current_title(&self) {
        let title = {
            let t = self.doc.title();
            if t.is_empty() {
                self.parsed_url
                    .as_ref()
                    .map(|u| if u.host.is_empty() { u.to_string() } else { u.host.clone() })
                    .unwrap_or_else(|| "Tiwut".into())
            } else {
                t
            }
        };
        self.send(RendererToBrowser::TitleChanged(title));
    }

    fn sync_js_env(&mut self) {
        self.js.vw = self.fb_w as f32 / self.scale.max(1.0);
        self.js.vh = self.fb_h as f32 / self.scale.max(1.0);
        self.js.dark_mode = self.dark_mode;
    }

    fn is_scrolling(&self) -> bool {
        (self.target_scroll_y - self.scroll_y).abs() > 0.4
    }

    fn step_smooth_scroll(&mut self) {
        let diff = self.target_scroll_y - self.scroll_y;
        if diff.abs() > 0.4 {
            self.scroll_y = if diff.abs() < 1.2 {
                self.target_scroll_y
            } else {
                self.scroll_y + diff * 0.42
            };
            self.dirty_paint = true;
        }
    }

    fn queue_image_raw(&mut self, raw_src: &str) {
        if self.images.contains_key(raw_src) || !self.requested_images.insert(raw_src.to_string()) {
            return;
        }
        if let Ok(resolved) = self.resolve_url(raw_src) {
            if self.csp_allows("img-src", &resolved) {
                self.request_subresource(
                    &resolved,
                    PendingKind::Image {
                        raw_src: raw_src.to_string(),
                    },
                );
            }
        }
    }

    fn harvest_media(&mut self) {
        let mut raw_srcs = Vec::new();
        for idx in 0..self.doc.nodes.len() {
            let nid = NodeId(idx);
            if let Some(el) = self.doc.element(nid) {
                if el.tag == "img" {
                    if let Some(src) = el.effective_img_src() {
                        raw_srcs.push(src.to_string());
                    }
                } else if let Some(ds) = el.block_media_src() {
                    raw_srcs.push(ds.to_string());
                }
            }
        }
        for raw_src in raw_srcs {
            self.queue_image_raw(&raw_src);
        }
    }

    fn rebuild_author_sheets(&mut self) {
        self.author_sheets.clear();
        self.author_sheets.extend(self.ext_sheets.iter().cloned());
        for st_id in self.doc.find_by_tag("style") {
            let css = self.doc.text_content(st_id);
            if !css.trim().is_empty() {
                self.author_sheets.push(parse_stylesheet(&css));
            }
        }
    }

    fn harvest_style_images(&mut self) {
        let mut urls = Vec::new();
        for st in &self.styles {
            if let Some(ref bg) = st.background_image {
                urls.push(bg.clone());
            }
            if let Some(ref mask) = st.mask_image {
                urls.push(mask.clone());
            }
        }
        for u in urls {
            self.queue_image_raw(&u);
        }
    }

    fn process_js_side_effects(&mut self, dirty: bool, fetches: Vec<PendingFetch>, navs: Vec<PendingNav>) {
        if dirty {
            self.rebuild_author_sheets();
            self.harvest_media();
            self.dirty_style = true;
            self.dirty_layout = true;
            self.dirty_paint = true;
        }
        for pf in fetches {
            if let Ok(resolved) = self.resolve_url(&pf.url) {
                self.request_subresource(&resolved, PendingKind::JsFetch(pf.resolve_promise));
            }
        }
        if let Some(nav) = navs.into_iter().next() {
            let resolved = self.resolve_url(&nav.url).unwrap_or(nav.url);
            if nav.method.eq_ignore_ascii_case("POST") {
                self.send(RendererToBrowser::NavigateForm {
                    url: resolved,
                    method: nav.method,
                    content_type: nav.content_type,
                    body: nav.body,
                });
            } else {
                self.send(RendererToBrowser::NavigateRequest(resolved));
            }
        }
    }

    fn drain_script_queue(&mut self) {
        while let Some(front) = self.script_queue.front() {
            match front {
                ScriptEntry::Inline(_) => {
                    if let Some(ScriptEntry::Inline(code)) = self.script_queue.pop_front() {
                        self.eval_js(&code);
                    }
                }
                ScriptEntry::External { code: Some(_), .. } => {
                    if let Some(ScriptEntry::External { code: Some(code), .. }) = self.script_queue.pop_front() {
                        self.eval_js(&code);
                    }
                }
                ScriptEntry::External { failed: true, .. } => {
                    self.script_queue.pop_front();
                }
                ScriptEntry::External { code: None, failed: false, .. } => {
                    break;
                }
            }
        }
        if self.script_queue.is_empty() && !self.doc_loaded_fired {
            self.doc_loaded_fired = true;
            self.sync_js_env();
            let (dirty, fetches, navs) = {
                let mut host = JsHost::new(&mut self.doc, self.current_url.clone());
                self.js.dispatch_document_event("DOMContentLoaded", &mut host);
                self.js.dispatch_document_event("load", &mut host);
                (host.dom_dirty, host.pending_fetches, host.pending_navigations)
            };
            self.process_js_side_effects(dirty, fetches, navs);
            self.emit_current_title();
        }
    }

    fn eval_js(&mut self, code: &str) {
        self.sync_js_env();
        let (dirty, fetches, navs) = {
            let mut host = JsHost::new(&mut self.doc, self.current_url.clone());
            let _ = self.js.eval(code, &mut host);
            (host.dom_dirty, host.pending_fetches, host.pending_navigations)
        };
        self.process_js_side_effects(dirty, fetches, navs);
        self.emit_current_title();
        self.dirty_style = true;
        self.dirty_layout = true;
        self.dirty_paint = true;
    }

    fn dispatch_js_event(&mut self, target: NodeId, event_name: &str) -> bool {
        self.sync_js_env();
        let (prevented, dirty, fetches, navs) = {
            let mut host = JsHost::new(&mut self.doc, self.current_url.clone());
            let p = self.js.dispatch_node_event(target, event_name, &mut host);
            (p, host.dom_dirty, host.pending_fetches, host.pending_navigations)
        };
        self.process_js_side_effects(dirty, fetches, navs);
        prevented
    }

    fn tick_timers(&mut self) {
        if !self.js_enabled || self.js.timers.is_empty() {
            return;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        self.sync_js_env();
        let (dirty, fetches, navs) = {
            let mut host = JsHost::new(&mut self.doc, self.current_url.clone());
            self.js.tick_timers(now, &mut host);
            (host.dom_dirty, host.pending_fetches, host.pending_navigations)
        };
        self.process_js_side_effects(dirty, fetches, navs);
    }

    fn handle_left_click(&mut self, hit: tiwut_layout::HitResult) {
        self.doc.active = hit.node;
        let mut target_opt = hit.clickable.or(hit.node);

        // If user clicked inside a `<label>`, redirect activation to its associated form control.
        if let Some(t) = target_opt {
            if self.doc.element(t).is_some_and(|e| e.tag == "label") {
                let for_attr = self.doc.element(t).and_then(|e| e.get_attr("for")).map(|s| s.to_string());
                if let Some(fid) = for_attr {
                    if let Some(control) = self.doc.find_by_id(&fid) {
                        target_opt = Some(control);
                    }
                } else {
                    let mut stack = self.doc.children(t);
                    stack.reverse();
                    while let Some(c) = stack.pop() {
                        if self.doc.element(c).is_some_and(|e| matches!(e.tag.as_str(), "input" | "select" | "textarea" | "button")) {
                            target_opt = Some(c);
                            break;
                        }
                        let mut ch = self.doc.children(c);
                        ch.reverse();
                        stack.extend(ch);
                    }
                }
            }
        }

        self.doc.focused = target_opt;
        let mut changed_control = false;

        if let Some(target) = target_opt {
            if let Some(el) = self.doc.element(target).cloned() {
                if el.tag == "input" {
                    let typ = el.get_attr("type").unwrap_or("text").to_ascii_lowercase();
                    if typ == "checkbox" {
                        let prev = self.doc.is_checked(target);
                        self.doc.checked_nodes.insert(target, !prev);
                        changed_control = true;
                    } else if typ == "radio" {
                        let rname = el.get_attr("name").unwrap_or("").to_string();
                        if !rname.is_empty() {
                            let scope = find_form_for_element(&self.doc, target).unwrap_or(self.doc.root);
                            for cand in self.doc.find_by_tag("input") {
                                if let Some(cel) = self.doc.element(cand) {
                                    if cel.get_attr("type").is_some_and(|t| t.eq_ignore_ascii_case("radio"))
                                        && cel.get_attr("name") == Some(rname.as_str())
                                        && (scope == self.doc.root || find_form_for_element(&self.doc, cand) == Some(scope))
                                    {
                                        self.doc.checked_nodes.insert(cand, cand == target);
                                    }
                                }
                            }
                        } else {
                            self.doc.checked_nodes.insert(target, true);
                        }
                        changed_control = true;
                    }
                } else if el.tag == "select" {
                    let opts = self.doc.find_select_options(target);
                    if !opts.is_empty() {
                        let cur_val = self.doc.input_value(target);
                        let cur_idx = opts.iter().position(|(_, v)| v == &cur_val).unwrap_or(0);
                        let next_idx = (cur_idx + 1) % opts.len();
                        self.doc.input_values.insert(target, opts[next_idx].1.clone());
                        changed_control = true;
                    }
                }
            }
        }

        let prevented = if self.js_enabled {
            if let Some(target) = target_opt {
                let p = self.dispatch_js_event(target, "click");
                if changed_control {
                    self.dispatch_js_event(target, "change");
                }
                p
            } else {
                false
            }
        } else {
            false
        };

        if !prevented {
            let mut handled_submit = false;
            if let Some(target) = target_opt {
                if let Some(el) = self.doc.element(target) {
                    let typ = el.get_attr("type").unwrap_or("").to_ascii_lowercase();
                    let is_submit = (el.tag == "button" && !matches!(typ.as_str(), "button" | "reset"))
                        || (el.tag == "input" && matches!(typ.as_str(), "submit" | "image"));
                    let is_reset = (el.tag == "button" || el.tag == "input") && typ == "reset";
                    if is_submit {
                        if let Some(form_id) = find_form_for_element(&self.doc, target) {
                            let form_prevented = self.js_enabled && self.dispatch_js_event(form_id, "submit");
                            if !form_prevented {
                                self.submit_form(form_id, Some(target));
                            }
                            handled_submit = true;
                        }
                    } else if is_reset {
                        if let Some(form_id) = find_form_for_element(&self.doc, target) {
                            for cid in self.doc.find_by_tag("input").into_iter().chain(self.doc.find_by_tag("textarea")) {
                                if find_form_for_element(&self.doc, cid) == Some(form_id) {
                                    self.doc.input_values.remove(&cid);
                                    self.doc.checked_nodes.remove(&cid);
                                }
                            }
                            handled_submit = true;
                        }
                    }
                }
            }

            if !handled_submit {
                if let Some(href) = hit.link_href {
                    let href_trim = href.trim();
                    if let Some(js_code) = href_trim.strip_prefix("javascript:").or_else(|| href_trim.strip_prefix("JAVASCRIPT:")) {
                        if self.js_enabled {
                            let decoded = percent_decode_str(js_code);
                            self.eval_js(&decoded);
                        }
                    } else if href_trim == "#" {
                        self.scroll_y = 0.0;
                        self.target_scroll_y = 0.0;
                    } else if let Some(frag) = href_trim.strip_prefix('#') {
                        if let Some(anchor) = self.doc.find_by_id(frag) {
                            if let (Some(lb), Some(y)) = (&self.layout, None::<f32>) {
                                let _ = (lb, y);
                            }
                            if let Some(ref lb) = self.layout {
                                if let Some(ay) = find_box_top(lb, anchor) {
                                    self.scroll_y = ay.clamp(0.0, self.max_scroll_y);
                                    self.target_scroll_y = self.scroll_y;
                                }
                            }
                        }
                    } else if let Ok(next) = self.resolve_url(href_trim) {
                        self.send(RendererToBrowser::NavigateRequest(next));
                    }
                }
            }
        }

        self.dirty_style = true;
        self.dirty_layout = true;
        self.dirty_paint = true;
    }

    fn submit_form(&self, form_id: NodeId, submitter: Option<NodeId>) {
        let sub = collect_form_submission(&self.doc, form_id, submitter);
        let raw_action = if sub.action.is_empty() {
            self.current_url.clone()
        } else {
            sub.action
        };
        let base_action = self
            .resolve_url(&raw_action)
            .unwrap_or_else(|_| self.current_url.clone());
        let encoded = encode_form_urlencoded(&sub.fields);

        if sub.method == "POST" {
            self.send(RendererToBrowser::NavigateForm {
                url: base_action,
                method: "POST".to_string(),
                content_type: "application/x-www-form-urlencoded".to_string(),
                body: encoded.into_bytes(),
            });
        } else {
            let target = if let Ok(mut u) = Url::parse(&base_action) {
                u.fragment = None;
                if !encoded.is_empty() {
                    u.query = Some(encoded);
                }
                u.to_string()
            } else if encoded.is_empty() {
                base_action
            } else {
                format!("{base_action}?{encoded}")
            };
            self.send(RendererToBrowser::NavigateRequest(target));
        }
    }

    fn resolve_url(&self, reference: &str) -> Result<String, &'static str> {
        if let Some(base) = self.base_url.as_ref().or(self.parsed_url.as_ref()) {
            Ok(base.resolve(reference)?.to_string())
        } else {
            Ok(reference.to_string())
        }
    }

    fn csp_allows(&self, directive: &str, url_str: &str) -> bool {
        let (Ok(u), Some(base)) = (Url::parse(url_str), &self.parsed_url) else {
            return true;
        };
        self.csp.allows(directive, &u, &base.origin())
    }

    fn render_if_dirty(&mut self) {
        if !(self.dirty_style || self.dirty_layout || self.dirty_paint) || self.shm.is_none() {
            return;
        }
        let vw = self.fb_w as f32 / self.scale;
        let vh = self.fb_h as f32 / self.scale;

        if self.dirty_style {
            self.styles = compute_styles(
                &self.doc,
                &self.ua_sheet,
                &self.author_sheets,
                vw,
                vh,
                self.dark_mode,
            );
            self.harvest_style_images();
            self.dirty_style = false;
            self.dirty_layout = true;
        }
        if self.dirty_layout {
            let lb = build_layout(&self.doc, &self.styles, &self.images, &mut self.glyphs, vw, vh);
            self.max_scroll_y = (document_scroll_height(&lb, &self.styles) - vh).max(0.0);
            self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll_y);
            self.target_scroll_y = self.target_scroll_y.clamp(0.0, self.max_scroll_y);
            self.layout = Some(lb);
            self.dirty_layout = false;
            self.dirty_paint = true;
        }
        if self.dirty_paint {
            let mut painted_seq = None;
            if let (Some(lb), Some(shm)) = (&self.layout, &mut self.shm) {
                let expected = (self.fb_w as usize) * (self.fb_h as usize) * 4;
                let next_seq = self.seq + 1;
                let slot = ((next_seq - 1) % 2) as usize;
                let buf = shm.as_mut_slice();
                if buf.len() >= expected {
                    let off = if buf.len() >= expected * 2 { slot * expected } else { 0 };
                    let mut canvas = Canvas::new(self.fb_w, self.fb_h, self.scale, &mut buf[off..off + expected]);
                    paint_document(
                        &mut canvas,
                        &mut self.glyphs,
                        &self.doc,
                        &self.styles,
                        lb,
                        &self.images,
                        &mut self.svg_cache,
                        self.scroll_y,
                        self.dark_mode,
                    );
                    self.seq = next_seq;
                    painted_seq = Some(next_seq);
                }
            }
            if let Some(seq) = painted_seq {
                self.send(RendererToBrowser::FrameReady {
                    width: self.fb_w,
                    height: self.fb_h,
                    seq,
                });
            }
            self.dirty_paint = false;
        }
    }
}

fn decode_text_body(body: &[u8], ct_lower: &str) -> String {
    if ct_lower.contains("iso-8859-1")
        || ct_lower.contains("latin1")
        || ct_lower.contains("windows-1252")
    {
        return body.iter().map(|&b| b as char).collect();
    }
    String::from_utf8_lossy(body).into_owned()
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn find_box_top(lb: &LayoutBox, target: NodeId) -> Option<f32> {
    if lb.node == Some(target) {
        return Some(lb.rect.y);
    }
    for ch in &lb.children {
        if let Some(y) = find_box_top(ch, target) {
            return Some(y);
        }
    }
    None
}

fn percent_decode_str(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn run_sandbox_self_test() -> Result<(), String> {
    let status = enter_renderer_sandbox().map_err(|e| format!("enter sandbox: {e}"))?;
    if !status.active {
        return Err("sandbox did not report active".into());
    }
    if std::fs::write("/tmp/tiwut_sandbox_probe.txt", b"blocked").is_ok() {
        return Err("sandbox failed to block file write".into());
    }
    if std::net::TcpStream::connect("127.0.0.1:80").is_ok() {
        return Err("sandbox failed to block network socket".into());
    }
    // Verify CoreText font shaping & SHM mmap continue working inside sandbox.
    let f = create_font("system-ui", 16.0, 400, false);
    let (glyphs, _) = shape_text(f, "Sandbox OK");
    if glyphs.is_empty() {
        return Err("CoreText shaping failed inside sandbox".into());
    }
    println!("SANDBOX_SELF_TEST_OK: {}", status.mechanism);
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--self-test-sandbox") {
        if let Err(e) = run_sandbox_self_test() {
            eprintln!("SANDBOX_SELF_TEST_FAIL: {e}");
            std::process::exit(2);
        }
        return;
    }

    let mut ipc_fd: RawFd = 3;
    for w in args.windows(2) {
        if w[0] == "--ipc-fd" {
            if let Ok(fd) = w[1].parse::<RawFd>() {
                ipc_fd = fd;
            }
        }
    }

    let sb = enter_renderer_sandbox();
    let (sb_active, sb_mech) = match &sb {
        Ok(s) => (s.active, s.mechanism.to_string()),
        Err(e) => (false, format!("sandbox-error: {e}")),
    };

    let sock = UnixIpcSocket::from_raw_fd(ipc_fd);
    let _ = sock.set_nonblocking(true);
    let mut renderer = Renderer::new(sock);

    renderer.send(RendererToBrowser::Ready {
        pid: std::process::id(),
        sandbox_active: sb_active,
        sandbox_mechanism: sb_mech,
    });

    loop {
        let fd = renderer.sock.raw_fd();
        let timeout = if !renderer.js.timers.is_empty() || renderer.is_scrolling() { 12 } else { 250 };
        let _ = poll_fds(&[fd], timeout);

        let mut running = true;
        loop {
            match renderer.sock.try_recv_frame() {
                Ok(Some(frame)) => {
                    if let Ok(msg) = BrowserToRenderer::decode(&frame.payload) {
                        if !renderer.handle_msg(msg, frame.attached_fd) {
                            running = false;
                            break;
                        }
                    }
                }
                Ok(None) => break,
                Err(_) => {
                    running = false;
                    break;
                }
            }
        }
        if !running {
            break;
        }
        renderer.tick_timers();
        renderer.step_smooth_scroll();
        renderer.render_if_dirty();
    }
}
