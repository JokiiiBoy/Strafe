//! Server-side anticheat. The server is already authoritative (clients only
//! send inputs), so this covers what's left:
//!
//! - **Speedhacks**: each player gets one command per tick (with a small
//!   burst allowance), so sending commands faster doesn't move you faster.
//! - **Bad input**: NaN angles, out-of-range values and unknown buttons are
//!   dropped.
//! - **Wallhacks**: enemies you can't see (and aren't close enough to hear)
//!   are sent without their position, so there's nothing to reveal.
//! - **Aimbots**: kills right after a big snap of the view onto the target,
//!   and implausible headshot ratios, are tracked; flagged players are
//!   logged and (if configured) kicked and banned.
//! - **Bans**: kept in a file, by IP, with optional expiry.

use crate::shared::movement::MoveState;
use crate::shared::player::{buttons, UserCmd};
use rust_engine::collision::CollisionWorld;
use rust_engine::glam::Vec3;
use std::collections::VecDeque;
use std::net::IpAddr;

/// Commands a player may have banked (absorbs network jitter after a stall).
pub const MAX_CREDIT: f32 = 8.0;
/// Enemies closer than this are always sent (you can hear them).
pub const HEAR_RADIUS: f32 = 14.0;
/// Seconds an enemy stays sent after it was last visible (no popping).
pub const VISIBLE_HOLD_TICKS: u32 = 20;

/// Make a command safe to simulate. Returns false if it must be dropped.
/// Valid values are never altered (even by rounding): the client predicts
/// with exactly the command it sent.
pub fn sanitize(cmd: &mut UserCmd) -> bool {
    if !cmd.yaw.is_finite() || !cmd.pitch.is_finite() || !cmd.view_tick.is_finite() || cmd.yaw.abs() > 1.0e6 {
        return false;
    }
    cmd.forward = cmd.forward.clamp(-1, 1);
    cmd.side = cmd.side.clamp(-1, 1);
    cmd.buttons &= buttons::JUMP | buttons::CROUCH | buttons::WALK | buttons::ATTACK | buttons::ALT | buttons::RELOAD;
    if cmd.select > 10 {
        cmd.select = 0;
    }
    true
}

/// Can `viewer` (eye position, plus a little lead for latency) see any part
/// of a player at `target`?
pub fn can_see(world: &CollisionWorld, eye: Vec3, viewer_vel: Vec3, target: &MoveState) -> bool {
    let lead = 0.15; // seconds of movement to look ahead on both sides
    let eyes = [eye, eye + Vec3::new(viewer_vel.x, 0.0, viewer_vel.z) * lead];
    let h = target.height();
    let ahead = Vec3::new(target.vel.x, 0.0, target.vel.z) * lead;
    let points = [0.15, h * 0.55, h - 0.1].map(|y| target.pos + Vec3::Y * y);
    eyes.iter().any(|e| points.iter().any(|p| !world.trace_ray(*e, *p).hit() || !world.trace_ray(*e, *p + ahead).hit()))
}

/// Per-player aim statistics.
#[derive(Default, Clone)]
pub struct AimStats {
    /// Recent view directions (one per command), newest last.
    pub views: VecDeque<Vec3>,
    /// Recent hitscan kills: (was a snap, was a headshot).
    pub kills: VecDeque<(bool, bool)>,
    /// Commands dropped for arriving too fast / being invalid.
    pub overflow: u32,
    pub invalid: u32,
    pub flagged: Option<String>,
}

/// Degrees the view turned in the last few commands before a shot.
pub fn recent_turn(views: &VecDeque<Vec3>, ticks: usize) -> f32 {
    let (Some(last), Some(first)) = (views.back(), views.iter().rev().nth(ticks)) else { return 0.0 };
    first.dot(*last).clamp(-1.0, 1.0).acos().to_degrees()
}

