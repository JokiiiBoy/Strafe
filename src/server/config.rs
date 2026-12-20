//! Server settings, loadable from a simple `key value` config file:
//!
//! ```text
//! hostname     My STRAFE server
//! port         27015
//! maxplayers   16
//! password                       # empty = no password
//! mode         rounds            # ffa | tdm | rounds
//! map          maps/arena.map    # omit for the built-in map
//! bots         4
//! bot_skill    0.5
//! timelimit    600               # seconds per match (ffa / tdm)
//! fraglimit    50                # team kills to win (tdm)
//! roundlimit   8                 # round wins to win the match (rounds)
//! roundtime    115               # seconds per round
//! freezetime   3
//! airaccel     100
//! autobhop     1
//! gravity      20.32
//! loadout      arena             # arena = power weapons are pickups | all
//! plugins      plugins           # folder with *.lua plugins ("" = none)
//! ```

use crate::shared::movement::MoveConfig;
use crate::shared::rules::GameMode;

/// What players spawn with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loadout {
    /// Impact hammer, machinegun and translocator; everything else is a map pickup.
    Arena,
    /// Every weapon, always (no weapon pickups).
    All,
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub name: String,
    pub port: u16,
    pub max_players: usize,
    pub password: String,
    pub mode: GameMode,
    pub bots: usize,
    pub bot_skill: f32,
    pub move_cfg: MoveConfig,
    pub map_source: String,
    /// Map rotation: after each match the next map in this list loads (names or files).
    pub rotation: Vec<String>,
    /// Match length in seconds (deathmatch modes).
    pub match_time: f32,
    pub frag_limit: u16,
    pub rounds_to_win: u16,
    pub round_time: f32,
    pub freeze_time: f32,
    pub loadout: Loadout,
    /// Folder with `*.lua` plugins ("" = no plugins).
    pub plugins: String,
    /// Mods to run (folder names under `mods_dir`, or "all").
    pub mods: Vec<String>,
    pub mods_dir: String,
    /// Map requested by name (resolved once mods are loaded, for mod maps).
    pub map_name: Option<String>,
    /// Server-side anticheat (wallhack culling, speedhack and aim checks).
    pub anticheat: bool,
    /// Kick (and ban for an hour) players the anticheat flags; otherwise just log.
    pub anticheat_kick: bool,
    pub anticheat_log: String,
    /// Ban list file.
    pub bans: String,
    /// Folder to record demos of every match into ("" = off; on for official servers).
    pub demos: String,
    /// Master servers to be listed on (host:port).
    pub masters: Vec<String>,
    /// Official server certificate and server key files (see OFFICIAL.md).
    pub official_cert: String,
    pub official_key: String,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            name: "STRAFE server".into(),
            port: crate::shared::DEFAULT_PORT,
            max_players: 16,
            password: String::new(),
            mode: GameMode::Deathmatch,
            bots: 0,
            bot_skill: 0.4,
            move_cfg: MoveConfig::default(),
            map_source: crate::shared::map::DEFAULT_MAP.to_string(),
            rotation: Vec::new(),
            match_time: 600.0,
            frag_limit: 50,
            rounds_to_win: 8,
            round_time: 115.0,
            freeze_time: 3.0,
            loadout: Loadout::Arena,
            plugins: crate::shared::paths::data_dir("plugins"),
            mods: Vec::new(),
            mods_dir: crate::shared::paths::data_dir("mods"),
            map_name: None,
            anticheat: true,
            anticheat_kick: false,
            anticheat_log: "anticheat.log".into(),
            bans: "bans.txt".into(),
            official_cert: String::new(),
            official_key: String::new(),
            demos: String::new(),
            masters: option_env!("STRAFE_MASTER").map(|m| vec![m.to_string()]).unwrap_or_default(),
        }
    }
}

