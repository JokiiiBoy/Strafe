//! Demos: a server-side recording of a match (every player's position and
//! aim about 21 times a second, plus all game events) for reviewing
//! suspected cheaters, or just watching. Play one with `strafe --demo FILE`.

use super::protocol::GameEvent;
use super::rules::{GameMode, Team};
use super::weapons::WeaponKind;
use rust_engine::glam::Vec3;
use serde::{Deserialize, Serialize};
use std::io::{BufWriter, Read, Write};

pub const DEMO_VERSION: u32 = 1;
const MAGIC: &[u8; 8] = b"STRFDEM1";
/// A frame every this many server ticks.
pub const FRAME_TICKS: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DemoPlayer {
    pub id: u8,
    pub pos: Vec3,
    pub vel: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub ducked: bool,
    pub on_ground: bool,
    pub alive: bool,
    pub weapon: WeaponKind,
    pub health: i16,
}

/// Who is playing: (id, name, team, bot).
pub type Roster = Vec<(u8, String, Team, bool)>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DemoRecord {
    Header { version: u32, server: String, map: String, mode: GameMode, started: u64 },
    /// Who is playing: (id, name, team, bot).
    Names(Vec<(u8, String, Team, bool)>),
    Frame { tick: u32, players: Vec<DemoPlayer> },
    Event { tick: u32, event: GameEvent },
}

/// Writes records to a file as they happen.
pub struct DemoWriter {
    out: BufWriter<std::fs::File>,
    pub path: String,
    pub bytes: u64,
    last_names: Vec<(u8, String, Team, bool)>,
}

/// Demos stop recording past this size (a very long match).
const MAX_BYTES: u64 = 256 * 1024 * 1024;

impl DemoWriter {
    pub fn create(path: &str) -> std::io::Result<Self> {
        if let Some(dir) = std::path::Path::new(path).parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut out = BufWriter::new(std::fs::File::create(path)?);
        out.write_all(MAGIC)?;
        Ok(Self { out, path: path.to_string(), bytes: MAGIC.len() as u64, last_names: Vec::new() })
    }

    pub fn write(&mut self, rec: &DemoRecord) {
        if self.bytes > MAX_BYTES {
            return;
        }
        let Ok(data) = bincode::serialize(rec) else { return };
        if self.out.write_all(&(data.len() as u32).to_le_bytes()).and_then(|_| self.out.write_all(&data)).is_ok() {
            self.bytes += 4 + data.len() as u64;
        }
    }

    /// Write the roster if it changed since last time.
    pub fn names(&mut self, names: Vec<(u8, String, Team, bool)>) {
        if names != self.last_names {
            self.write(&DemoRecord::Names(names.clone()));
            self.last_names = names;
        }
    }

    pub fn flush(&mut self) {
        let _ = self.out.flush();
    }
}

impl Drop for DemoWriter {
    fn drop(&mut self) {
        self.flush();
    }
}

/// Read every record of a demo file (a truncated last record is ignored,
/// so demos of crashed servers still play).
pub fn read_demo(data: &[u8]) -> anyhow::Result<Vec<DemoRecord>> {
    anyhow::ensure!(data.len() >= 8 && &data[..8] == MAGIC, "not a STRAFE demo");
    let mut r = &data[8..];
    let mut out = Vec::new();
    let mut len = [0u8; 4];
    while r.read_exact(&mut len).is_ok() {
        let n = u32::from_le_bytes(len) as usize;
        if n > r.len() {
            break;
        }
        let (rec, rest) = r.split_at(n);
        out.push(bincode::deserialize(rec)?);
        r = rest;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demos_round_trip_and_survive_truncation() {
        let path = std::env::temp_dir().join(format!("strafe-demo-{}.dem", std::process::id()));
        let path = path.to_string_lossy().to_string();
        {
            let mut w = DemoWriter::create(&path).unwrap();
            w.write(&DemoRecord::Header { version: DEMO_VERSION, server: "s".into(), map: "name A".into(), mode: GameMode::Deathmatch, started: 1 });
            w.names(vec![(1, "a".into(), Team::None, false)]);
            w.names(vec![(1, "a".into(), Team::None, false)]); // unchanged: not written again
            let p = DemoPlayer { id: 1, pos: Vec3::ONE, vel: Vec3::ZERO, yaw: 0.5, pitch: 0.0, ducked: false, on_ground: true, alive: true, weapon: WeaponKind::Railgun, health: 100 };
            w.write(&DemoRecord::Frame { tick: 3, players: vec![p] });
            w.write(&DemoRecord::Event { tick: 4, event: GameEvent::Info { text: "hi".into() } });
        }
        let mut data = std::fs::read(&path).unwrap();
        let recs = read_demo(&data).unwrap();
        assert_eq!(recs.len(), 4);
        assert!(matches!(&recs[2], DemoRecord::Frame { tick: 3, players } if players[0].weapon == WeaponKind::Railgun));
        data.truncate(data.len() - 3);
        assert_eq!(read_demo(&data).unwrap().len(), 3, "a cut-off record is skipped");
        assert!(read_demo(b"nope").is_err());
        let _ = std::fs::remove_file(path);
    }
}
