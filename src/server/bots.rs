//! Simple server-side bots: wander between spawn points, spot enemies with
//! line-of-sight checks, aim with human-like reaction time and error, strafe
//! while fighting.

use crate::shared::map::Map;
use crate::shared::movement::{MoveConfig, CROUCH_EYE, STAND_EYE};
use crate::shared::player::{buttons, PlayerState, UserCmd};
use crate::shared::weapons::WeaponKind;
use crate::shared::TICK_DT;
use rust_engine::glam::{Vec2, Vec3};

pub const BOT_NAMES: [&str; 12] =
    ["Fragbot", "Ziggy", "Hopper", "Noscope", "Kevlar", "Glitch", "Raptor", "Spray", "Dinky", "Flick", "Echo", "Mantis"];

pub struct Seen {
    pub id: u8,
    pub pos: Vec3,
    pub ducked: bool,
    pub alive: bool,
    pub team: crate::shared::rules::Team,
}

pub struct Bot {
    rng: u32,
    skill: f32,
    seq: u32,
    target: Vec3,
    target_time: f32,
    enemy: Option<u8>,
    seen_for: f32,
    aim_error: Vec2,
    error_timer: f32,
    strafe: f32,
    strafe_timer: f32,
    stuck_timer: f32,
    last_pos: Vec3,
    burst: f32,
    want: WeaponKind,
    /// Distance to the enemy we were fighting last tick (picks the weapon).
    enemy_dist: Option<f32>,
    /// Points to pass on the way to `target` (both ends of a bridge over lava).
    waypoints: Vec<Vec3>,
    yaw: f32,
    pitch: f32,
}

/// If walking straight from `from` to `to` crosses lava at floor level,
/// the best place to cross instead: the near and far ends of solid ground
/// over the lava (a bridge).
pub fn lava_detour(map: &Map, from: Vec3, to: Vec3) -> Option<[Vec3; 2]> {
    for &(lo, hi) in &map.lava {
        if from.y > hi.y + 2.0 && to.y > hi.y + 2.0 {
            continue; // both well above it
        }
        // Segment vs the lava's footprint (2D slab test).
        let d = Vec2::new(to.x - from.x, to.z - from.z);
        let (mut t0, mut t1) = (0.0f32, 1.0f32);
        for (o, dd, a, b) in [(from.x, d.x, lo.x, hi.x), (from.z, d.y, lo.z, hi.z)] {
            if dd.abs() < 1e-6 {
                if o < a || o > b {
                    t0 = 2.0;
                }
                continue;
            }
            let (ta, tb) = ((a - o) / dd, (b - o) / dd);
            t0 = t0.max(ta.min(tb));
            t1 = t1.min(ta.max(tb));
        }
        if t0 > t1 {
            continue;
        }
        // Sample along the lava's long axis for solid ground above the surface.
        let along_x = hi.x - lo.x >= hi.z - lo.z;
        let (start, end) = if along_x { (lo.x, hi.x) } else { (lo.z, hi.z) };
        let mid_other = if along_x { (lo.z + hi.z) * 0.5 } else { (lo.x + hi.x) * 0.5 };
        let mut best: Option<(f32, Vec3)> = None;
        let mut a = start + 0.5;
        while a < end {
            let (x, z) = if along_x { (a, mid_other) } else { (mid_other, a) };
            let top = Vec3::new(x, hi.y + 3.0, z);
            let tr = map.world.trace_ray(top, Vec3::new(x, lo.y - 0.5, z));
            // A walkable bridge: near the floor, not the inside of a tall block.
            if tr.hit() && !tr.start_solid && tr.end.y > hi.y - 0.05 && tr.end.y < hi.y + 1.5 {
                let p = Vec3::new(x, tr.end.y, z);
                let cost = p.distance(from) + p.distance(to);
                if best.is_none_or(|b| cost < b.0) {
                    best = Some((cost, p));
                }
            }
            a += 1.0;
        }
        return best.map(|(_, p)| {
            // Step onto the bridge from our side and off it on the far side.
            let (near_edge, far_edge, mine) = if along_x { (lo.z, hi.z, from.z) } else { (lo.x, hi.x, from.x) };
            let (a, b) = if mine < (near_edge + far_edge) * 0.5 { (near_edge - 1.0, far_edge + 1.0) } else { (far_edge + 1.0, near_edge - 1.0) };
            let at = |c: f32| if along_x { Vec3::new(p.x, p.y, c) } else { Vec3::new(c, p.y, p.z) };
            [at(a), at(b)]
        });
    }
    None
}

fn angles_to(d: Vec3) -> (f32, f32) {
    let horiz = Vec2::new(d.x, d.z).length();
    (d.x.atan2(-d.z), d.y.atan2(horiz))
}