impl ServerConfig {
    /// Apply one setting. Returns an error message for bad keys/values.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        let num = |v: &str| v.parse::<f32>().map_err(|_| format!("{key}: expected a number, got `{v}`"));
        match key.to_ascii_lowercase().as_str() {
            "hostname" | "name" => self.name = value.chars().take(40).collect(),
            "port" => self.port = num(value)? as u16,
            "maxplayers" => self.max_players = (num(value)? as usize).clamp(2, crate::shared::MAX_PLAYERS),
            "password" => self.password = value.to_string(),
            "mode" => self.mode = GameMode::parse(value).ok_or(format!("unknown mode `{value}` (ffa, tdm, rounds)"))?,
            "map" => {
                // Mod maps are only known once mods load: remember the name.
                if let Ok(src) = crate::shared::map::map_source(value) {
                    self.map_source = src;
                }
                self.map_name = Some(value.to_string());
            }
            "bots" => self.bots = num(value)? as usize,
            "bot_skill" | "botskill" => self.bot_skill = num(value)?.clamp(0.0, 1.0),
            "timelimit" => self.match_time = num(value)?.max(30.0),
            "fraglimit" => self.frag_limit = num(value)? as u16,
            "roundlimit" => self.rounds_to_win = (num(value)? as u16).max(1),
            "roundtime" => self.round_time = num(value)?.max(10.0),
            "freezetime" => self.freeze_time = num(value)?.max(0.0),
            "airaccel" | "airaccelerate" => self.move_cfg.air_accelerate = num(value)?,
            "autobhop" => self.move_cfg.auto_bhop = !matches!(value, "0" | "false" | "off" | "no"),
            "gravity" => self.move_cfg.gravity = num(value)?.max(0.0),
            "maxspeed" => self.move_cfg.max_speed = num(value)?.max(0.5),
            "jumpspeed" => self.move_cfg.jump_speed = num(value)?.max(0.0),
            "maps" | "rotation" => {
                self.rotation = value.split([',', ' ']).filter(|m| !m.is_empty()).map(String::from).collect();

            }
            "anticheat" => self.anticheat = bool_value(value)?,
            "anticheat_kick" => self.anticheat_kick = bool_value(value)?,
            "anticheat_log" => self.anticheat_log = value.to_string(),
            "bans" => self.bans = value.to_string(),
            "demos" => self.demos = value.to_string(),
            "master" | "masters" => self.masters = value.split([',', ' ']).filter(|m| !m.is_empty()).map(String::from).collect(),
            "official_cert" => self.official_cert = value.to_string(),
            "official_key" => self.official_key = value.to_string(),
            "mods" => self.mods = value.split([',', ' ']).filter(|m| !m.is_empty()).map(String::from).collect(),
            "mods_dir" | "modsdir" => self.mods_dir = value.to_string(),
            "loadout" => {
                self.loadout = match value {
                    "arena" | "pickups" => Loadout::Arena,
                    "all" | "full" => Loadout::All,
                    _ => return Err(format!("loadout must be arena or all, got `{value}`")),
                }
            }
            "plugins" => self.plugins = value.to_string(),
            other => return Err(format!("unknown setting `{other}`")),
        }
        Ok(())
    }

    pub fn load_file(&mut self, path: &str) -> anyhow::Result<()> {
        let text = std::fs::read_to_string(path).map_err(|e| anyhow::anyhow!("can't read config {path}: {e}"))?;
        for (n, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap().trim();
            if line.is_empty() {
                continue;
            }
            let (key, value) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            self.set(key, value.trim()).map_err(|e| anyhow::anyhow!("{path}:{}: {e}", n + 1))?;
        }
        Ok(())
    }
}

fn bool_value(v: &str) -> Result<bool, String> {
    match v.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        _ => Err(format!("expected 0 or 1, got `{v}`")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_settings() {
        let mut c = ServerConfig::default();
        c.set("hostname", "Bhop Heaven").unwrap();
        c.set("mode", "rounds").unwrap();
        c.set("autobhop", "0").unwrap();
        c.set("maxplayers", "99").unwrap();
        assert_eq!(c.name, "Bhop Heaven");
        assert_eq!(c.mode, GameMode::Rounds);
        assert!(!c.move_cfg.auto_bhop);
        assert_eq!(c.max_players, crate::shared::MAX_PLAYERS);
        assert!(c.set("nonsense", "1").is_err());
        assert!(c.set("mode", "ctf").is_err());
    }
}