impl AimStats {
    pub fn record_view(&mut self, dir: Vec3) {
        self.views.push_back(dir);
        while self.views.len() > 8 {
            self.views.pop_front();
        }
    }

    /// Record a hitscan kill. `aim_error` is the angle (degrees) between the
    /// shot and the exact direction to where it hit.
    pub fn record_kill(&mut self, headshot: bool) {
        // A snap: the view swung more than 40 degrees in 3 commands (~47 ms)
        // and landed on a kill. Humans flick too, but rarely kill after it.
        let snap = recent_turn(&self.views, 3) > 40.0;
        self.kills.push_back((snap, headshot));
        while self.kills.len() > 30 {
            self.kills.pop_front();
        }
    }

    /// Why this player looks like they're cheating, if they do.
    pub fn verdict(&self) -> Option<String> {
        let n = self.kills.len();
        let snaps = self.kills.iter().filter(|k| k.0).count();
        let heads = self.kills.iter().filter(|k| k.1).count();
        if n >= 10 && snaps >= 6 && snaps * 2 >= n {
            return Some(format!("aim snaps: {snaps} of the last {n} hitscan kills came right after a 40+ degree flick"));
        }
        if n >= 25 && heads * 100 >= n * 88 {
            return Some(format!("headshots: {heads} of the last {n} hitscan kills"));
        }
        if self.overflow > 640 {
            return Some(format!("speedhack: {} commands arrived faster than real time", self.overflow));
        }
        if self.invalid > 64 {
            return Some(format!("{} invalid commands", self.invalid));
        }
        None
    }
}

/// A ban: IP, Unix time it ends (0 = never), name when banned, reason.
#[derive(Debug, Clone, PartialEq)]
pub struct Ban {
    pub ip: IpAddr,
    pub until: u64,
    pub name: String,
    pub reason: String,
}

pub fn now_unix() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Bans kept in a text file: `ip until name | reason` per line.
#[derive(Default)]
pub struct BanList {
    pub path: String,
    pub bans: Vec<Ban>,
}

impl BanList {
    pub fn load(path: &str) -> Self {
        let mut list = BanList { path: path.to_string(), bans: Vec::new() };
        if let Ok(text) = std::fs::read_to_string(path) {
            for line in text.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')) {
                let (head, reason) = line.split_once('|').unwrap_or((line, ""));
                let mut it = head.split_whitespace();
                let (Some(ip), Some(until)) = (it.next().and_then(|s| s.parse().ok()), it.next().and_then(|s| s.parse().ok())) else { continue };
                list.bans.push(Ban { ip, until, name: it.collect::<Vec<_>>().join(" "), reason: reason.trim().to_string() });
            }
        }
        list
    }

    pub fn save(&self) {
        if self.path.is_empty() {
            return;
        }
        let mut text = String::from("# ip  until(unix, 0 = forever)  name | reason\n");
        for b in &self.bans {
            text.push_str(&format!("{} {} {} | {}\n", b.ip, b.until, b.name, b.reason));
        }
        if let Err(e) = std::fs::write(&self.path, text) {
            log::warn!("can't save bans to {}: {e}", self.path);
        }
    }

    /// The active ban for an address, if any (expired bans are dropped).
    pub fn check(&mut self, ip: IpAddr) -> Option<Ban> {
        let now = now_unix();
        let before = self.bans.len();
        self.bans.retain(|b| b.until == 0 || b.until > now);
        if self.bans.len() != before {
            self.save();
        }
        self.bans.iter().find(|b| b.ip == ip).cloned()
    }

    pub fn add(&mut self, ip: IpAddr, minutes: u64, name: &str, reason: &str) {
        self.bans.retain(|b| b.ip != ip);
        let until = if minutes == 0 { 0 } else { now_unix() + minutes * 60 };
        self.bans.push(Ban { ip, until, name: name.to_string(), reason: reason.to_string() });
        self.save();
    }

    pub fn remove(&mut self, ip: IpAddr) -> bool {
        let before = self.bans.len();
        self.bans.retain(|b| b.ip != ip);
        self.save();
        self.bans.len() != before
    }
}

