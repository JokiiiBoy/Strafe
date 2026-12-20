//! Where STRAFE keeps per-user files, on every platform.
//!
//! - Linux: `$XDG_CONFIG_HOME/strafe` (`~/.config/strafe`) and `$XDG_CACHE_HOME/strafe` (`~/.cache/strafe`)
//! - Windows: `%APPDATA%\strafe` and `%LOCALAPPDATA%\strafe`

use std::path::PathBuf;

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Settings and HUD mods.
pub fn config_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        env_dir("APPDATA")
    } else {
        env_dir("XDG_CONFIG_HOME").or_else(|| env_dir("HOME").map(|h| h.join(".config")))
    }?;
    Some(base.join("strafe"))
}

/// Downloaded server content.
pub fn cache_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        env_dir("LOCALAPPDATA").or_else(|| env_dir("APPDATA"))
    } else {
        env_dir("XDG_CACHE_HOME").or_else(|| env_dir("HOME").map(|h| h.join(".cache")))
    }?;
    Some(base.join("strafe"))
}

/// The login name, for a default player name.
pub fn user_name() -> Option<String> {
    std::env::var("USER").or_else(|_| std::env::var("USERNAME")).ok().filter(|n| !n.is_empty())
}

/// A game data folder (`plugins`, `mods`): the one in the current directory if
/// there is one, otherwise the one installed next to the executable, so an
/// installed game finds its files wherever it's started from.
pub fn data_dir(name: &str) -> String {
    if std::path::Path::new(name).is_dir() {
        return name.to_string();
    }
    std::env::current_exe()
        .ok()
        .map(|exe| if cfg!(unix) { exe.canonicalize().unwrap_or(exe) } else { exe }) // follow ~/.local/bin/strafe
        .and_then(|exe| Some(exe.parent()?.join(name)))
        .filter(|p| p.is_dir())
        .map_or_else(|| name.to_string(), |p| p.to_string_lossy().into_owned())
}
