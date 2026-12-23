use tiwut_gfx::Color;

/// Modern GTK4 / Libadwaita color palette.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub struct AdwaitaTheme {
    pub dark: bool,
    pub header_bg: Color,
    pub tabbar_bg: Color,
    pub view_bg: Color,
    pub card_bg: Color,
    pub entry_bg: Color,
    pub entry_focus_bg: Color,
    pub tab_active_bg: Color,
    pub hover_bg: Color,
    pub active_bg: Color,
    pub border: Color,
    pub border_strong: Color,
    pub text: Color,
    pub text_dim: Color,
    pub accent: Color,
    pub accent_fg: Color,
    pub success: Color,
    pub warning: Color,
    pub switch_off: Color,
}

impl AdwaitaTheme {
    pub fn for_mode(dark: bool) -> Self {
        if dark {
            Self {
                dark: true,
                header_bg: Color::rgb(36, 36, 36),
                tabbar_bg: Color::rgb(30, 30, 30),
                view_bg: Color::rgb(30, 30, 30),
                card_bg: Color::rgb(46, 46, 46),
                entry_bg: Color::rgb(52, 52, 52),
                entry_focus_bg: Color::rgb(58, 58, 58),
                tab_active_bg: Color::rgb(52, 52, 52),
                hover_bg: Color::rgba(255, 255, 255, 20),
                active_bg: Color::rgba(255, 255, 255, 36),
                border: Color::rgba(255, 255, 255, 22),
                border_strong: Color::rgba(255, 255, 255, 42),
                text: Color::rgb(245, 245, 245),
                text_dim: Color::rgb(166, 166, 166),
                accent: Color::rgb(53, 132, 228),
                accent_fg: Color::WHITE,
                success: Color::rgb(46, 194, 126),
                warning: Color::rgb(229, 165, 10),
                switch_off: Color::rgb(82, 82, 82),
            }
        } else {
            Self {
                dark: false,
                header_bg: Color::rgb(250, 250, 250),
                tabbar_bg: Color::rgb(235, 235, 235),
                view_bg: Color::WHITE,
                card_bg: Color::WHITE,
                entry_bg: Color::rgb(236, 236, 236),
                entry_focus_bg: Color::WHITE,
                tab_active_bg: Color::WHITE,
                hover_bg: Color::rgba(0, 0, 0, 14),
                active_bg: Color::rgba(0, 0, 0, 28),
                border: Color::rgba(0, 0, 0, 24),
                border_strong: Color::rgba(0, 0, 0, 44),
                text: Color::rgb(32, 32, 32),
                text_dim: Color::rgb(112, 112, 112),
                accent: Color::rgb(28, 113, 216),
                accent_fg: Color::WHITE,
                success: Color::rgb(38, 162, 105),
                warning: Color::rgb(229, 165, 10),
                switch_off: Color::rgb(198, 198, 198),
            }
        }
    }
}