/// Append a line to the anticheat log (and the server log).
pub fn log_flag(path: &str, line: &str) {
    log::warn!("[anticheat] {line}");
    if path.is_empty() {
        return;
    }
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{} {line}", now_unix());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_engine::collision::Brush;

    #[test]
    fn sanitize_rejects_nan_and_clamps() {
        let mut cmd = UserCmd { forward: 100, side: -50, pitch: 9.0, buttons: 0xFF, select: 77, ..Default::default() };
        assert!(sanitize(&mut cmd));
        assert_eq!((cmd.forward, cmd.side, cmd.select), (1, -1, 0));
        assert!(cmd.buttons & 0xC0 == 0);
        let mut bad = UserCmd { yaw: f32::NAN, ..Default::default() };
        assert!(!sanitize(&mut bad));
    }

    #[test]
    fn walls_hide_players() {
        let world = CollisionWorld::new(vec![Brush::cuboid(Vec3::new(-5.0, 0.0, 4.0), Vec3::new(5.0, 4.0, 5.0))]);
        let eye = Vec3::new(0.0, 1.6, 0.0);
        let hidden = MoveState { pos: Vec3::new(0.0, 0.0, 10.0), ..Default::default() };
        let open = MoveState { pos: Vec3::new(15.0, 0.0, 8.0), ..Default::default() };
        assert!(!can_see(&world, eye, Vec3::ZERO, &hidden));
        assert!(can_see(&world, eye, Vec3::ZERO, &open));
        // Running toward the corner: seen a little early (no pop-in).
        let standing = MoveState { pos: Vec3::new(12.0, 0.0, 10.0), ..Default::default() };
        let peeking = MoveState { vel: Vec3::new(6.0, 0.0, 0.0), ..standing };
        assert!(!can_see(&world, eye, Vec3::ZERO, &standing));
        assert!(can_see(&world, eye, Vec3::ZERO, &peeking));
    }

    #[test]
    fn snapping_aim_is_flagged_and_normal_aim_is_not() {
        let mut human = AimStats::default();
        for k in 0..20 {
            // Smooth tracking: a few degrees per command.
            for t in 0..4 {
                let a = (k as f32 * 0.3 + t as f32 * 0.03).sin();
                human.record_view(Vec3::new(a, 0.0, -1.0).normalize());
            }
            human.record_kill(k % 3 == 0);
        }
        assert_eq!(human.verdict(), None);

        let mut bot = AimStats::default();
        for k in 0..12 {
            bot.record_view(Vec3::NEG_Z);
            bot.record_view(Vec3::NEG_Z);
            bot.record_view(Vec3::NEG_Z);
            // Instant 90 degree snap onto the target, then the kill.
            bot.record_view(if k % 2 == 0 { Vec3::X } else { Vec3::NEG_X });
            bot.record_kill(true);
        }
        assert!(bot.verdict().is_some_and(|v| v.contains("snap")), "{:?}", bot.verdict());
    }

    #[test]
    fn bans_persist_and_expire() {
        let path = std::env::temp_dir().join(format!("strafe-bans-{}.txt", std::process::id()));
        let path = path.to_string_lossy().to_string();
        let ip: IpAddr = "10.0.0.7".parse().unwrap();
        let mut list = BanList::load(&path);
        list.add(ip, 0, "cheater", "aimbot");
        let mut again = BanList::load(&path);
        assert_eq!(again.check(ip).map(|b| b.reason), Some("aimbot".into()));
        assert!(again.remove(ip) && again.check(ip).is_none());
        again.bans.push(Ban { ip, until: 1, name: "old".into(), reason: "expired".into() });
        assert!(again.check(ip).is_none(), "expired bans don't count");
        let _ = std::fs::remove_file(path);
    }
}
