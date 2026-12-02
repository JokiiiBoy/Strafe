//! Demo playback data: frames, events and rosters from a recorded match,
//! sampled at any time for the viewer (`strafe --demo FILE`).

use crate::shared::demo::{read_demo, DemoPlayer, DemoRecord, Roster};
use crate::shared::protocol::GameEvent;
use crate::shared::rules::{GameMode, Team};
use rust_engine::glam::Vec3;

pub struct DemoView {
    pub server: String,
    pub map: String,
    pub mode: GameMode,
    pub frames: Vec<(u32, Vec<DemoPlayer>)>,
    pub events: Vec<(u32, GameEvent)>,
    pub rosters: Vec<(u32, Roster)>,
    /// Playback position in server ticks.
    pub t: f64,
    pub speed: f32,
    pub paused: bool,
    /// Player whose eyes we watch through (None = free camera).
    pub follow: Option<u8>,
    pub cam_pos: Vec3,
    pub cam_yaw: f32,
    pub cam_pitch: f32,
    /// Next event to play.
    pub next_event: usize,
}

impl DemoView {
    pub fn load(path: &str) -> anyhow::Result<Self> {
        let data = std::fs::read(path).map_err(|e| anyhow::anyhow!("can't read {path}: {e}"))?;
        let mut view = DemoView {
            server: String::new(),
            map: crate::shared::map::DEFAULT_MAP.to_string(),
            mode: GameMode::Deathmatch,
            frames: Vec::new(),
            events: Vec::new(),
            rosters: Vec::new(),
            t: 0.0,
            speed: 1.0,
            paused: false,
            follow: None,
            cam_pos: Vec3::new(0.0, 12.0, 30.0),
            cam_yaw: 0.0,
            cam_pitch: -0.3,
            next_event: 0,
        };
        let mut last_tick = 0;
        for rec in read_demo(&data)? {
            match rec {
                DemoRecord::Header { server, map, mode, .. } => {
                    view.server = server;
                    view.map = map;
                    view.mode = mode;
                }
                DemoRecord::Names(n) => view.rosters.push((last_tick, n)),
                DemoRecord::Frame { tick, players } => {
                    last_tick = tick;
                    view.frames.push((tick, players));
                }
                DemoRecord::Event { tick, event } => view.events.push((tick, event)),
            }
        }
        anyhow::ensure!(!view.frames.is_empty(), "the demo has no frames");
        view.t = view.start() as f64;
        Ok(view)
    }

    pub fn start(&self) -> u32 {
        self.frames.first().map_or(0, |f| f.0)
    }
    pub fn end(&self) -> u32 {
        self.frames.last().map_or(0, |f| f.0)
    }

    /// Players at the current time, interpolated between frames.
    pub fn sample(&self) -> Vec<DemoPlayer> {
        let i = self.frames.partition_point(|f| (f.0 as f64) <= self.t);
        let (a, b) = match i {
            0 => (&self.frames[0], &self.frames[0]),
            n if n >= self.frames.len() => (self.frames.last().unwrap(), self.frames.last().unwrap()),
            n => (&self.frames[n - 1], &self.frames[n]),
        };
        let span = (b.0 - a.0).max(1) as f64;
        let k = ((self.t - a.0 as f64) / span).clamp(0.0, 1.0) as f32;
        b.1.iter()
            .map(|pb| match a.1.iter().find(|p| p.id == pb.id) {
                Some(pa) if pa.pos.distance(pb.pos) < 5.0 && pa.alive == pb.alive => {
                    let dy = (pb.yaw - pa.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                    DemoPlayer { pos: pa.pos.lerp(pb.pos, k), yaw: pa.yaw + dy * k, pitch: pa.pitch + (pb.pitch - pa.pitch) * k, ..*pb }
                }
                _ => *pb,
            })
            .collect()
    }

    /// Who was playing at the current time.
    pub fn roster(&self) -> &[(u8, String, Team, bool)] {
        let i = self.rosters.partition_point(|r| (r.0 as f64) <= self.t);
        self.rosters.get(i.saturating_sub(1)).map_or(&[], |r| &r.1)
    }

    /// Jump to a time; events in between are skipped.
    pub fn seek(&mut self, t: f64) {
        self.t = t.clamp(self.start() as f64, self.end() as f64);
        self.next_event = self.events.partition_point(|e| (e.0 as f64) <= self.t);
    }

    /// Advance playback by `ticks`; returns the events passed.
    pub fn advance(&mut self, ticks: f64) -> Vec<GameEvent> {
        self.t = (self.t + ticks).min(self.end() as f64);
        let mut out = Vec::new();
        while let Some((tick, e)) = self.events.get(self.next_event) {
            if *tick as f64 > self.t {
                break;
            }
            out.push(e.clone());
            self.next_event += 1;
        }
        out
    }

    /// Follow the next (or previous) living player.
    pub fn cycle_follow(&mut self, dir: i32) {
        let ids: Vec<u8> = self.sample().iter().filter(|p| p.alive).map(|p| p.id).collect();
        if ids.is_empty() {
            return;
        }
        let cur = self.follow.and_then(|f| ids.iter().position(|i| *i == f));
        let next = match cur {
            Some(i) => (i as i32 + dir).rem_euclid(ids.len() as i32) as usize,
            None => 0,
        };
        self.follow = Some(ids[next]);
    }
}