fn wrap(a: f32) -> f32 {
    (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

impl Bot {
    pub fn new(seed: u32, skill: f32) -> Self {
        Self {
            rng: seed.max(1),
            skill: skill.clamp(0.05, 1.0),
            seq: 0,
            target: Vec3::ZERO,
            target_time: 0.0,
            enemy: None,
            seen_for: 0.0,
            aim_error: Vec2::ZERO,
            error_timer: 0.0,
            strafe: 1.0,
            strafe_timer: 0.0,
            stuck_timer: 0.0,
            last_pos: Vec3::ZERO,
            burst: 0.0,
            want: WeaponKind::Machinegun,
            enemy_dist: None,
            waypoints: Vec::new(),
            yaw: 0.0,
            pitch: 0.0,
        }
    }

    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        self.rng as f32 / u32::MAX as f32
    }

    pub fn pick_weapon(&mut self) -> WeaponKind {
        let r = self.rand();
        const PREFS: [(f32, WeaponKind); 8] = [
            (0.18, WeaponKind::Rocket),
            (0.32, WeaponKind::Flak),
            (0.46, WeaponKind::Shock),
            (0.58, WeaponKind::Railgun),
            (0.70, WeaponKind::Lightning),
            (0.82, WeaponKind::Shotgun),
            (0.90, WeaponKind::Grenade),
            (1.01, WeaponKind::Machinegun),
        ];
        self.want = PREFS.iter().find(|(p, _)| r < *p).map_or(WeaponKind::Machinegun, |(_, w)| *w);
        self.enemy = None;
        self.want
    }

    /// Wander toward a random spawn point or item pickup.
    fn new_target(&mut self, map: &Map) {
        let n = map.spawns.len() + map.items.len();
        let i = (self.rand() * n as f32) as usize % n;
        self.target = if i < map.spawns.len() { map.spawns[i].pos } else { map.items[i - map.spawns.len()].pos };
        self.target_time = 0.0;
        self.waypoints.clear();
    }

    pub fn think(
        &mut self,
        my_id: u8,
        my_team: crate::shared::rules::Team,
        me: &PlayerState,
        players: &[Seen],
        map: &Map,
        cfg: &MoveConfig,
    ) -> UserCmd {
        self.seq += 1;
        let mut cmd = UserCmd { seq: self.seq, yaw: self.yaw, pitch: self.pitch, ..Default::default() };
        if !me.alive {
            self.yaw = me.yaw;
            return cmd;
        }
        // Use the preferred weapon if owned and loaded, else the best one we have.
        let has = |w: WeaponKind| me.weapon.owns(w) && (w.def().mag == 0 || me.weapon.mags[w.index()] > 0 || me.weapon.reserves[w.index()] > 0);
        // In a fight, use the right tool for the range; otherwise the favorite.
        let for_range = self.enemy_dist.and_then(|d| {
            let order: &[WeaponKind] = if d < 5.0 {
                &[WeaponKind::Shotgun, WeaponKind::Flak, WeaponKind::Lightning, WeaponKind::Rocket, WeaponKind::Machinegun]
            } else if d < 26.0 {
                &[WeaponKind::Rocket, WeaponKind::Flak, WeaponKind::Lightning, WeaponKind::Shock, WeaponKind::Railgun, WeaponKind::Shotgun, WeaponKind::Machinegun]
            } else {
                &[WeaponKind::Railgun, WeaponKind::Shock, WeaponKind::Machinegun, WeaponKind::Rocket]
            };
            // Favor the bot's own preference if it suits the range.
            if order.contains(&self.want) && has(self.want) {
                return Some(self.want);
            }
            order.iter().copied().find(|w| has(*w))
        });
        let want = if let Some(w) = for_range {
            w
        } else if has(self.want) {
            self.want
        } else {
            [
                WeaponKind::Rocket,
                WeaponKind::Flak,
                WeaponKind::Shock,
                WeaponKind::Railgun,
                WeaponKind::Lightning,
                WeaponKind::Shotgun,
                WeaponKind::Grenade,
                WeaponKind::Machinegun,
            ]
            .into_iter()
            .find(|w| has(*w))
            .unwrap_or(WeaponKind::Hammer)
        };
        if me.weapon.current != want {
            cmd.select = want.slot();
        }
        let eye = me.mv.eye();

        // Find the closest visible enemy.
        let mut best: Option<(f32, u8, Vec3)> = None;
        let enemy = |p: &&Seen| my_team == crate::shared::rules::Team::None || p.team != my_team;
        for p in players.iter().filter(|p| p.alive && p.id != my_id).filter(enemy) {
            let aim = p.pos + Vec3::Y * if p.ducked { CROUCH_EYE - 0.35 } else { STAND_EYE - 0.4 };
            // Splash weapons: aim at the feet like a real player.
            let splash = matches!(me.weapon.current, WeaponKind::Rocket | WeaponKind::Grenade);
            let aim = if splash { p.pos + Vec3::Y * 0.25 } else { aim };
            let d = aim.distance(eye);
            if d > 70.0 || best.is_some_and(|b| b.0 < d) {
                continue;
            }
            if !map.world.trace_ray(eye, aim).hit() {
                best = Some((d, p.id, aim));
            }
        }

        self.strafe_timer -= TICK_DT;
        if self.strafe_timer <= 0.0 {
            self.strafe = if self.rand() < 0.5 { -1.0 } else { 1.0 };
            self.strafe_timer = 0.3 + self.rand() * 0.7;
        }

        self.enemy_dist = best.map(|b| b.0);
        if let Some((dist, id, aim)) = best {
            if self.enemy != Some(id) {
                self.enemy = Some(id);
                self.seen_for = 0.0;
                self.aim_error = Vec2::new(self.rand() - 0.5, self.rand() - 0.5) * 0.5;
            }
            self.seen_for += TICK_DT;
            // Aim error shrinks while tracking, faster for skilled bots.
            self.error_timer -= TICK_DT;
            if self.error_timer <= 0.0 {
                let wobble = (1.0 - self.skill) * 0.08 + 0.01;
                self.aim_error = self.aim_error * 0.4 + Vec2::new(self.rand() - 0.5, self.rand() - 0.5) * wobble;
                self.error_timer = 0.25;
            }
            let (want_yaw, want_pitch) = angles_to(aim - eye);
            let target_yaw = want_yaw + self.aim_error.x;
            let target_pitch = want_pitch + self.aim_error.y;
            let turn = (4.0 + 10.0 * self.skill) * TICK_DT;
            self.yaw += wrap(target_yaw - self.yaw).clamp(-turn, turn);
            self.pitch += (target_pitch - self.pitch).clamp(-turn, turn);

            let reaction = 0.55 - 0.35 * self.skill;
            let off = wrap(want_yaw - self.yaw).abs() + (want_pitch - self.pitch).abs();
            let on_target = off < (0.6 / dist.max(1.0)).max(0.02);

            if me.weapon.current == WeaponKind::Railgun && me.weapon.zoom == 0 && dist > 25.0 && self.seen_for > 0.1 {
                cmd.buttons |= buttons::ALT; // scope in
            }
            let mut shooting = false;
            if self.seen_for > reaction && on_target {
                match me.weapon.current {
                    WeaponKind::Hammer => {} // handled below
                    WeaponKind::Machinegun => {
                        // Bursts, so it's not a laser.
                        self.burst += TICK_DT;
                        if self.burst < 0.5 {
                            cmd.buttons |= buttons::ATTACK;
                            shooting = true;
                        } else if self.burst > 0.75 {
                            self.burst = 0.0;
                        }
                    }
                    _ => {
                        if self.seq.is_multiple_of(2) {
                            cmd.buttons |= buttons::ATTACK;
                        }
                        shooting = true;
                    }
                }
            }
            if me.weapon.current == WeaponKind::Hammer {
                // Charge up while running in, smash when close.
                cmd.forward = 1;
                if dist > 1.8 {
                    cmd.buttons |= buttons::ATTACK;
                }
            } else {
                if !shooting {
                    cmd.side = self.strafe as i8;
                }
                if dist < 3.0 {
                    cmd.forward = -1;
                }
            }
        } else {
            self.enemy = None;
            self.target_time += TICK_DT;
            let to = self.target - me.mv.pos;
            if Vec2::new(to.x, to.z).length() < 1.5 || self.target_time > 12.0 || self.target == Vec3::ZERO {
                self.new_target(map);
            }
            // Don't walk into lava: go via a bridge when the way is blocked.
            let mut goal = self.target;
            if let Some(&w) = self.waypoints.first() {
                if Vec2::new(w.x - me.mv.pos.x, w.z - me.mv.pos.z).length() < 1.0 {
                    self.waypoints.remove(0);
                }
            } else if let Some(path) = lava_detour(map, me.mv.pos, self.target) {
                self.waypoints = path.to_vec();
            }
            if let Some(&w) = self.waypoints.first() {
                goal = w;
            }
            let (yaw, _) = angles_to(goal - me.mv.pos);
            let turn = 5.0 * TICK_DT;
            self.yaw += wrap(yaw - self.yaw).clamp(-turn, turn);
            self.pitch *= 0.9;
            cmd.forward = 1;
            // Bunny hop now and then, like a real player.
            if me.mv.horizontal_speed() > cfg.max_speed * 0.7 && self.rand() < 0.02 {
                cmd.buttons |= buttons::JUMP;
            }
            if me.weapon.zoom > 0 && self.seq.is_multiple_of(2) {
                cmd.buttons |= buttons::ALT; // cycle zoom back out
            }
        }

        // Stuck detection: jump and pick a new destination.
        self.stuck_timer += TICK_DT;
        if self.stuck_timer > 1.0 {
            let moved = me.mv.pos.distance(self.last_pos);
            if moved < 0.5 && self.enemy.is_none() {
                cmd.buttons |= buttons::JUMP;
                self.new_target(map);
            }
            self.last_pos = me.mv.pos;
            self.stuck_timer = 0.0;
        }

        cmd.yaw = self.yaw;
        cmd.pitch = self.pitch.clamp(-1.5, 1.5);
        cmd
    }
}
