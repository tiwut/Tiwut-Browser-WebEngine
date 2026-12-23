use crate::settings::{BrowserSettings, CustomUrlButton, SearchEngine, ThemeMode};
use crate::tab::Tab;
use crate::theme::AdwaitaTheme;
use tiwut_gfx::{Canvas, Color, GlyphCache, IconCache, IconId, Rect};
use tiwut_platform::fonts::create_font;

pub const HEADER_H: f32 = 46.0;
pub const TABBAR_H: f32 = 36.0;
pub const CHROME_H: f32 = HEADER_H + TABBAR_H;

#[derive(Debug, Clone, PartialEq)]
pub enum UiHit {
    None,
    HeaderDrag,
    BackBtn,
    ForwardBtn,
    HomeBtn,
    ReloadBtn,
    BookmarkBtn,
    HistoryBtn,
    CustomBtn(usize),
    SearchBar,
    SettingsBtn,
    TabSelect(usize),
    TabClose(usize),
    NewTabBtn,
    Viewport,
    // Settings Modal
    ModalBackdrop,
    ModalClose,
    ToggleHomeBtn,
    ToggleReloadBtn,
    ToggleBookmarkBtn,
    ToggleHistoryBtn,
    FocusHomeUrlInput,
    FocusCustomLabelInput,
    FocusCustomUrlInput,
    AddCustomBtn,
    RemoveCustomBtn(usize),
    SelectSearchEngine(SearchEngine),
    SelectTheme(ThemeMode),
    ToggleBlockTrackers,
    ToggleBlockThirdPartyCookies,
    ToggleHttpsFirst,
    ToggleEnableJs,
    // Popovers
    PopoverNavigate(String),
    ClearHistory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextFocus {
    None,
    SearchBar,
    HomeUrl,
    CustomLabel,
    CustomUrl,
}

pub struct UiState {
    pub hover: UiHit,
    pub focus: TextFocus,
    pub search_text: String,
    pub search_cursor: usize,
    pub search_selected_all: bool,

    pub settings_open: bool,
    pub settings_scroll_y: f32,
    pub history_open: bool,
    pub bookmarks: Vec<(String, String)>,
    pub history: Vec<(String, String)>,

    pub home_url_edit: String,
    pub custom_label_edit: String,
    pub custom_url_edit: String,

    pub hit_regions: Vec<(Rect, UiHit)>,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            hover: UiHit::None,
            focus: TextFocus::None,
            search_text: String::new(),
            search_cursor: 0,
            search_selected_all: false,
            settings_open: false,
            settings_scroll_y: 0.0,
            history_open: false,
            bookmarks: Vec::new(),
            history: Vec::new(),
            home_url_edit: "tiwut://newtab".to_string(),
            custom_label_edit: String::new(),
            custom_url_edit: String::new(),
            hit_regions: Vec::new(),
        }
    }
}

impl UiState {
    pub fn sync_url_from_tab(&mut self, tab: &Tab) {
        if self.focus != TextFocus::SearchBar {
            self.search_text = if tab.url == "tiwut://newtab" {
                String::new()
            } else {
                tab.url.clone()
            };
            self.search_cursor = self.search_text.len();
            self.search_selected_all = false;
        }
    }

    pub fn active_text_mut(&mut self) -> Option<&mut String> {
        match self.focus {
            TextFocus::SearchBar => Some(&mut self.search_text),
            TextFocus::HomeUrl => Some(&mut self.home_url_edit),
            TextFocus::CustomLabel => Some(&mut self.custom_label_edit),
            TextFocus::CustomUrl => Some(&mut self.custom_url_edit),
            TextFocus::None => None,
        }
    }

