//! Network messages.

use super::movement::MoveConfig;
use super::player::{PlayerState, UserCmd};
use super::weapons::WeaponKind;
use rust_engine::glam::Vec3;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ClientMsg {
    Connect { version: u32, name: String },
    /// The most recent commands (redundant copies survive packet loss).
    Input { cmds: Vec<UserCmd>, ack_event: u32, client_time: f64, rtt_ms: u16 },
    Disconnect,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ServerMsg {
    Welcome { id: u8, tick_rate: u32, map: String, cfg: MoveConfig },
    Reject { reason: String },
    Snapshot(Box<Snapshot>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub tick: u32,
    /// The receiving client's own authoritative state.
    pub you: Option<OwnState>,
    pub players: Vec<NetPlayer>,
    pub events: Vec<(u32, GameEvent)>,
    pub echo_time: f64,
    pub time_left: f32,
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
    pub const KNIFE: u16 = 256;
    pub const QUICKSCOPE: u16 = 512;

    pub const ALL: [(u16, &str, i32); 10] = [
        (HEADSHOT, "HEADSHOT", 50),
        (NOSCOPE, "NOSCOPE", 150),
        (QUICKSCOPE, "QUICKSCOPE", 75),
        (AIRBORNE, "AIRBORNE", 100),
        (SPIN360, "360", 250),
        (LONGSHOT, "LONGSHOT", 50),
        (COLLATERAL, "COLLATERAL", 200),
        (SPEED, "SPEEDY", 75),
        (MIDAIR, "MIDAIR", 75),
        (KNIFE, "SLICED", 100),
    ];

    pub fn names(flags: u16) -> Vec<&'static str> {
        ALL.iter().filter(|(f, _, _)| flags & f != 0).map(|(_, n, _)| *n).collect()
    }

    pub fn bonus(flags: u16) -> i32 {
        ALL.iter().filter(|(f, _, _)| flags & f != 0).map(|(_, _, b)| b).sum()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum GameEvent {
    Kill { killer: u8, victim: u8, weapon: WeaponKind, tricks: u16, score: i32 },
    Hit { shooter: u8, victim: u8, damage: u16, headshot: bool },
    Shot { shooter: u8, weapon: WeaponKind, from: Vec3, to: Vec3, impact: Option<Vec3>, normal: Vec3 },
    Info { text: String },
    MatchOver { winner: u8 },
}
