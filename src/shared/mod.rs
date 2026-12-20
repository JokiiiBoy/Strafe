//! Code shared by client and server. Everything here must be deterministic:
//! the client predicts its own player with exactly the same code the server
//! runs.

pub mod ballistics;
pub mod demo;
pub mod map;
pub mod movement;
pub mod official;
pub mod paths;
pub mod player;
pub mod projectile;
pub mod protocol;
pub mod rules;
pub mod weapons;

pub const TICK_RATE: u32 = 64;
pub const TICK_DT: f32 = 1.0 / TICK_RATE as f32;
pub const DEFAULT_PORT: u16 = 27015;
pub const PROTOCOL_ID: u32 = 0x5354_5246; // "STRF"
pub const PROTOCOL_VERSION: u32 = 12;
pub const MAX_PLAYERS: usize = 24;

/// Source engine units per meter (for showing speeds the way CS players know them).
pub const UNITS_PER_METER: f32 = 39.37;

/// A random number from the OS (for nonces that must not be guessable).
pub fn random_u32() -> u32 {
    let mut b = [0u8; 4];
    if getrandom::getrandom(&mut b).is_err() {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        return t.subsec_nanos() ^ (t.as_secs() as u32).rotate_left(16);
    }
    u32::from_le_bytes(b)
}
