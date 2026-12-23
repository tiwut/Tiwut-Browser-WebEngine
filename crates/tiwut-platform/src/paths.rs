use std::env;
use std::path::PathBuf;

pub fn config_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = env::var("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("TiwutBrowser");
        }
    }

    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("tiwut-browser");
        }
    }
    if let Ok(home) = env::var("HOME") {
        return PathBuf::from(home).join(".config").join("tiwut-browser");
    }
    PathBuf::from(".tiwut-browser")
}

pub fn renderer_binary_path() -> PathBuf {
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("tiwut-renderer");
            if sibling.exists() {
                return sibling;
            }
        }
    }
    PathBuf::from("tiwut-renderer")
}