    pub fn hit_test(&self, x: f32, y: f32) -> UiHit {
        for (r, hit) in self.hit_regions.iter().rev() {
            if r.contains(x, y) {
                return hit.clone();
            }
        }
        if y < HEADER_H {
            UiHit::HeaderDrag
        } else if y >= CHROME_H {
            UiHit::Viewport
        } else {
            UiHit::None
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        canvas: &mut Canvas<'_>,
        glyphs: &mut GlyphCache,
        icons: &mut IconCache,
        win_w: f32,
        win_h: f32,
        tabs: &[Tab],
        active_idx: usize,
        settings: &BrowserSettings,
        theme: &AdwaitaTheme,
    ) {
        self.hit_regions.clear();
        let active_tab = &tabs[active_idx];

        // 1. Viewport (Active Tab Sandboxed SHM Frame)
        let vp_y = CHROME_H;
        let vp_h = (win_h - vp_y).max(1.0);
        canvas.fill_rect(Rect::new(0.0, vp_y, win_w, vp_h), theme.view_bg);
        if !active_tab.frame_copy.is_empty() && active_tab.fb_w > 0 && active_tab.fb_h > 0 {
            blit_bgra_viewport(canvas, active_tab, vp_y);
        }

        // Subtle floating bottom-left link tooltip ONLY when hovering a link (zero banners).
        if let Some(ref href) = active_tab.hover_link {
            let font = create_font("system-ui", 11.5, 400, false);
            let label = ellipsize(glyphs, font, href, (win_w * 0.6).min(460.0));
            let (tw, fm) = glyphs.measure(font, &label);
            let pill_w = tw + 18.0;
            let pill_h = 24.0;
            let pill = Rect::new(8.0, win_h - pill_h - 8.0, pill_w, pill_h);
            canvas.fill_rounded_rect(pill, [7.0; 4], theme.card_bg.with_alpha(238));
            canvas.stroke_rounded_rect(pill, [7.0; 4], 1.0, theme.border);
            let by = pill.y + (pill_h - (fm.ascent + fm.descent)) * 0.5 + fm.ascent;
            canvas.draw_text(glyphs, font, &label, pill.x + 9.0, by, theme.text_dim);
        }

        // 2. GTK4 HeaderBar
        canvas.fill_rect(Rect::new(0.0, 0.0, win_w, HEADER_H), theme.header_bg);
        canvas.fill_rect(Rect::new(0.0, HEADER_H - 1.0, win_w, 1.0), theme.border);

        #[cfg(target_os = "macos")]
        let mut x = 78.0f32;
        #[cfg(not(target_os = "macos"))]
        let mut x = 10.0f32;

        let btn_y = (HEADER_H - 32.0) * 0.5;
        let btn_sz = 32.0f32;

        // Default Back & Forward buttons
        let back_rect = Rect::new(x, btn_y, btn_sz, btn_sz);
        self.draw_icon_button(
            canvas,
            icons,
            back_rect,
            IconId::Back,
            active_tab.can_go_back(),
            self.hover == UiHit::BackBtn,
            false,
            theme,
        );
        self.hit_regions.push((back_rect, UiHit::BackBtn));
        x += btn_sz + 4.0;

        let fwd_rect = Rect::new(x, btn_y, btn_sz, btn_sz);
        self.draw_icon_button(
            canvas,
            icons,
            fwd_rect,
            IconId::Forward,
            active_tab.can_go_forward(),
            self.hover == UiHit::ForwardBtn,
            false,
            theme,
        );
        self.hit_regions.push((fwd_rect, UiHit::ForwardBtn));
        x += btn_sz + 6.0;

        // Optional Custom Toolbar Buttons (ALL OFF by default!)
        if settings.show_home_button {
            let r = Rect::new(x, btn_y, btn_sz, btn_sz);
            self.draw_icon_button(canvas, icons, r, IconId::Home, true, self.hover == UiHit::HomeBtn, false, theme);
            self.hit_regions.push((r, UiHit::HomeBtn));
            x += btn_sz + 4.0;
        }
        if settings.show_reload_button {
            let r = Rect::new(x, btn_y, btn_sz, btn_sz);
            let icon = if active_tab.loading { IconId::Stop } else { IconId::Reload };
            self.draw_icon_button(canvas, icons, r, icon, true, self.hover == UiHit::ReloadBtn, false, theme);
            self.hit_regions.push((r, UiHit::ReloadBtn));
            x += btn_sz + 4.0;
        }
        if settings.show_bookmark_button {
            let r = Rect::new(x, btn_y, btn_sz, btn_sz);
            let is_bm = self.bookmarks.iter().any(|(_, u)| u == &active_tab.url);
            let icon = if is_bm { IconId::BookmarkFilled } else { IconId::Bookmark };
            self.draw_icon_button(canvas, icons, r, icon, true, self.hover == UiHit::BookmarkBtn, is_bm, theme);
            self.hit_regions.push((r, UiHit::BookmarkBtn));
            x += btn_sz + 4.0;
        }
        if settings.show_history_button {
            let r = Rect::new(x, btn_y, btn_sz, btn_sz);
            self.draw_icon_button(canvas, icons, r, IconId::History, true, self.hover == UiHit::HistoryBtn, self.history_open, theme);
            self.hit_regions.push((r, UiHit::HistoryBtn));
            x += btn_sz + 4.0;
        }
        for (idx, cb) in settings.custom_buttons.iter().enumerate() {
            let font = create_font("system-ui", 12.5, 500, false);
            let (tw, fm) = glyphs.measure(font, &cb.label);
            let pw = (tw + 18.0).clamp(44.0, 120.0);
            let r = Rect::new(x, btn_y + 2.0, pw, 28.0);
            let hovered = self.hover == UiHit::CustomBtn(idx);
            canvas.fill_rounded_rect(r, [8.0; 4], if hovered { theme.hover_bg } else { theme.entry_bg });
            canvas.stroke_rounded_rect(r, [8.0; 4], 1.0, theme.border);
            let by = r.y + (r.h - (fm.ascent + fm.descent)) * 0.5 + fm.ascent;
            canvas.draw_text(glyphs, font, &cb.label, r.x + 9.0, by, theme.text);
            self.hit_regions.push((r, UiHit::CustomBtn(idx)));
            x += pw + 4.0;
        }

        // Right-aligned Settings button
        let set_rect = Rect::new(win_w - 42.0, btn_y, btn_sz, btn_sz);
        self.draw_icon_button(
            canvas,
            icons,
            set_rect,
            IconId::Settings,
            true,
            self.hover == UiHit::SettingsBtn,
            self.settings_open,
            theme,
        );
        self.hit_regions.push((set_rect, UiHit::SettingsBtn));

        // Centered Simple Search / URL Bar
        let right_limit = set_rect.x - 10.0;
        let avail_bar = (right_limit - x).max(160.0);
        let bar_w = avail_bar.min(580.0);
        let bar_x = (x + (avail_bar - bar_w) * 0.5).max(x + 4.0);
        let bar_rect = Rect::new(bar_x, btn_y, bar_w, btn_sz);
        self.hit_regions.push((bar_rect, UiHit::SearchBar));

        let bar_focused = self.focus == TextFocus::SearchBar;
        let bar_bg = if bar_focused { theme.entry_focus_bg } else { theme.entry_bg };
        canvas.fill_rounded_rect(bar_rect, [9.0; 4], bar_bg);
        if bar_focused {
            canvas.stroke_rounded_rect(bar_rect, [9.0; 4], 1.6, theme.accent);
        } else {
            canvas.stroke_rounded_rect(bar_rect, [9.0; 4], 1.0, theme.border);
        }

        let (lead_icon, lead_col) = if bar_focused || active_tab.url.starts_with("tiwut://") {
            (IconId::Search, theme.text_dim)
        } else if active_tab.is_tls && active_tab.tls_verified {
            (IconId::ShieldLock, theme.success)
        } else {
            (IconId::Globe, theme.text_dim)
        };
        canvas.draw_icon(
            icons,
            lead_icon,
            Rect::new(bar_rect.x + 9.0, bar_rect.y + 8.0, 16.0, 16.0),
            lead_col,
        );

        let entry_font = create_font("system-ui", 13.5, 400, false);
        let (_, efm) = glyphs.measure(entry_font, "M");
        let text_x = bar_rect.x + 32.0;
        let text_max_w = (bar_rect.w - 44.0).max(20.0);
        let text_by = bar_rect.y + (bar_rect.h - (efm.ascent + efm.descent)) * 0.5 + efm.ascent;

        canvas.push_clip(Rect::new(text_x, bar_rect.y + 2.0, text_max_w, bar_rect.h - 4.0), None);
        if self.search_text.is_empty() && !bar_focused {
            canvas.draw_text(glyphs, entry_font, "Search or enter address", text_x, text_by, theme.text_dim);
        } else {
            if bar_focused && self.search_selected_all && !self.search_text.is_empty() {
                let (tw, _) = glyphs.measure(entry_font, &self.search_text);
                canvas.fill_rounded_rect(
                    Rect::new(text_x - 2.0, bar_rect.y + 6.0, (tw + 4.0).min(text_max_w), bar_rect.h - 12.0),
                    [4.0; 4],
                    theme.accent.with_alpha(95),
                );
            }
            let (full_w, _) = glyphs.measure(entry_font, &self.search_text);
            let scroll_x = if full_w > text_max_w && bar_focused {
                full_w - text_max_w + 4.0
            } else {
                0.0
            };
            canvas.draw_text(glyphs, entry_font, &self.search_text, text_x - scroll_x, text_by, theme.text);
            if bar_focused {
                let prefix = &self.search_text[..self.search_cursor.min(self.search_text.len())];
                let (cx_off, _) = glyphs.measure(entry_font, prefix);
                let caret_x = (text_x + cx_off - scroll_x).clamp(text_x, text_x + text_max_w - 2.0);
                canvas.fill_rect(Rect::new(caret_x, bar_rect.y + 7.0, 1.5, bar_rect.h - 14.0), theme.accent);
            }
        }
        canvas.pop();

        // Integrated minimal loading bar at bottom edge of search bar
        if active_tab.loading {
            let pw = (bar_rect.w - 16.0) * active_tab.progress.clamp(0.08, 1.0);
            canvas.fill_rounded_rect(
                Rect::new(bar_rect.x + 8.0, bar_rect.y + bar_rect.h - 2.5, pw, 2.0),
                [1.0; 4],
                theme.accent,
            );
        }

        // 3. Adwaita Tab Bar (y: HEADER_H .. CHROME_H)
        canvas.fill_rect(Rect::new(0.0, HEADER_H, win_w, TABBAR_H), theme.tabbar_bg);
        canvas.fill_rect(Rect::new(0.0, CHROME_H - 1.0, win_w, 1.0), theme.border);

        let tab_count = tabs.len().max(1);
        let tab_area_w = (win_w - 48.0).max(120.0);
        let tab_w = (tab_area_w / tab_count as f32).clamp(96.0, 224.0);
        let mut tx = 8.0f32;

        for (i, tab) in tabs.iter().enumerate() {
            let tr = Rect::new(tx, HEADER_H + 4.0, tab_w - 4.0, TABBAR_H - 8.0);
            let is_active = i == active_idx;
            let is_hovered = self.hover == UiHit::TabSelect(i) || self.hover == UiHit::TabClose(i);
            if is_active {
                canvas.fill_rounded_rect(tr, [8.0; 4], theme.tab_active_bg);
                canvas.stroke_rounded_rect(tr, [8.0; 4], 1.0, theme.border);
            } else if is_hovered {
                canvas.fill_rounded_rect(tr, [8.0; 4], theme.hover_bg);
            }

            // Tab favicon or custom geometric icon
            let ico_rect = Rect::new(tr.x + 8.0, tr.y + (tr.h - 14.0) * 0.5, 14.0, 14.0);
            if let Some(ref fav) = tab.favicon {
                canvas.draw_image_rgba(ico_rect, fav.width, fav.height, &fav.rgba, [3.0; 4]);
            } else if tab.url.starts_with("tiwut://") {
                canvas.draw_icon(icons, IconId::TiwutMark, ico_rect, theme.accent);
            } else {
                canvas.draw_icon(icons, IconId::Globe, ico_rect, theme.text_dim);
            }

            let tfont = create_font("system-ui", 12.5, if is_active { 500 } else { 400 }, false);
            let (_, tfm) = glyphs.measure(tfont, "M");
            let t_max = (tr.w - 48.0).max(20.0);
            let title_str = ellipsize(glyphs, tfont, &tab.title, t_max);
            let tby = tr.y + (tr.h - (tfm.ascent + tfm.descent)) * 0.5 + tfm.ascent;
            canvas.draw_text(
                glyphs,
                tfont,
                &title_str,
                tr.x + 28.0,
                tby,
                if is_active { theme.text } else { theme.text_dim },
            );

            self.hit_regions.push((tr, UiHit::TabSelect(i)));

            if tabs.len() > 1 && (is_active || is_hovered) {
                let close_r = Rect::new(tr.x + tr.w - 22.0, tr.y + (tr.h - 18.0) * 0.5, 18.0, 18.0);
                if self.hover == UiHit::TabClose(i) {
                    canvas.fill_rounded_rect(close_r, [5.0; 4], theme.hover_bg);
                }
                canvas.draw_icon(
                    icons,
                    IconId::Close,
                    close_r.inset(3.0),
                    if self.hover == UiHit::TabClose(i) { theme.text } else { theme.text_dim },
                );
                self.hit_regions.push((close_r, UiHit::TabClose(i)));
            }

            tx += tab_w;
        }

        let new_tab_r = Rect::new(tx + 2.0, HEADER_H + 5.0, 26.0, 26.0);
        if self.hover == UiHit::NewTabBtn {
            canvas.fill_rounded_rect(new_tab_r, [7.0; 4], theme.hover_bg);
        }
        canvas.draw_icon(icons, IconId::NewTab, new_tab_r.inset(5.0), theme.text_dim);
        self.hit_regions.push((new_tab_r, UiHit::NewTabBtn));

        // 4. Optional History/Bookmarks Popover (if user enabled & clicked)
        if self.history_open && !self.settings_open {
            self.render_history_popover(canvas, glyphs, win_w, theme);
        }

        // 5. Adwaita Settings Modal (if open)
        if self.settings_open {
            self.render_settings_modal(canvas, glyphs, icons, win_w, win_h, active_tab, settings, theme);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_icon_button(
        &self,
        canvas: &mut Canvas<'_>,
        icons: &mut IconCache,
        rect: Rect,
        icon: IconId,
        enabled: bool,
        hovered: bool,
        active: bool,
        theme: &AdwaitaTheme,
    ) {
        if active {
            canvas.fill_rounded_rect(rect, [8.0; 4], theme.active_bg);
        } else if enabled && hovered {
            canvas.fill_rounded_rect(rect, [8.0; 4], theme.hover_bg);
        }
        let col = if !enabled {
            theme.text_dim.with_alpha(90)
        } else if active {
            theme.accent
        } else {
            theme.text
        };
        canvas.draw_icon(icons, icon, rect.inset(7.0), col);
    }

    fn render_history_popover(
        &mut self,
        canvas: &mut Canvas<'_>,
        glyphs: &mut GlyphCache,
        win_w: f32,
        theme: &AdwaitaTheme,
    ) {
        let pop = Rect::new((win_w * 0.25).min(180.0), HEADER_H + 4.0, 340.0, 320.0);
        canvas.draw_box_shadow(pop, [12.0; 4], 0.0, 6.0, 18.0, 0.0, Color::rgba(0, 0, 0, 90));
        canvas.fill_rounded_rect(pop, [12.0; 4], theme.card_bg);
        canvas.stroke_rounded_rect(pop, [12.0; 4], 1.0, theme.border_strong);

        let hfont = create_font("system-ui", 13.5, 600, false);
        canvas.draw_text(glyphs, hfont, "History & Bookmarks", pop.x + 14.0, pop.y + 24.0, theme.text);

        let clr = Rect::new(pop.x + pop.w - 64.0, pop.y + 10.0, 52.0, 22.0);
        canvas.fill_rounded_rect(clr, [6.0; 4], theme.hover_bg);
        let sfont = create_font("system-ui", 11.5, 500, false);
        canvas.draw_text(glyphs, sfont, "Clear", clr.x + 11.0, clr.y + 15.0, theme.text_dim);
        self.hit_regions.push((clr, UiHit::ClearHistory));

        let mut iy = pop.y + 42.0;
        let combined: Vec<(String, String)> = self
            .bookmarks
            .iter()
            .cloned()
            .chain(self.history.iter().rev().take(8).cloned())
            .take(9)
            .collect();

        if combined.is_empty() {
            canvas.draw_text(glyphs, sfont, "No saved pages yet", pop.x + 14.0, iy + 18.0, theme.text_dim);
            return;
        }
        for (title, url) in combined {
            let row = Rect::new(pop.x + 8.0, iy, pop.w - 16.0, 28.0);
            if self.hover == UiHit::PopoverNavigate(url.clone()) {
                canvas.fill_rounded_rect(row, [7.0; 4], theme.hover_bg);
            }
            let lbl = ellipsize(glyphs, sfont, if title.is_empty() { &url } else { &title }, row.w - 16.0);
            canvas.draw_text(glyphs, sfont, &lbl, row.x + 8.0, row.y + 18.0, theme.text);
            self.hit_regions.push((row, UiHit::PopoverNavigate(url)));
            iy += 30.0;
            if iy + 28.0 > pop.y + pop.h {
                break;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_settings_modal(
        &mut self,
        canvas: &mut Canvas<'_>,
        glyphs: &mut GlyphCache,
        icons: &mut IconCache,
        win_w: f32,
        win_h: f32,
        active_tab: &Tab,
        settings: &BrowserSettings,
        theme: &AdwaitaTheme,
    ) {
        let full = Rect::new(0.0, 0.0, win_w, win_h);
        canvas.fill_rect(full, Color::rgba(0, 0, 0, 110));
        self.hit_regions.push((full, UiHit::ModalBackdrop));

        let mw = 548.0f32.min(win_w - 32.0);
        let mh = 656.0f32.min(win_h - 36.0);
        let mx = (win_w - mw) * 0.5;
        let my = (win_h - mh) * 0.5;
        let modal = Rect::new(mx, my, mw, mh);

        canvas.draw_box_shadow(modal, [14.0; 4], 0.0, 10.0, 26.0, 0.0, Color::rgba(0, 0, 0, 120));
        canvas.fill_rounded_rect(modal, [14.0; 4], theme.tabbar_bg);
        canvas.stroke_rounded_rect(modal, [14.0; 4], 1.0, theme.border_strong);
        // Swallow clicks inside modal body
        self.hit_regions.push((modal, UiHit::None));

        // Modal Header
        let title_font = create_font("system-ui", 16.0, 600, false);
        canvas.draw_text(glyphs, title_font, "Settings", mx + 20.0, my + 28.0, theme.text);
        let close_r = Rect::new(mx + mw - 40.0, my + 10.0, 28.0, 28.0);
        if self.hover == UiHit::ModalClose {
            canvas.fill_rounded_rect(close_r, [8.0; 4], theme.hover_bg);
        }
        canvas.draw_icon(icons, IconId::Close, close_r.inset(6.0), theme.text);
        self.hit_regions.push((close_r, UiHit::ModalClose));

        let sec_font = create_font("system-ui", 12.0, 600, false);
        let row_font = create_font("system-ui", 13.0, 400, false);
        let small_font = create_font("system-ui", 11.5, 400, false);

        canvas.push_clip(Rect::new(mx + 12.0, my + 44.0, mw - 24.0, mh - 54.0), None);
        let mut y = my + 50.0 - self.settings_scroll_y;

        // Section 1: Toolbar Custom Buttons
        canvas.draw_text(glyphs, sec_font, "Custom Toolbar Buttons (Off by Default)", mx + 20.0, y + 10.0, theme.text_dim);
        y += 18.0;

        let card1 = Rect::new(mx + 18.0, y, mw - 36.0, 170.0);
        canvas.fill_rounded_rect(card1, [10.0; 4], theme.card_bg);
        canvas.stroke_rounded_rect(card1, [10.0; 4], 1.0, theme.border);

        self.draw_toggle_row(canvas, glyphs, card1.x, y, card1.w, "Home Button", settings.show_home_button, UiHit::ToggleHomeBtn, row_font, theme);
        y += 34.0;
        self.draw_divider(canvas, card1.x, y, card1.w, theme);

        // Home URL input row
        let home_input_r = Rect::new(card1.x + 140.0, y + 5.0, card1.w - 152.0, 24.0);
        canvas.draw_text(glyphs, row_font, "Home URL", card1.x + 12.0, y + 21.0, theme.text);
        self.draw_text_input(canvas, glyphs, home_input_r, &self.home_url_edit, "tiwut://newtab", self.focus == TextFocus::HomeUrl, small_font, theme);
        self.hit_regions.push((home_input_r, UiHit::FocusHomeUrlInput));
        y += 34.0;
        self.draw_divider(canvas, card1.x, y, card1.w, theme);

        self.draw_toggle_row(canvas, glyphs, card1.x, y, card1.w, "Reload / Stop Button", settings.show_reload_button, UiHit::ToggleReloadBtn, row_font, theme);
        y += 34.0;
        self.draw_divider(canvas, card1.x, y, card1.w, theme);

        self.draw_toggle_row(canvas, glyphs, card1.x, y, card1.w, "Bookmark Button", settings.show_bookmark_button, UiHit::ToggleBookmarkBtn, row_font, theme);
        y += 34.0;
        self.draw_divider(canvas, card1.x, y, card1.w, theme);

        self.draw_toggle_row(canvas, glyphs, card1.x, y, card1.w, "History Button", settings.show_history_button, UiHit::ToggleHistoryBtn, row_font, theme);
        y += 42.0;

        // Custom Quick Button Builder
        let add_row = Rect::new(mx + 18.0, y, mw - 36.0, 32.0);
        let lbl_r = Rect::new(add_row.x, y, 120.0, 28.0);
        let url_r = Rect::new(add_row.x + 126.0, y, add_row.w - 190.0, 28.0);
        let add_btn = Rect::new(add_row.x + add_row.w - 58.0, y, 58.0, 28.0);
        self.draw_text_input(canvas, glyphs, lbl_r, &self.custom_label_edit, "Label", self.focus == TextFocus::CustomLabel, small_font, theme);
        self.draw_text_input(canvas, glyphs, url_r, &self.custom_url_edit, "https://...", self.focus == TextFocus::CustomUrl, small_font, theme);
        canvas.fill_rounded_rect(add_btn, [7.0; 4], theme.accent);
        canvas.draw_text(glyphs, small_font, "+ Add", add_btn.x + 12.0, add_btn.y + 18.0, theme.accent_fg);
        self.hit_regions.push((lbl_r, UiHit::FocusCustomLabelInput));
        self.hit_regions.push((url_r, UiHit::FocusCustomUrlInput));
        self.hit_regions.push((add_btn, UiHit::AddCustomBtn));
        y += 34.0;

        if !settings.custom_buttons.is_empty() {
            let mut bx = mx + 18.0;
            for (idx, cb) in settings.custom_buttons.iter().enumerate() {
                let chip = Rect::new(bx, y, 96.0, 22.0);
                canvas.fill_rounded_rect(chip, [6.0; 4], theme.card_bg);
                canvas.stroke_rounded_rect(chip, [6.0; 4], 1.0, theme.border);
                let txt = format!("{} ×", ellipsize(glyphs, small_font, &cb.label, 68.0));
                canvas.draw_text(glyphs, small_font, &txt, chip.x + 8.0, chip.y + 15.0, theme.text);
                self.hit_regions.push((chip, UiHit::RemoveCustomBtn(idx)));
                bx += 102.0;
                if bx + 96.0 > mx + mw - 18.0 {
                    break;
                }
            }
            y += 28.0;
        }

        // Section 2: Search & Appearance
        y += 6.0;
        canvas.draw_text(glyphs, sec_font, "Search & Appearance", mx + 20.0, y + 10.0, theme.text_dim);
        y += 18.0;
        let card2 = Rect::new(mx + 18.0, y, mw - 36.0, 68.0);
        canvas.fill_rounded_rect(card2, [10.0; 4], theme.card_bg);
        canvas.stroke_rounded_rect(card2, [10.0; 4], 1.0, theme.border);

        canvas.draw_text(glyphs, row_font, "Search", card2.x + 12.0, y + 21.0, theme.text);
        let mut sx = card2.x + 80.0;
        for &se in SearchEngine::all() {
            let (tw, _) = glyphs.measure(small_font, se.label());
            let pr = Rect::new(sx, y + 6.0, tw + 14.0, 22.0);
            let active = settings.search_engine == se;
            canvas.fill_rounded_rect(pr, [6.0; 4], if active { theme.accent } else { theme.entry_bg });
            canvas.draw_text(glyphs, small_font, se.label(), pr.x + 7.0, pr.y + 15.0, if active { theme.accent_fg } else { theme.text });
            self.hit_regions.push((pr, UiHit::SelectSearchEngine(se)));
            sx += pr.w + 5.0;
        }
        y += 34.0;
        self.draw_divider(canvas, card2.x, y, card2.w, theme);

        canvas.draw_text(glyphs, row_font, "Theme", card2.x + 12.0, y + 21.0, theme.text);
        let mut tx = card2.x + 80.0;
        for tm in [ThemeMode::System, ThemeMode::Dark, ThemeMode::Light] {
            let (tw, _) = glyphs.measure(small_font, tm.label());
            let pr = Rect::new(tx, y + 6.0, tw + 16.0, 22.0);
            let active = settings.theme == tm;
            canvas.fill_rounded_rect(pr, [6.0; 4], if active { theme.accent } else { theme.entry_bg });
            canvas.draw_text(glyphs, small_font, tm.label(), pr.x + 8.0, pr.y + 15.0, if active { theme.accent_fg } else { theme.text });
            self.hit_regions.push((pr, UiHit::SelectTheme(tm)));
            tx += pr.w + 6.0;
        }
        y += 42.0;

        // Section 3: Unix Sandbox & Security
        canvas.draw_text(glyphs, sec_font, "Security & Unix Isolation", mx + 20.0, y + 10.0, theme.text_dim);
        y += 18.0;
        let card3 = Rect::new(mx + 18.0, y, mw - 36.0, 128.0);
        canvas.fill_rounded_rect(card3, [10.0; 4], theme.card_bg);
        canvas.stroke_rounded_rect(card3, [10.0; 4], 1.0, theme.border);

        self.draw_toggle_row(canvas, glyphs, card3.x, y, card3.w, "Block Trackers & Analytics", settings.block_trackers, UiHit::ToggleBlockTrackers, row_font, theme);
        y += 32.0;
        self.draw_divider(canvas, card3.x, y, card3.w, theme);
        self.draw_toggle_row(canvas, glyphs, card3.x, y, card3.w, "Block 3rd-Party Cookies", settings.block_third_party_cookies, UiHit::ToggleBlockThirdPartyCookies, row_font, theme);
        y += 32.0;
        self.draw_divider(canvas, card3.x, y, card3.w, theme);
        self.draw_toggle_row(canvas, glyphs, card3.x, y, card3.w, "HTTPS-First Mode", settings.https_first, UiHit::ToggleHttpsFirst, row_font, theme);
        y += 32.0;
        self.draw_divider(canvas, card3.x, y, card3.w, theme);
        self.draw_toggle_row(canvas, glyphs, card3.x, y, card3.w, "Sandboxed JavaScript VM", settings.enable_js, UiHit::ToggleEnableJs, row_font, theme);
        y += 38.0;

        let sb_text = format!(
            "Tab PID {} · {}",
            active_tab.sandbox_pid,
            if active_tab.sandbox_active { &active_tab.sandbox_mechanism } else { "sandbox inactive" }
        );
        canvas.draw_text(glyphs, small_font, &sb_text, mx + 20.0, y + 10.0, theme.text_dim);

        canvas.pop();
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_toggle_row(
        &mut self,
        canvas: &mut Canvas<'_>,
        glyphs: &mut GlyphCache,
        x: f32,
        y: f32,
        w: f32,
        label: &str,
        on: bool,
        hit: UiHit,
        font: tiwut_platform::fonts::FontHandle,
        theme: &AdwaitaTheme,
    ) {
        let row = Rect::new(x, y, w, 32.0);
        canvas.draw_text(glyphs, font, label, x + 12.0, y + 20.0, theme.text);
        let sw = Rect::new(x + w - 48.0, y + 6.0, 36.0, 20.0);
        canvas.fill_rounded_rect(sw, [10.0; 4], if on { theme.accent } else { theme.switch_off });
        let knob_x = if on { sw.x + 18.0 } else { sw.x + 2.0 };
        canvas.fill_rounded_rect(Rect::new(knob_x, sw.y + 2.0, 16.0, 16.0), [8.0; 4], Color::WHITE);
        self.hit_regions.push((row, hit));
    }

    fn draw_text_input(
        &self,
        canvas: &mut Canvas<'_>,
        glyphs: &mut GlyphCache,
        r: Rect,
        val: &str,
        placeholder: &str,
        focused: bool,
        font: tiwut_platform::fonts::FontHandle,
        theme: &AdwaitaTheme,
    ) {
        canvas.fill_rounded_rect(r, [6.0; 4], if focused { theme.entry_focus_bg } else { theme.entry_bg });
        canvas.stroke_rounded_rect(r, [6.0; 4], if focused { 1.4 } else { 1.0 }, if focused { theme.accent } else { theme.border });
        canvas.push_clip(r.inset(3.0), None);
        let txt = if val.is_empty() && !focused { placeholder } else { val };
        let col = if val.is_empty() && !focused { theme.text_dim } else { theme.text };
        canvas.draw_text(glyphs, font, txt, r.x + 7.0, r.y + r.h * 0.68, col);
        if focused {
            let (w, _) = glyphs.measure(font, val);
            canvas.fill_rect(Rect::new(r.x + 7.0 + w + 1.0, r.y + 5.0, 1.4, r.h - 10.0), theme.accent);
        }
        canvas.pop();
    }

    fn draw_divider(&self, canvas: &mut Canvas<'_>, x: f32, y: f32, w: f32, theme: &AdwaitaTheme) {
        canvas.fill_rect(Rect::new(x + 12.0, y, w - 24.0, 1.0), theme.border);
    }
}

fn blit_bgra_viewport(canvas: &mut Canvas<'_>, tab: &Tab, vp_y_logical: f32) {
    let dst_y0 = (vp_y_logical * canvas.scale).round() as usize;
    let copy_w = (canvas.width as usize).min(tab.fb_w as usize);
    let max_dst_rows = (canvas.height as usize).saturating_sub(dst_y0);
    let copy_h = max_dst_rows.min(tab.fb_h as usize);
    let dst_stride = canvas.width as usize * 4;
    let src_stride = tab.fb_w as usize * 4;
    let row_bytes = copy_w * 4;

    for y in 0..copy_h {
        let s_off = y * src_stride;
        let d_off = (dst_y0 + y) * dst_stride;
        if s_off + row_bytes <= tab.frame_copy.len() && d_off + row_bytes <= canvas.data.len() {
            canvas.data[d_off..d_off + row_bytes]
                .copy_from_slice(&tab.frame_copy[s_off..s_off + row_bytes]);
        }
    }
}

fn ellipsize(glyphs: &mut GlyphCache, font: tiwut_platform::fonts::FontHandle, text: &str, max_w: f32) -> String {
    if glyphs.measure(font, text).0 <= max_w {
        return text.to_string();
    }
    let mut s = String::new();
    for ch in text.chars() {
        s.push(ch);
        if glyphs.measure(font, &format!("{s}…")).0 > max_w {
            s.pop();
            break;
        }
    }
    s.push('…');
    s
}

pub fn apply_custom_button_add(settings: &mut BrowserSettings, label: &str, url: &str) {
    let lbl = label.trim();
    let raw_url = url.trim();
    if lbl.is_empty() || raw_url.is_empty() {
        return;
    }
    let final_url = tiwut_net::url::Url::from_user_input(raw_url, settings.search_engine.template());
    settings.custom_buttons.push(CustomUrlButton {
        label: lbl.to_string(),
        url: final_url,
    });
}
