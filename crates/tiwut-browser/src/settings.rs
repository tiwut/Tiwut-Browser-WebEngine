use std::fs;
use std::path::PathBuf;
use tiwut_platform::paths::config_dir;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    System,
    Dark,
    Light,
}

impl ThemeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }
    pub fn from_str(s: &str) -> Self {
        match s.trim() {
            "dark" => Self::Dark,
            "light" => Self::Light,
            _ => Self::System,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchEngine {
    Bing,
    DuckDuckGo,
    Google,
    Wikipedia,
    Kagi,
}

impl SearchEngine {
    pub fn all() -> &'static [SearchEngine] {
        &[
            Self::Bing,
            Self::DuckDuckGo,
            Self::Google,
            Self::Wikipedia,
            Self::Kagi,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Bing => "Bing",
            Self::DuckDuckGo => "DuckDuckGo",
            Self::Google => "Google",
            Self::Wikipedia => "Wikipedia",
            Self::Kagi => "Kagi",
        }
    }

    pub fn template(self) -> &'static str {
        match self {
            Self::Bing => "https://www.bing.com/search?q=%s",
            Self::DuckDuckGo => "https://duckduckgo.com/?q=%s",
            Self::Google => "https://www.google.com/search?q=%s",
            Self::Wikipedia => "https://en.wikipedia.org/w/index.php?search=%s",
            Self::Kagi => "https://kagi.com/search?q=%s",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bing => "bing",
            Self::DuckDuckGo => "duckduckgo",
            Self::Google => "google",
            Self::Wikipedia => "wikipedia",
            Self::Kagi => "kagi",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim() {
            "duckduckgo" => Self::DuckDuckGo,
            "google" => Self::Google,
            "wikipedia" => Self::Wikipedia,
            "kagi" => Self::Kagi,
            _ => Self::Bing,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomUrlButton {
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone)]
pub struct BrowserSettings {
    /// Custom toolbar buttons: ALL disabled by default per design!
    pub show_home_button: bool,
    pub show_reload_button: bool,
    pub show_bookmark_button: bool,
    pub show_history_button: bool,
    pub custom_buttons: Vec<CustomUrlButton>,

    pub home_url: String,
    pub search_engine: SearchEngine,
    pub theme: ThemeMode,
    pub block_trackers: bool,
    pub block_third_party_cookies: bool,
    pub https_first: bool,
    pub enable_js: bool,
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self {
            show_home_button: false,
            show_reload_button: false,
            show_bookmark_button: false,
            show_history_button: false,
            custom_buttons: Vec::new(),
            home_url: "tiwut://newtab".to_string(),
            search_engine: SearchEngine::Bing,
            theme: ThemeMode::System,
            block_trackers: true,
            block_third_party_cookies: true,
            https_first: true,
            enable_js: true,
        }
    }
}

impl BrowserSettings {
    fn path() -> PathBuf {
        config_dir().join("settings.conf")
    }

    pub fn load() -> Self {
        let mut s = Self::default();
        let Ok(raw) = fs::read_to_string(Self::path()) else {
            return s;
        };
        for line in raw.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            let k = k.trim();
            let v = v.trim();
            match k {
                "show_home_button" => s.show_home_button = v == "true",
                "show_reload_button" => s.show_reload_button = v == "true",
                "show_bookmark_button" => s.show_bookmark_button = v == "true",
                "show_history_button" => s.show_history_button = v == "true",
                "home_url" if !v.is_empty() => s.home_url = v.to_string(),
                "search_engine" => s.search_engine = SearchEngine::from_str(v),
                "theme" => s.theme = ThemeMode::from_str(v),
                "block_trackers" => s.block_trackers = v != "false",
                "block_third_party_cookies" => s.block_third_party_cookies = v != "false",
                "https_first" => s.https_first = v != "false",
                "enable_js" => s.enable_js = v != "false",
                "custom_button" => {
                    if let Some((lbl, url)) = v.split_once('|') {
                        if !lbl.trim().is_empty() && !url.trim().is_empty() {
                            s.custom_buttons.push(CustomUrlButton {
                                label: lbl.trim().to_string(),
                                url: url.trim().to_string(),
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let dir = config_dir();
        let _ = fs::create_dir_all(&dir);
        let mut out = String::new();
        out.push_str("# Tiwut Browser configuration\n");
        out.push_str(&format!("show_home_button = {}\n", self.show_home_button));
        out.push_str(&format!("show_reload_button = {}\n", self.show_reload_button));
        out.push_str(&format!("show_bookmark_button = {}\n", self.show_bookmark_button));
        out.push_str(&format!("show_history_button = {}\n", self.show_history_button));
        out.push_str(&format!("home_url = {}\n", self.home_url));
        out.push_str(&format!("search_engine = {}\n", self.search_engine.as_str()));
        out.push_str(&format!("theme = {}\n", self.theme.as_str()));
        out.push_str(&format!("block_trackers = {}\n", self.block_trackers));
        out.push_str(&format!("block_third_party_cookies = {}\n", self.block_third_party_cookies));
        out.push_str(&format!("https_first = {}\n", self.https_first));
        out.push_str(&format!("enable_js = {}\n", self.enable_js));
        for cb in &self.custom_buttons {
            out.push_str(&format!(
                "custom_button = {}|{}\n",
                cb.label.replace('|', ""),
                cb.url.replace('|', "")
            ));
        }
        let _ = fs::write(Self::path(), out);
    }
}
