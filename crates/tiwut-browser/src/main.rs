mod settings;
mod tab;
mod theme;
mod ui;

use crate::settings::{BrowserSettings, ThemeMode};
use crate::tab::{IpcSender, Tab};
use crate::theme::AdwaitaTheme;
use crate::ui::{apply_custom_button_add, TextFocus, UiHit, UiState, CHROME_H};
use std::collections::HashMap;
use std::os::fd::RawFd;
use std::sync::{mpsc, Arc};
use std::thread;
use tiwut_gfx::{Canvas, DecodedImage, GlyphCache, IconCache};
use tiwut_ipc::{BrowserToRenderer, RendererToBrowser};
use tiwut_net::url::Url;
use tiwut_net::NetworkBroker;
use tiwut_platform::ipc::{poll_fds, UnixIpcSocket, WakePipe};
use tiwut_platform::window::{CursorKind, KeyCode, MouseButton, PlatformWindow, WindowEvent};

enum PollerCmd {
    AddTab(u64, UnixIpcSocket),
    RemoveTab(u64, IpcSender),
}

fn spawn_ipc_poller(
    cmd_rx: mpsc::Receiver<PollerCmd>,
    wake_read_fd: RawFd,
    evt_tx: mpsc::Sender<(u64, RendererToBrowser)>,
    wake_pipe: Arc<WakePipe>,
) {
    thread::spawn(move || {
        let mut sockets: HashMap<u64, UnixIpcSocket> = HashMap::new();
        loop {
            while let Ok(cmd) = cmd_rx.try_recv() {
                match cmd {
                    PollerCmd::AddTab(id, sock) => {
                        sockets.insert(id, sock);
                    }
                    PollerCmd::RemoveTab(id, sender) => {
                        sender.mark_closed();
                        sockets.remove(&id);
                    }
                }
            }

            let mut fds = vec![wake_read_fd];
            let mut ids = Vec::with_capacity(sockets.len());
            for (&id, s) in &sockets {
                fds.push(s.raw_fd());
                ids.push(id);
            }

            let Ok(ready) = poll_fds(&fds, 100) else {
                continue;
            };
            if ready.first().copied().unwrap_or(false) {
                wake_pipe.drain();
            }

            let mut woke_ui = false;
            for (idx, &id) in ids.iter().enumerate() {
                if ready.get(idx + 1).copied().unwrap_or(false) {
                    if let Some(sock) = sockets.get_mut(&id) {
                        loop {
                            match sock.try_recv_frame() {
                                Ok(Some(frame)) => {
                                    if let Ok(msg) = RendererToBrowser::decode(&frame.payload) {
                                        let _ = evt_tx.send((id, msg));
                                        woke_ui = true;
                                    }
                                }
                                Ok(None) => break,
                                Err(_) => break,
                            }
                        }
                    }
                }
            }
            if woke_ui {
                PlatformWindow::wake_ui();
            }
        }
    });
}

fn spawn_network_fetch(
    broker: Arc<NetworkBroker>,
    tab_id: u64,
    sender: IpcSender,
    req_id: u64,
    url: String,
    method: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    is_top_level: bool,
    initiator_origin: String,
    top_site_host: String,
) {
    thread::spawn(move || {
        let orig = if initiator_origin.is_empty() {
            None
        } else {
            Url::parse(&initiator_origin).ok().map(|u| u.origin())
        };
        match broker.fetch(
            &url,
            &method,
            &headers,
            &body,
            orig.as_ref(),
            &top_site_host,
            is_top_level,
        ) {
            Ok(resp) => {
                let _ = tab_id;
                sender.send(
                    &BrowserToRenderer::ResourceResponse {
                        req_id,
                        status: resp.status,
                        final_url: resp.final_url,
                        content_type: resp.content_type,
                        headers: resp.headers,
                        body: resp.body,
                        is_tls: resp.is_tls,
                        tls_verified: resp.tls_verified,
                    },
                    None,
                );
            }
            Err(err) => {
                sender.send(
                    &BrowserToRenderer::ResourceError {
                        req_id,
                        message: err,
                    },
                    None,
                );
            }
        }
    });
}

