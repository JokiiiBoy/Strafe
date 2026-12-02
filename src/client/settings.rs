//! Player settings saved to `~/.config/strafe/settings.cfg`.

use crate::shared::rules::GameMode;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Settings {
    pub name: String,
    pub sensitivity: f32,
    pub fov: f32,
    pub volume: f32,
    /// Background music volume (0 = off).
    pub music: f32,
    /// Screen shake strength (0 = off, 1 = full).
    pub shake: f32,
    /// Master server for the internet server list (host:port, "" = none).
    pub master: String,
    /// Recently joined servers (host:port), newest first.
    pub recent: Vec<String>,
    pub host_name: String,
    pub host_mode: GameMode,
    pub host_bots: usize,
    pub host_skill: f32,
    pub host_password: String,
    /// Built-in map name, or "rotation" for all of them in turn.
    pub host_map: String,
    /// Mods to host with: "none", a folder in mods/, or "all".
    pub host_mods: String,
    /// Size of one "pixel" in screen pixels for the old-school look (1-3).
    /// The look itself (palette, chunky pixels) is always on.
    pub pixel_size: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            name: std::env::var("USER").unwrap_or_else(|_| "player".into()).chars().take(16).collect(),
            sensitivity: 2.0,
            fov: 74.0,
            volume: 0.7,
            master: option_env!("STRAFE_MASTER").unwrap_or("").to_string(),
            music: 0.35,
            shake: 1.0,
            recent: Vec::new(),
            host_name: "My STRAFE server".into(),
            host_mode: GameMode::Deathmatch,
            host_bots: 5,
            host_skill: 0.4,
            host_password: String::new(),
            host_map: "arena".into(),
            host_mods: "none".into(),
            pixel_size: 2,
        }
    }
}

impl Settings {
    /// Post-processing for the current settings.
    pub fn post(&self) -> rust_engine::renderer::PostSettings {
        // Always the old-school look: a 256-color palette and slightly chunky
        // pixels, kept gentle so it reads well.
        rust_engine::renderer::PostSettings { pixel_size: self.pixel_size.clamp(1, 3), color_levels: 0, dither: 0.0, vignette: 0.2, scanlines: 0.0, palette: true }
    }

    fn path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("strafe").join("settings.cfg"))
    }

    pub fn load() -> Self {
        let mut s = Self::default();
        let Some(text) = Self::path().and_then(|p| std::fs::read_to_string(p).ok()) else { return s };
        let (mut pixel, mut gfx) = (None, 0u32);
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            match k.trim() {
                "name" => s.name = v.chars().take(16).collect(),
                "sensitivity" => s.sensitivity = v.parse().unwrap_or(s.sensitivity),
                "fov" => s.fov = v.parse().unwrap_or(s.fov),
                "volume" => s.volume = v.parse().unwrap_or(s.volume),
                "master" => s.master = v.to_string(),
                "music" => s.music = v.parse::<f32>().unwrap_or(s.music).clamp(0.0, 1.0),
                "shake" => s.shake = v.parse::<f32>().unwrap_or(s.shake).clamp(0.0, 1.0),
                "recent" => s.recent = v.split(',').filter(|a| !a.is_empty()).map(String::from).take(8).collect(),
                "host_name" => s.host_name = v.to_string(),
                "host_mode" => s.host_mode = GameMode::parse(v).unwrap_or_default(),
                "host_bots" => s.host_bots = v.parse().unwrap_or(s.host_bots),
                "host_skill" => s.host_skill = v.parse().unwrap_or(s.host_skill),
                "host_password" => s.host_password = v.to_string(),
                "host_map" => s.host_map = v.to_string(),
                "host_mods" => s.host_mods = v.to_string(),
                "pixel_size" => pixel = v.parse::<u32>().ok(),
                "gfx" => gfx = v.parse::<u32>().unwrap_or(0),
                _ => {}
            }
        }
        // Settings from before the gentler look (gfx 2) start at the new default.
        if let Some(p) = pixel.filter(|_| gfx >= 2) {
            s.pixel_size = p.clamp(1, 3);
        }
        s
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text = format!(
            "name={}\nsensitivity={}\nfov={}\nvolume={}\nmaster={}\nmusic={}\nshake={}\nrecent={}\nhost_name={}\nhost_mode={}\nhost_bots={}\nhost_skill={}\nhost_password={}\nhost_map={}\nhost_mods={}\ngfx=2\npixel_size={}\n",
            self.name,
            self.sensitivity,
            self.fov,
            self.volume,
            self.master,
            self.music,
            self.shake,
            self.recent.join(","),
            self.host_name,
            self.host_mode.short(),
            self.host_bots,
            self.host_skill,
            self.host_password,
            self.host_map,
            self.host_mods,
            self.pixel_size
        );
        let _ = std::fs::write(path, text);
    }

    pub fn add_recent(&mut self, addr: &str) {
        self.recent.retain(|a| a != addr);
        self.recent.insert(0, addr.to_string());
        self.recent.truncate(8);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn look_is_always_on_and_gentle() {
        let s = Settings::default();
        let p = s.post();
        assert!(p.palette && p.pixel_size == 2);
        let big = Settings { pixel_size: 6, ..Settings::default() };
        assert_eq!(big.post().pixel_size, 3, "never chunkier than 3x");
    }
}
