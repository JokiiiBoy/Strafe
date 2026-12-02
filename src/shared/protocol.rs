//! Network messages.

use super::movement::MoveConfig;
use super::official::OfficialProof;
use super::player::{PlayerState, UserCmd};
use super::rules::{GameMode, RoundPhase, Team};
use super::weapons::{ProjectileKind, WeaponKind};
use rust_engine::glam::Vec3;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ClientMsg {
    /// `nonce`: an official server signs it in its Welcome (proves it's genuine).
    Connect { version: u32, name: String, password: String, nonce: u32 },
    /// Ask for server info (server browser). Answered even when not connected.
    Query { nonce: u32 },
    ChangeTeam { team: Team },
    Chat { text: String, team: bool },
    /// The most recent commands (redundant copies survive packet loss).
    Input { cmds: Vec<UserCmd>, ack_event: u32, client_time: f64, rtt_ms: u16 },
    /// Game server -> master server: "list me" (sent from the game port).
    Heartbeat { port: u16 },
    /// Client -> master server: send me the server list.
    ListServers { nonce: u32 },
    /// Ask for one chunk of a mod content file (index into the Welcome's list).
    Download { index: u16, chunk: u32 },
    Disconnect,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ServerMsg {
    Welcome {
        id: u8,
        tick_rate: u32,
        map: String,
        cfg: MoveConfig,
        server_name: String,
        mode: GameMode,
        /// Mods' combined weapons.cfg ("" = vanilla weapons).
        weapons: String,
        /// Mod content to download (textures, sounds, models).
        content: Vec<ContentInfo>,
        /// Proof this is an official server (signs the Connect nonce).
        official: Option<OfficialProof>,
    },
    /// Master server -> client: some of the listed servers (`more` = another packet follows).
    ServerList { nonce: u32, servers: Vec<std::net::SocketAddr>, more: bool },
    /// A piece of a mod content file.
    Chunk { index: u16, chunk: u32, data: Vec<u8> },
    Reject { reason: String },
    Snapshot(Box<Snapshot>),
    Info(ServerInfo),
    /// The server switched map or mode; reload.
    ChangeMap { map: String, mode: GameMode },
    /// Movement settings changed (keeps client prediction in sync).
    MoveConfig(MoveConfig),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerInfo {
    pub nonce: u32,
    pub version: u32,
    pub name: String,
    pub map: String,
    pub mode: GameMode,
    pub players: u8,
    pub bots: u8,
    pub max_players: u8,
    pub password: bool,
    /// Mods the server runs (empty = vanilla).
    pub mods: Vec<String>,
    /// Proof this is an official server (signs the query nonce).
    pub official: Option<OfficialProof>,
}

/// A mod content file players download when joining.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentInfo {
    /// Path inside the content, like `textures/rust.png`.
    pub name: String,
    pub size: u32,
    pub hash: u64,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct RoundInfo {
    pub phase: RoundPhase,
    pub round: u16,
    pub wins: [u16; 2],
    pub alive: [u8; 2],
    pub rounds_to_win: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub tick: u32,
    /// The receiving client's own authoritative state.
    pub you: Option<OwnState>,
    pub players: Vec<NetPlayer>,
    pub events: Vec<(u32, GameEvent)>,
    pub echo_time: f64,
    /// Seconds left in the match (deathmatch) or the current phase (rounds).
    pub time_left: f32,
    pub mode: GameMode,
    pub round: RoundInfo,
    /// Team kills in team deathmatch.
    pub team_scores: [i32; 2],
    pub frag_limit: u16,
    pub projectiles: Vec<NetProjectile>,
    /// Which map items are currently available.
    pub items: Vec<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetProjectile {
    pub id: u16,
    pub kind: ProjectileKind,
    pub owner: u8,
    pub pos: Vec3,
    pub vel: Vec3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OwnState {
    pub last_cmd: u32,
    pub state: PlayerState,
    pub respawn_in: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetPlayer {
    pub id: u8,
    pub name: String,
    pub pos: Vec3,
    pub vel: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub ducked: bool,
    pub on_ground: bool,
    pub alive: bool,
    pub health: u8,
    pub weapon: WeaponKind,
    pub scoped: bool,
    pub kills: u16,
    pub deaths: u16,
    pub score: i32,
    pub ping: u16,
    pub bot: bool,
    pub team: Team,
    pub reloading: bool,
    /// Out of your sight: the server doesn't send where they are (anti-wallhack).
    pub hidden: bool,
}

pub mod tricks {
    pub const HEADSHOT: u16 = 1;
    pub const NOSCOPE: u16 = 2;
    pub const AIRBORNE: u16 = 4;
    pub const SPIN360: u16 = 8;
    pub const LONGSHOT: u16 = 16;
    pub const COLLATERAL: u16 = 32;
    pub const SPEED: u16 = 64;
    pub const MIDAIR: u16 = 128;
    pub const SMASH: u16 = 256;
    pub const QUICKSCOPE: u16 = 512;
    pub const WALLBANG: u16 = 1024;
    pub const TELEFRAG: u16 = 2048;
    pub const COMBO: u16 = 4096;
    pub const DIRECT: u16 = 8192;
    /// Knocked into the void or lava.
    pub const SENT_FLYING: u16 = 16384;

    pub const ALL: [(u16, &str, i32); 15] = [
        (SENT_FLYING, "SENT FLYING", 100),
        (TELEFRAG, "TELEFRAG", 300),
        (COMBO, "SHOCK COMBO", 150),
        (DIRECT, "DIRECT HIT", 75),
        (WALLBANG, "WALLBANG", 100),
        (HEADSHOT, "HEADSHOT", 50),
        (NOSCOPE, "NOSCOPE", 150),
        (QUICKSCOPE, "QUICKSCOPE", 75),
        (AIRBORNE, "AIRBORNE", 100),
        (SPIN360, "360", 250),
        (LONGSHOT, "LONGSHOT", 50),
        (COLLATERAL, "COLLATERAL", 200),
        (SPEED, "SPEEDY", 75),
        (MIDAIR, "MIDAIR", 75),
        (SMASH, "SMASHED", 100),
    ];

    pub fn names(flags: u16) -> Vec<&'static str> {
        ALL.iter().filter(|(f, _, _)| flags & f != 0).map(|(_, n, _)| *n).collect()
    }

    pub fn bonus(flags: u16) -> i32 {
        ALL.iter().filter(|(f, _, _)| flags & f != 0).map(|(_, _, b)| b).sum()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Announcement {
    FirstBlood,
    /// Kills in quick succession (2 = double kill...).
    Multi(u8),
    /// Kills without dying (every 5).
    Spree(u16),
}

impl Announcement {
    pub fn title(self) -> String {
        match self {
            Announcement::FirstBlood => "FIRST BLOOD".into(),
            Announcement::Multi(2) => "DOUBLE KILL".into(),
            Announcement::Multi(3) => "MULTI KILL".into(),
            Announcement::Multi(4) => "MEGA KILL".into(),
            Announcement::Multi(_) => "MONSTER KILL".into(),
            Announcement::Spree(n) => match n {
                5 => "KILLING SPREE".into(),
                10 => "RAMPAGE".into(),
                15 => "DOMINATING".into(),
                20 => "UNSTOPPABLE".into(),
                _ => "GODLIKE".into(),
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum GameEvent {
    Kill { killer: u8, victim: u8, weapon: WeaponKind, tricks: u16, score: i32 },
    Hit { shooter: u8, victim: u8, damage: u16, headshot: bool },
    Shot { shooter: u8, weapon: WeaponKind, from: Vec3, to: Vec3, impacts: Vec<(Vec3, Vec3)> },
    /// Shotgun blast: where each pellet stopped, plus wall marks.
    Pellets { shooter: u8, weapon: WeaponKind, from: Vec3, ends: Vec<Vec3>, impacts: Vec<(Vec3, Vec3)> },
    Info { text: String },
    /// An explosion (rocket, grenade, shock ball, shock combo).
    Explosion { pos: Vec3, radius: f32, combo: bool },
    /// A player translocated.
    Teleport { player: u8, from: Vec3, to: Vec3 },
    /// A player hit a jump pad.
    Pad { player: u8, pos: Vec3 },
    /// A projectile weapon fired (for sounds and muzzle flashes).
    Launch { shooter: u8, weapon: WeaponKind, alt: bool },
    /// Someone picked up a map item.
    Pickup { player: u8, item: u16 },
    /// Chat line from a player (team chat is shown to teammates only).
    Chat { from: u8, text: String, team: Option<Team> },
    /// Server/plugin message, to everyone or one player.
    Message { to: Option<u8>, text: String },
    /// Big centered message (plugins).
    Banner { text: String },
    /// Killed by the world (lava, falling...).
    Died { victim: u8, cause: String },
    /// First blood, multi-kill or killing spree.
    Announce { player: u8, what: Announcement },
    RoundStart { round: u16 },
    RoundEnd { winner: Team },
    MatchOver { winner: u8, team: Team },
}