struct BrowserApp {
    window: PlatformWindow,
    settings: BrowserSettings,
    broker: Arc<NetworkBroker>,
    tabs: Vec<Tab>,
    active_tab: usize,
    next_tab_id: u64,
    ui: UiState,
    glyphs: GlyphCache,
    icons: IconCache,
    fb: Vec<u8>,
    win_w: f32,
    win_h: f32,
    scale: f32,
    poller_tx: mpsc::Sender<PollerCmd>,
    wake_pipe: Arc<WakePipe>,
    needs_redraw: bool,
    cursor_in_viewport: bool,
}

impl BrowserApp {
    fn is_dark(&self) -> bool {
        match self.settings.theme {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => PlatformWindow::system_prefers_dark(),
        }
    }

    fn apply_broker_policy(&self) {
        let mut p = self.broker.policy.lock().unwrap();
        p.block_trackers = self.settings.block_trackers;
        p.block_third_party_cookies = self.settings.block_third_party_cookies;
        p.https_first = self.settings.https_first;
        p.enable_js = self.settings.enable_js;
    }

    fn viewport_px(&self) -> (u32, u32) {
        let w = (self.win_w * self.scale).round().max(1.0) as u32;
        let h = ((self.win_h - CHROME_H).max(1.0) * self.scale).round().max(1.0) as u32;
        (w, h)
    }

    fn open_new_tab(&mut self, url: &str) {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let (vw, vh) = self.viewport_px();
        match Tab::spawn(
            id,
            url,
            vw,
            vh,
            self.scale,
            self.is_dark(),
            self.settings.enable_js,
        ) {
            Ok((tab, sock)) => {
                let _ = self.poller_tx.send(PollerCmd::AddTab(id, sock));
                self.wake_pipe.wake();
                self.tabs.push(tab);
                self.active_tab = self.tabs.len() - 1;
                self.ui.sync_url_from_tab(&self.tabs[self.active_tab]);
                self.window.set_title(&format!("{} — Tiwut", self.tabs[self.active_tab].title));
                self.needs_redraw = true;
            }
            Err(e) => {
                eprintln!("Failed to spawn renderer tab: {e}");
            }
        }
    }

    fn close_tab(&mut self, idx: usize) {
        if self.tabs.len() <= 1 || idx >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(idx);
        let _ = self
            .poller_tx
            .send(PollerCmd::RemoveTab(tab.id, tab.sender.clone()));
        self.wake_pipe.wake();
        drop(tab);
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
        self.ui.sync_url_from_tab(&self.tabs[self.active_tab]);
        self.window.set_title(&format!("{} — Tiwut", self.tabs[self.active_tab].title));
        self.needs_redraw = true;
    }

    fn navigate_active(&mut self, raw_input: &str) {
        let target = Url::from_user_input(raw_input, self.settings.search_engine.template());
        self.ui.focus = TextFocus::None;
        self.ui.search_selected_all = false;
        self.tabs[self.active_tab].navigate(&target);
        self.ui.sync_url_from_tab(&self.tabs[self.active_tab]);
        self.needs_redraw = true;
    }

    fn handle_renderer_msg(&mut self, tab_id: u64, msg: RendererToBrowser) {
        let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };
        let is_active = idx == self.active_tab;
        let tab = &mut self.tabs[idx];
        match msg {
            RendererToBrowser::Ready {
                pid,
                sandbox_active,
                sandbox_mechanism,
            } => {
                tab.sandbox_pid = pid;
                tab.sandbox_active = sandbox_active;
                tab.sandbox_mechanism = sandbox_mechanism;
                self.needs_redraw = true;
            }
            RendererToBrowser::FrameReady { width, height, seq } => {
                tab.snapshot_shm(width, height, seq);
                if is_active {
                    self.needs_redraw = true;
                }
            }
            RendererToBrowser::RequestResource {
                req_id,
                url,
                method,
                headers,
                body,
                is_top_level,
                initiator_origin,
            } => {
                let top_host = Url::parse(&tab.url).map(|u| u.host).unwrap_or_default();
                spawn_network_fetch(
                    self.broker.clone(),
                    tab.id,
                    tab.sender.clone(),
                    req_id,
                    url,
                    method,
                    headers,
                    body,
                    is_top_level,
                    initiator_origin,
                    top_host,
                );
            }
            RendererToBrowser::TitleChanged(title) => {
                tab.title = title;
                if is_active {
                    self.window.set_title(&format!("{} — Tiwut", tab.title));
                }
                let u = tab.url.clone();
                if !u.starts_with("tiwut://") {
                    if self.ui.history.last().is_none_or(|(_, lu)| lu != &u) {
                        self.ui.history.push((tab.title.clone(), u));
                    }
                }
                self.needs_redraw = true;
            }
            RendererToBrowser::UrlChanged {
                url,
                is_tls,
                tls_verified,
            } => {
                tab.url = url;
                tab.is_tls = is_tls;
                tab.tls_verified = tls_verified;
                if is_active {
                    self.ui.sync_url_from_tab(tab);
                }
                self.needs_redraw = true;
            }
            RendererToBrowser::NavigateRequest(url) => {
                tab.navigate(&url);
                if is_active {
                    self.ui.sync_url_from_tab(tab);
                }
                self.needs_redraw = true;
            }
            RendererToBrowser::NavigateForm { url, method, content_type, body } => {
                tab.navigate_form(&url, &method, &content_type, body);
                if is_active {
                    self.ui.sync_url_from_tab(tab);
                }
                self.needs_redraw = true;
            }
            RendererToBrowser::LoadingChanged { loading, progress } => {
                tab.loading = loading;
                tab.progress = progress;
                if is_active {
                    self.needs_redraw = true;
                }
            }
            RendererToBrowser::HoverLink(link) => {
                tab.hover_link = link;
                if is_active {
                    self.needs_redraw = true;
                }
            }
            RendererToBrowser::CursorChanged(c) => {
                if is_active && self.cursor_in_viewport && !self.ui.settings_open {
                    self.window.set_cursor(c);
                }
            }
            RendererToBrowser::FaviconReady { width, height, rgba } => {
                tab.favicon = Some(DecodedImage { width, height, rgba });
                self.needs_redraw = true;
            }
        }
    }

    fn handle_window_event(&mut self, evt: WindowEvent) {
        match evt {
            WindowEvent::Resize { width, height, scale } => {
                self.win_w = width.max(200.0);
                self.win_h = height.max(200.0);
                self.scale = scale.max(1.0);
                let (vw, vh) = self.viewport_px();
                for tab in &mut self.tabs {
                    tab.resize_framebuffer(vw, vh, self.scale);
                }
                self.needs_redraw = true;
            }
            WindowEvent::MouseMove { x, y, .. } => {
                let hit = self.ui.hit_test(x, y);
                if hit != self.ui.hover {
                    self.ui.hover = hit.clone();
                    self.needs_redraw = true;
                }
                if !self.ui.settings_open && !self.ui.history_open && y >= CHROME_H {
                    self.cursor_in_viewport = true;
                    self.tabs[self.active_tab].sender.send(
                        &BrowserToRenderer::MouseMove {
                            x,
                            y: y - CHROME_H,
                        },
                        None,
                    );
                } else {
                    self.cursor_in_viewport = false;
                    let cur = match hit {
                        UiHit::SearchBar
                        | UiHit::FocusHomeUrlInput
                        | UiHit::FocusCustomLabelInput
                        | UiHit::FocusCustomUrlInput => CursorKind::Text,
                        UiHit::HeaderDrag | UiHit::None | UiHit::ModalBackdrop => CursorKind::Default,
                        _ => CursorKind::Pointer,
                    };
                    self.window.set_cursor(cur);
                }
            }
            WindowEvent::MouseDown { button, x, y, .. } => {
                let hit = self.ui.hit_test(x, y);
                if button == MouseButton::Middle {
                    if let UiHit::TabSelect(idx) | UiHit::TabClose(idx) = hit {
                        self.close_tab(idx);
                    }
                    return;
                }
                if button != MouseButton::Left {
                    return;
                }
                self.on_left_click(hit, x, y);
            }
            WindowEvent::MouseUp { button, x, y, .. } => {
                if button == MouseButton::Left && y >= CHROME_H && !self.ui.settings_open {
                    self.tabs[self.active_tab].sender.send(
                        &BrowserToRenderer::MouseUp {
                            button: 1,
                            x,
                            y: y - CHROME_H,
                        },
                        None,
                    );
                }
            }
            WindowEvent::Scroll { x: _, y, dx, dy, .. } => {
                if self.ui.settings_open {
                    self.ui.settings_scroll_y = (self.ui.settings_scroll_y - dy).clamp(0.0, 240.0);
                    self.needs_redraw = true;
                } else if y >= CHROME_H && !self.ui.history_open {
                    self.tabs[self.active_tab]
                        .sender
                        .send(&BrowserToRenderer::Scroll { dx, dy }, None);
                }
            }
            WindowEvent::KeyDown { key, modifiers } => {
                self.on_key_down(key, modifiers);
            }
            WindowEvent::TextInput(text) => {
                self.on_text_input(text);
            }
            WindowEvent::Wake | WindowEvent::KeyUp { .. } | WindowEvent::CloseRequested => {}
        }
    }

    fn on_left_click(&mut self, hit: UiHit, x: f32, y: f32) {
        if !matches!(hit, UiHit::HistoryBtn | UiHit::PopoverNavigate(_) | UiHit::ClearHistory) {
            self.ui.history_open = false;
        }
        match hit {
            UiHit::HeaderDrag => {
                self.ui.focus = TextFocus::None;
                self.window.begin_window_drag();
            }
            UiHit::BackBtn => {
                self.tabs[self.active_tab].go_back();
                self.ui.sync_url_from_tab(&self.tabs[self.active_tab]);
            }
            UiHit::ForwardBtn => {
                self.tabs[self.active_tab].go_forward();
                self.ui.sync_url_from_tab(&self.tabs[self.active_tab]);
            }
            UiHit::HomeBtn => {
                let u = self.settings.home_url.clone();
                self.navigate_active(&u);
            }
            UiHit::ReloadBtn => self.tabs[self.active_tab].reload(),
            UiHit::BookmarkBtn => {
                let t = &self.tabs[self.active_tab];
                if let Some(pos) = self.ui.bookmarks.iter().position(|(_, u)| u == &t.url) {
                    self.ui.bookmarks.remove(pos);
                } else {
                    self.ui.bookmarks.push((t.title.clone(), t.url.clone()));
                }
            }
            UiHit::HistoryBtn => {
                self.ui.history_open = !self.ui.history_open;
            }
            UiHit::CustomBtn(i) => {
                if let Some(cb) = self.settings.custom_buttons.get(i) {
                    let u = cb.url.clone();
                    self.navigate_active(&u);
                }
            }
            UiHit::SearchBar => {
                if self.ui.focus != TextFocus::SearchBar {
                    self.ui.focus = TextFocus::SearchBar;
                    self.ui.search_selected_all = true;
                    self.ui.search_cursor = self.ui.search_text.len();
                } else {
                    self.ui.search_selected_all = false;
                    self.ui.search_cursor = self.ui.search_text.len();
                }
            }
            UiHit::SettingsBtn => {
                self.ui.settings_open = !self.ui.settings_open;
                self.ui.home_url_edit = self.settings.home_url.clone();
                self.ui.focus = TextFocus::None;
            }
            UiHit::TabSelect(i) => {
                if i < self.tabs.len() {
                    self.active_tab = i;
                    self.ui.focus = TextFocus::None;
                    self.ui.sync_url_from_tab(&self.tabs[i]);
                    self.window.set_title(&format!("{} — Tiwut", self.tabs[i].title));
                }
            }
            UiHit::TabClose(i) => self.close_tab(i),
            UiHit::NewTabBtn => {
                let home = self.settings.home_url.clone();
                self.open_new_tab(&home);
            }
            UiHit::Viewport => {
                self.ui.focus = TextFocus::None;
                self.ui.search_selected_all = false;
                self.tabs[self.active_tab].sender.send(
                    &BrowserToRenderer::MouseDown {
                        button: 1,
                        x,
                        y: y - CHROME_H,
                    },
                    None,
                );
            }
            UiHit::ModalBackdrop | UiHit::ModalClose => {
                self.settings.home_url = if self.ui.home_url_edit.trim().is_empty() {
                    "tiwut://newtab".into()
                } else {
                    self.ui.home_url_edit.trim().to_string()
                };
                self.settings.save();
                self.ui.settings_open = false;
                self.ui.focus = TextFocus::None;
            }
            UiHit::ToggleHomeBtn => {
                self.settings.show_home_button = !self.settings.show_home_button;
                self.settings.save();
            }
            UiHit::ToggleReloadBtn => {
                self.settings.show_reload_button = !self.settings.show_reload_button;
                self.settings.save();
            }
            UiHit::ToggleBookmarkBtn => {
                self.settings.show_bookmark_button = !self.settings.show_bookmark_button;
                self.settings.save();
            }
            UiHit::ToggleHistoryBtn => {
                self.settings.show_history_button = !self.settings.show_history_button;
                self.settings.save();
            }
            UiHit::FocusHomeUrlInput => self.ui.focus = TextFocus::HomeUrl,
            UiHit::FocusCustomLabelInput => self.ui.focus = TextFocus::CustomLabel,
            UiHit::FocusCustomUrlInput => self.ui.focus = TextFocus::CustomUrl,
            UiHit::AddCustomBtn => {
                let l = std::mem::take(&mut self.ui.custom_label_edit);
                let u = std::mem::take(&mut self.ui.custom_url_edit);
                apply_custom_button_add(&mut self.settings, &l, &u);
                self.settings.save();
                self.ui.focus = TextFocus::None;
            }
            UiHit::RemoveCustomBtn(idx) => {
                if idx < self.settings.custom_buttons.len() {
                    self.settings.custom_buttons.remove(idx);
                    self.settings.save();
                }
            }
            UiHit::SelectSearchEngine(se) => {
                self.settings.search_engine = se;
                self.settings.save();
            }
            UiHit::SelectTheme(tm) => {
                self.settings.theme = tm;
                self.settings.save();
                let dark = self.is_dark();
                for tab in &self.tabs {
                    tab.sender.send(&BrowserToRenderer::SetTheme { dark_mode: dark }, None);
                }
            }
            UiHit::ToggleBlockTrackers => {
                self.settings.block_trackers = !self.settings.block_trackers;
                self.apply_broker_policy();
                self.settings.save();
            }
            UiHit::ToggleBlockThirdPartyCookies => {
                self.settings.block_third_party_cookies = !self.settings.block_third_party_cookies;
                self.apply_broker_policy();
                self.settings.save();
            }
            UiHit::ToggleHttpsFirst => {
                self.settings.https_first = !self.settings.https_first;
                self.apply_broker_policy();
                self.settings.save();
            }
            UiHit::ToggleEnableJs => {
                self.settings.enable_js = !self.settings.enable_js;
                self.apply_broker_policy();
                self.settings.save();
                for tab in &self.tabs {
                    tab.sender.send(
                        &BrowserToRenderer::SetJsEnabled {
                            enabled: self.settings.enable_js,
                        },
                        None,
                    );
                }
            }
            UiHit::PopoverNavigate(u) => {
                self.ui.history_open = false;
                self.navigate_active(&u);
            }
            UiHit::ClearHistory => {
                self.ui.history.clear();
            }
            UiHit::None => {}
        }
        self.needs_redraw = true;
    }

    fn on_key_down(&mut self, key: KeyCode, mods: tiwut_platform::window::Modifiers) {
        if mods.shortcut_mod() {
            match key {
                KeyCode::T => {
                    let h = self.settings.home_url.clone();
                    self.open_new_tab(&h);
                    return;
                }
                KeyCode::W => {
                    self.close_tab(self.active_tab);
                    return;
                }
                KeyCode::L => {
                    self.ui.settings_open = false;
                    self.ui.focus = TextFocus::SearchBar;
                    self.ui.search_selected_all = true;
                    self.ui.search_cursor = self.ui.search_text.len();
                    self.needs_redraw = true;
                    return;
                }
                KeyCode::R => {
                    self.tabs[self.active_tab].reload();
                    self.needs_redraw = true;
                    return;
                }
                KeyCode::LeftBracket => {
                    self.tabs[self.active_tab].go_back();
                    self.ui.sync_url_from_tab(&self.tabs[self.active_tab]);
                    self.needs_redraw = true;
                    return;
                }
                KeyCode::RightBracket => {
                    self.tabs[self.active_tab].go_forward();
                    self.ui.sync_url_from_tab(&self.tabs[self.active_tab]);
                    self.needs_redraw = true;
                    return;
                }
                KeyCode::Comma => {
                    self.ui.settings_open = !self.ui.settings_open;
                    self.ui.home_url_edit = self.settings.home_url.clone();
                    self.needs_redraw = true;
                    return;
                }
                KeyCode::Num(n) if (1..=9).contains(&n) => {
                    let idx = (n - 1) as usize;
                    if idx < self.tabs.len() {
                        self.active_tab = idx;
                        self.ui.focus = TextFocus::None;
                        self.ui.sync_url_from_tab(&self.tabs[idx]);
                        self.needs_redraw = true;
                    }
                    return;
                }
                KeyCode::A if self.ui.focus == TextFocus::SearchBar => {
                    self.ui.search_selected_all = true;
                    self.needs_redraw = true;
                    return;
                }
                KeyCode::C if self.ui.focus == TextFocus::SearchBar => {
                    PlatformWindow::clipboard_set(&self.ui.search_text);
                    return;
                }
                KeyCode::X if self.ui.focus == TextFocus::SearchBar => {
                    PlatformWindow::clipboard_set(&self.ui.search_text);
                    self.ui.search_text.clear();
                    self.ui.search_cursor = 0;
                    self.ui.search_selected_all = false;
                    self.needs_redraw = true;
                    return;
                }
                KeyCode::V if self.ui.focus != TextFocus::None => {
                    if let Some(clip) = PlatformWindow::clipboard_get() {
                        let clean = clip.replace(['\r', '\n'], "");
                        if self.ui.focus == TextFocus::SearchBar && self.ui.search_selected_all {
                            self.ui.search_text = clean;
                            self.ui.search_cursor = self.ui.search_text.len();
                            self.ui.search_selected_all = false;
                        } else if self.ui.focus == TextFocus::SearchBar {
                            let cur = self.ui.search_cursor.min(self.ui.search_text.len());
                            self.ui.search_text.insert_str(cur, &clean);
                            self.ui.search_cursor = cur + clean.len();
                        } else if let Some(buf) = self.ui.active_text_mut() {
                            buf.push_str(&clean);
                        }
                        self.needs_redraw = true;
                    }
                    return;
                }
                _ => {}
            }
        }

        if key == KeyCode::Escape {
            if self.ui.settings_open {
                self.settings.home_url = self.ui.home_url_edit.trim().to_string();
                self.settings.save();
                self.ui.settings_open = false;
                self.ui.focus = TextFocus::None;
                self.needs_redraw = true;
                return;
            }
            if self.ui.focus != TextFocus::None {
                self.ui.focus = TextFocus::None;
                self.ui.sync_url_from_tab(&self.tabs[self.active_tab]);
                self.needs_redraw = true;
                return;
            }
        }

        if self.ui.focus == TextFocus::SearchBar {
            match key {
                KeyCode::Enter => {
                    let query = self.ui.search_text.clone();
                    self.navigate_active(&query);
                }
                KeyCode::Backspace => {
                    if self.ui.search_selected_all {
                        self.ui.search_text.clear();
                        self.ui.search_cursor = 0;
                        self.ui.search_selected_all = false;
                    } else if self.ui.search_cursor > 0 && !self.ui.search_text.is_empty() {
                        let c = self.ui.search_cursor.min(self.ui.search_text.len());
                        if let Some((prev_i, _)) = self.ui.search_text[..c].char_indices().next_back() {
                            self.ui.search_text.remove(prev_i);
                            self.ui.search_cursor = prev_i;
                        }
                    }
                }
                KeyCode::Left => {
                    self.ui.search_selected_all = false;
                    let c = self.ui.search_cursor.min(self.ui.search_text.len());
                    if let Some((pi, _)) = self.ui.search_text[..c].char_indices().next_back() {
                        self.ui.search_cursor = pi;
                    }
                }
                KeyCode::Right => {
                    self.ui.search_selected_all = false;
                    let c = self.ui.search_cursor.min(self.ui.search_text.len());
                    if c < self.ui.search_text.len() {
                        let ch = self.ui.search_text[c..].chars().next().unwrap();
                        self.ui.search_cursor = c + ch.len_utf8();
                    }
                }
                KeyCode::Home => {
                    self.ui.search_selected_all = false;
                    self.ui.search_cursor = 0;
                }
                KeyCode::End => {
                    self.ui.search_selected_all = false;
                    self.ui.search_cursor = self.ui.search_text.len();
                }
                _ => {}
            }
            self.needs_redraw = true;
            return;
        }

        if self.ui.focus != TextFocus::None {
            if key == KeyCode::Backspace {
                if let Some(buf) = self.ui.active_text_mut() {
                    buf.pop();
                    self.needs_redraw = true;
                }
            } else if key == KeyCode::Enter {
                if self.ui.focus == TextFocus::HomeUrl {
                    self.settings.home_url = self.ui.home_url_edit.trim().to_string();
                    self.settings.save();
                    self.ui.focus = TextFocus::None;
                    self.needs_redraw = true;
                } else if self.ui.focus == TextFocus::CustomLabel || self.ui.focus == TextFocus::CustomUrl {
                    let l = std::mem::take(&mut self.ui.custom_label_edit);
                    let u = std::mem::take(&mut self.ui.custom_url_edit);
                    apply_custom_button_add(&mut self.settings, &l, &u);
                    self.settings.save();
                    self.ui.focus = TextFocus::None;
                    self.needs_redraw = true;
                }
            }
            return;
        }

        // Forward non-shortcut keystrokes to sandboxed page renderer (for web forms / scrolling)
        let raw_code = match key {
            KeyCode::Backspace => 0x33,
            KeyCode::Enter => 0x24,
            _ => 0,
        };
        if key == KeyCode::Down {
            self.tabs[self.active_tab].sender.send(&BrowserToRenderer::Scroll { dx: 0.0, dy: -60.0 }, None);
        } else if key == KeyCode::Up {
            self.tabs[self.active_tab].sender.send(&BrowserToRenderer::Scroll { dx: 0.0, dy: 60.0 }, None);
        } else if key == KeyCode::PageDown || key == KeyCode::Space {
            self.tabs[self.active_tab].sender.send(&BrowserToRenderer::Scroll { dx: 0.0, dy: -360.0 }, None);
        } else if key == KeyCode::PageUp {
            self.tabs[self.active_tab].sender.send(&BrowserToRenderer::Scroll { dx: 0.0, dy: 360.0 }, None);
        } else if raw_code != 0 {
            self.tabs[self.active_tab].sender.send(
                &BrowserToRenderer::KeyDown {
                    key_code: raw_code,
                    shift: mods.shift,
                    ctrl: mods.ctrl,
                    cmd: mods.cmd,
                },
                None,
            );
        }
    }

    fn on_text_input(&mut self, text: String) {
        if self.ui.focus == TextFocus::SearchBar {
            if self.ui.search_selected_all {
                self.ui.search_text = text;
                self.ui.search_cursor = self.ui.search_text.len();
                self.ui.search_selected_all = false;
            } else {
                let c = self.ui.search_cursor.min(self.ui.search_text.len());
                self.ui.search_text.insert_str(c, &text);
                self.ui.search_cursor = c + text.len();
            }
            self.needs_redraw = true;
            return;
        }
        if self.ui.focus != TextFocus::None {
            if let Some(buf) = self.ui.active_text_mut() {
                buf.push_str(&text);
                self.needs_redraw = true;
            }
            return;
        }
        if !self.ui.settings_open {
            self.tabs[self.active_tab]
                .sender
                .send(&BrowserToRenderer::TextInput { text }, None);
        }
    }

    fn render_and_present(&mut self) {
        let px_w = (self.win_w * self.scale).round().max(1.0) as u32;
        let px_h = (self.win_h * self.scale).round().max(1.0) as u32;
        let needed = (px_w as usize) * (px_h as usize) * 4;
        if self.fb.len() != needed {
            self.fb.resize(needed, 0);
        }
        let theme = AdwaitaTheme::for_mode(self.is_dark());
        let mut canvas = Canvas::new(px_w, px_h, self.scale, &mut self.fb);
        self.ui.render(
            &mut canvas,
            &mut self.glyphs,
            &mut self.icons,
            self.win_w,
            self.win_h,
            &self.tabs,
            self.active_tab,
            &self.settings,
            &theme,
        );
        self.window.present_bgra(&self.fb, px_w, px_h);
        self.needs_redraw = false;
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let initial_url = args
        .iter()
        .skip(1)
        .find(|a| !a.starts_with('-'))
        .cloned();

    let settings = BrowserSettings::load();
    let broker = Arc::new(NetworkBroker::default());
    let window = PlatformWindow::create("Tiwut Browser", 1180.0, 760.0);
    let (win_w, win_h, scale) = window.size();

    let (poller_tx, poller_rx) = mpsc::channel::<PollerCmd>();
    let (ipc_evt_tx, ipc_evt_rx) = mpsc::channel::<(u64, RendererToBrowser)>();
    let wake_pipe = Arc::new(WakePipe::new().expect("wake pipe"));
    spawn_ipc_poller(poller_rx, wake_pipe.read_fd(), ipc_evt_tx, wake_pipe.clone());

    let start_url = initial_url.unwrap_or_else(|| settings.home_url.clone());

    let mut app = BrowserApp {
        window,
        settings,
        broker,
        tabs: Vec::new(),
        active_tab: 0,
        next_tab_id: 1,
        ui: UiState::default(),
        glyphs: GlyphCache::default(),
        icons: IconCache::default(),
        fb: Vec::new(),
        win_w,
        win_h,
        scale,
        poller_tx,
        wake_pipe,
        needs_redraw: true,
        cursor_in_viewport: false,
    };
    app.apply_broker_policy();
    app.open_new_tab(&start_url);
    app.render_and_present();

    loop {
        let (events, should_quit) = app.window.poll_events(true);
        if should_quit {
            break;
        }
        let mut pending_scroll_dx = 0.0f32;
        let mut pending_scroll_dy = 0.0f32;
        for evt in events {
            if matches!(evt, WindowEvent::CloseRequested) {
                return;
            }
            if let WindowEvent::Scroll { x: _, y, dx, dy, .. } = evt {
                if !app.ui.settings_open && !app.ui.history_open && y >= CHROME_H {
                    pending_scroll_dx += dx;
                    pending_scroll_dy += dy;
                    continue;
                }
            }
            if pending_scroll_dx.abs() > 0.001 || pending_scroll_dy.abs() > 0.001 {
                app.tabs[app.active_tab].sender.send(
                    &BrowserToRenderer::Scroll {
                        dx: pending_scroll_dx,
                        dy: pending_scroll_dy,
                    },
                    None,
                );
                pending_scroll_dx = 0.0;
                pending_scroll_dy = 0.0;
            }
            app.handle_window_event(evt);
        }
        if pending_scroll_dx.abs() > 0.001 || pending_scroll_dy.abs() > 0.001 {
            app.tabs[app.active_tab].sender.send(
                &BrowserToRenderer::Scroll {
                    dx: pending_scroll_dx,
                    dy: pending_scroll_dy,
                },
                None,
            );
        }
        while let Ok((tab_id, msg)) = ipc_evt_rx.try_recv() {
            app.handle_renderer_msg(tab_id, msg);
        }
        if app.needs_redraw {
            app.render_and_present();
        }
    }
}
