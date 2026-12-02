//! Server-side bots. They spot enemies by line of sight and aim with a
//! human-like reaction time and error that shrinks while they track, lead
//! moving targets (and arc grenades), keep the right range for their weapon,
//! dodge, chase where they last saw you, turn toward whoever shoots them,
//! pick up health, armor and power weapons when they need them, and
//! bunnyhop and air-strafe to get around.

use crate::shared::map::Map;
use crate::shared::movement::{MoveConfig, CROUCH_EYE, STAND_EYE};
use crate::shared::player::{buttons, PlayerState, UserCmd};
use crate::shared::weapons::{FireMode, WeaponKind};
use crate::shared::TICK_DT;
use rust_engine::glam::{Vec2, Vec3};

pub const BOT_NAMES: [&str; 12] =
    ["Fragbot", "Ziggy", "Hopper", "Noscope", "Kevlar", "Glitch", "Raptor", "Spray", "Dinky", "Flick", "Echo", "Mantis"];

pub struct Seen {
    pub id: u8,
    pub pos: Vec3,
    pub vel: Vec3,
    pub health: i32,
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
    /// Where an enemy was last seen (or shot us from) and how long ago.
    last_seen: Option<(u8, Vec3, f32)>,
    /// Someone just hurt us from here (set by the server).
    hurt_from: Option<(u8, Vec3)>,
    /// Air-strafe direction while hopping, and when to switch it.
    hop_side: f32,
    hop_timer: f32,
    /// Seconds until the next dodge jump is allowed.
    dodge_timer: f32,
    /// Going for this item index (target is its position).
    item_goal: Option<usize>,
    /// Items we couldn't reach recently: (index, seconds left to ignore it).
    unreachable: Vec<(usize, f32)>,
}

/// Seconds a bot keeps chasing an enemy it lost sight of.
const CHASE_TIME: f32 = 3.5;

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

/// Is there floor (not lava, not the void) under this point within a short drop?
pub fn safe_ground(map: &Map, at: Vec3) -> bool {
    let top = at + Vec3::Y * 0.5;
    let tr = map.world.trace_ray(top, top - Vec3::Y * 6.0);
    // Walkable floor only: bots can't surf, so a steep slope over the void counts as a drop.
    tr.hit() && tr.normal.y > 0.7 && !map.in_lava(tr.end + Vec3::Y * 0.02) && tr.end.y > map.kill_y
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
            last_seen: None,
            hurt_from: None,
            hop_side: 1.0,
            hop_timer: 0.0,
            dodge_timer: 0.0,
            item_goal: None,
            unreachable: Vec::new(),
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

    /// Called by the server when an enemy damages this bot.
    pub fn on_hurt(&mut self, attacker: u8, from: Vec3) {
        self.hurt_from = Some((attacker, from));
    }

    /// Pick something worth walking to: health when hurt, armor, power
    /// weapons we don't have; otherwise a random spot.
    fn choose_goal(&mut self, me: &PlayerState, map: &Map, items_up: &[bool]) {
        use crate::shared::map::ItemKind;
        let mut best: Option<(f32, usize)> = None;
        for (k, it) in map.items.iter().enumerate() {
            // Skip taken items, ones high above us (bots don't parkour) and
            // ones we recently failed to reach.
            if !items_up.get(k).copied().unwrap_or(false) || it.pos.y > me.mv.pos.y + 4.5 || self.unreachable.iter().any(|u| u.0 == k) {
                continue;
            }
            let value = match it.kind {
                ItemKind::Health if me.health < 100 => (100 - me.health) as f32 * 1.2,
                ItemKind::Mega if me.health < 200 => 120.0 + (100 - me.health).max(0) as f32,
                ItemKind::Armor if me.armor < 150 => 50.0 - me.armor as f32 * 0.2,
                ItemKind::HeavyArmor if me.armor < 200 => 100.0 - me.armor as f32 * 0.3,
                ItemKind::Weapon(w) if !me.weapon.owns(w) => 70.0,
                ItemKind::Weapon(w) if me.weapon.mags[w.index()] < w.def().mag / 3 => 25.0,
                _ => 0.0,
            };
            if value <= 0.0 {
                continue;
            }
            let score = value / (it.pos.distance(me.mv.pos) + 8.0);
            if best.is_none_or(|b| score > b.0) {
                best = Some((score, k));
            }
        }
        match best.filter(|b| b.0 > 0.6 || self.rand() < 0.7) {
            Some((_, k)) => {
                self.target = map.items[k].pos;
                self.item_goal = Some(k);
                self.target_time = 0.0;
                self.waypoints.clear();
            }
            None => {
                self.new_target(map);
                self.item_goal = None;
            }
        }
    }

    /// Steer toward `goal`: run, and bunnyhop with air strafing when
    /// there's room to build speed.
    fn travel(&mut self, cmd: &mut UserCmd, me: &PlayerState, goal: Vec3, cfg: &MoveConfig) {
        let (goal_yaw, _) = angles_to(goal - me.mv.pos);
        let flat = Vec2::new(goal.x - me.mv.pos.x, goal.z - me.mv.pos.z).length();
        let hop = flat > 6.0 && self.skill > 0.15 && cfg.auto_bhop;
        cmd.forward = 1;
        let speed = me.mv.horizontal_speed();
        let mut yaw = goal_yaw;
        if hop && !me.mv.on_ground && speed > 1.0 {
            // Perfect air strafe: put the wish direction at the angle where
            // air acceleration adds the most speed, curving toward the goal.
            let vel_yaw = me.mv.vel.x.atan2(-me.mv.vel.z);
            let to_goal = wrap(goal_yaw - vel_yaw);
            self.hop_timer -= TICK_DT;
            if to_goal.abs() > 0.15 {
                self.hop_side = to_goal.signum();
            } else if self.hop_timer <= 0.0 {
                self.hop_side = -self.hop_side; // weave when already on course
                self.hop_timer = 0.3;
            }
            let add = cfg.air_accelerate * cfg.max_speed * TICK_DT;
            // Gain is min(add, cap - v.w): with strong air acceleration the
            // best wish direction is perpendicular to the velocity.
            let best = ((cfg.air_wish_cap - add).max(0.0) / speed).clamp(-1.0, 1.0).acos();
            // Less skilled bots strafe less precisely.
            let sloppy = (1.0 - self.skill) * 0.25;
            yaw = vel_yaw + self.hop_side * (best - sloppy).max(0.3);
            self.yaw = yaw;
        } else {
            let turn = 8.0 * TICK_DT;
            self.yaw += wrap(yaw - self.yaw).clamp(-turn, turn);
        }
        if hop {
            cmd.buttons |= buttons::JUMP;
        }
        self.pitch *= 0.9;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn think(
        &mut self,
        my_id: u8,
        my_team: crate::shared::rules::Team,
        me: &PlayerState,
        players: &[Seen],
        map: &Map,
        cfg: &MoveConfig,
        items_up: &[bool],
    ) -> UserCmd {
        self.seq += 1;
        let mut cmd = UserCmd { seq: self.seq, yaw: self.yaw, pitch: self.pitch, ..Default::default() };
        if !me.alive {
            self.yaw = me.yaw;
            self.last_seen = None;
            self.hurt_from = None;
            self.item_goal = None;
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
        let def = me.weapon.current.def();
        let enemy_team = |p: &Seen| my_team == crate::shared::rules::Team::None || p.team != my_team;

        // The best visible enemy: close and hurt ones first.
        let mut best: Option<(f32, &Seen)> = None;
        for p in players.iter().filter(|p| p.alive && p.id != my_id && enemy_team(p)) {
            let chest = p.pos + Vec3::Y * if p.ducked { 0.7 } else { 1.1 };
            let d = chest.distance(eye);
            if d > 80.0 || map.world.trace_ray(eye, chest).hit() {
                continue;
            }
            let score = d + p.health as f32 * 0.05 - if Some(p.id) == self.enemy { 6.0 } else { 0.0 };
            if best.is_none_or(|b| score < b.0) {
                best = Some((score, p));
            }
        }

        self.strafe_timer -= TICK_DT;
        if self.strafe_timer <= 0.0 {
            self.strafe = if self.rand() < 0.5 { -1.0 } else { 1.0 };
            self.strafe_timer = 0.25 + self.rand() * 0.6;
        }
        self.dodge_timer -= TICK_DT;

        self.enemy_dist = best.map(|(_, p)| p.pos.distance(me.mv.pos));
        if let Some((_, target)) = best {
            let dist = target.pos.distance(me.mv.pos);
            if self.enemy != Some(target.id) {
                self.enemy = Some(target.id);
                self.seen_for = 0.0;
                self.aim_error = Vec2::new(self.rand() - 0.5, self.rand() - 0.5) * 0.4;
            }
            self.last_seen = Some((target.id, target.pos, 0.0));
            self.hurt_from = None;
            self.seen_for += TICK_DT;

            // Where to aim: lead the target for projectiles, feet for splash.
            let aim_height = match def.fire {
                FireMode::Projectiles { kind, .. } if kind.explosion().is_some() => 0.2,
                _ if self.rand() < self.skill * 0.04 => if target.ducked { CROUCH_EYE } else { STAND_EYE }, // the odd headshot attempt
                _ => if target.ducked { 0.7 } else { 1.1 },
            };
            let (speed, gravity) = match def.fire {
                FireMode::Projectiles { kind, .. } => (kind.params().speed, kind.params().gravity),
                _ => (f32::INFINITY, 0.0),
            };
            let mut aim = target.pos + Vec3::Y * aim_height;
            if speed.is_finite() {
                let t = (aim.distance(eye) / speed).min(1.5);
                let lead = Vec3::new(target.vel.x, if target.vel.y.abs() > 2.0 { target.vel.y * 0.5 } else { 0.0 }, target.vel.z);
                aim += lead * t * (0.5 + 0.5 * self.skill);
                aim.y += 0.5 * gravity * t * t; // arc grenades and flak shells
            }
            // Aim error: shrinks while tracking, grows against fast movers.
            self.error_timer -= TICK_DT;
            if self.error_timer <= 0.0 {
                let fast = (Vec2::new(target.vel.x, target.vel.z).length() / 8.0).min(1.5);
                let wobble = ((1.0 - self.skill) * 0.07 + 0.008) * (1.0 + fast);
                self.aim_error = self.aim_error * (0.55 - 0.25 * self.skill) + Vec2::new(self.rand() - 0.5, self.rand() - 0.5) * wobble;
                self.error_timer = 0.2;
            }
            let (want_yaw, want_pitch) = angles_to(aim - eye);
            let turn = (5.0 + 12.0 * self.skill) * TICK_DT;
            self.yaw += wrap(want_yaw + self.aim_error.x - self.yaw).clamp(-turn, turn);
            self.pitch += (want_pitch + self.aim_error.y - self.pitch).clamp(-turn, turn);

            let reaction = 0.5 - 0.35 * self.skill;
            let off = wrap(want_yaw - self.yaw).abs() + (want_pitch - self.pitch).abs();
            let tolerance = match def.fire {
                FireMode::Pellets { spread, .. } => spread * 1.5,
                FireMode::Projectiles { kind, .. } if kind.explosion().is_some() => 0.12,
                _ => (0.55 / dist.max(1.0)).max(0.015),
            };
            let on_target = off < tolerance;
            // Don't blow ourselves up.
            let splash_self = matches!(def.fire, FireMode::Projectiles { kind, .. } if kind.explosion().is_some()) && dist < 3.0;

            if !def.zoom_fovs.is_empty() && me.weapon.zoom == 0 && dist > 25.0 && self.seen_for > 0.1 {
                cmd.buttons |= buttons::ALT; // scope in
            }
            let mut shooting = false;
            if self.seen_for > reaction && on_target && !splash_self {
                match me.weapon.current {
                    WeaponKind::Hammer => {} // handled below
                    WeaponKind::Machinegun => {
                        self.burst += TICK_DT;
                        if self.burst < 0.6 {
                            cmd.buttons |= buttons::ATTACK;
                            shooting = true;
                        } else if self.burst > 0.8 {
                            self.burst = 0.0;
                        }
                    }
                    _ => {
                        cmd.buttons |= buttons::ATTACK;
                        shooting = true;
                    }
                }
            }
            // Movement: keep the weapon's best range, strafe, dodge.
            let (near, far) = match me.weapon.current {
                WeaponKind::Hammer => (0.0, 1.5),
                WeaponKind::Shotgun | WeaponKind::Flak => (2.5, 9.0),
                WeaponKind::Lightning => (4.0, 20.0),
                WeaponKind::Rocket | WeaponKind::Grenade => (6.0, 18.0),
                _ => (8.0, 35.0),
            };
            if me.weapon.current == WeaponKind::Hammer {
                cmd.forward = 1;
                if dist > 1.8 {
                    cmd.buttons |= buttons::ATTACK;
                }
            } else {
                cmd.forward = if dist > far { 1 } else if dist < near { -1 } else { 0 };
                if !shooting || self.skill > 0.5 {
                    cmd.side = self.strafe as i8;
                }
                // Dodge jumps make bots much harder to hit.
                if self.dodge_timer <= 0.0 && me.mv.on_ground && self.rand() < 0.02 + 0.06 * self.skill {
                    cmd.buttons |= buttons::JUMP;
                    self.dodge_timer = 0.6 + self.rand();
                }
            }
        } else {
            self.enemy = None;
            // Turn toward whoever just shot us.
            if let Some((id, from)) = self.hurt_from.take() {
                self.last_seen = Some((id, from, 0.0));
            }
            if let Some((_, _, age)) = &mut self.last_seen {
                *age += TICK_DT;
            }
            self.last_seen = self.last_seen.filter(|l| l.2 < CHASE_TIME);
            self.target_time += TICK_DT;
            // Item we wanted got taken: rethink.
            if self.item_goal.is_some_and(|k| !items_up.get(k).copied().unwrap_or(false)) {
                self.item_goal = None;
                self.target = Vec3::ZERO;
            }
            let to = self.target - me.mv.pos;
            if self.target_time > 12.0 {
                if let Some(k) = self.item_goal.take() {
                    self.unreachable.push((k, 30.0)); // took too long: probably can't get there
                }
            }
            if Vec2::new(to.x, to.z).length() < 1.5 || self.target_time > 12.0 || self.target == Vec3::ZERO {
                self.choose_goal(me, map, items_up);
            }
            // Chase the last place we saw an enemy, unless badly hurt.
            let chase = self.last_seen.filter(|_| me.health > 35).map(|l| l.1);
            let mut goal = chase.unwrap_or(self.target);
            if let Some(&w) = self.waypoints.first() {
                if Vec2::new(w.x - me.mv.pos.x, w.z - me.mv.pos.z).length() < 1.0 {
                    self.waypoints.remove(0);
                }
            } else if let Some(path) = lava_detour(map, me.mv.pos, goal) {
                self.waypoints = path.to_vec();
            }
            if let Some(&w) = self.waypoints.first() {
                goal = w;
            }
            if let (Some(c), Some(_)) = (chase, self.last_seen) {
                if Vec2::new(c.x - me.mv.pos.x, c.z - me.mv.pos.z).length() < 1.5 {
                    self.last_seen = None; // got there, nobody home
                }
            }
            self.travel(&mut cmd, me, goal, cfg);
            if me.weapon.zoom > 0 && self.seq.is_multiple_of(2) {
                cmd.buttons |= buttons::ALT; // cycle zoom back out
            }
        }

        // Stuck: jump and pick a new destination.
        for u in &mut self.unreachable {
            u.1 -= TICK_DT;
        }
        self.unreachable.retain(|u| u.1 > 0.0);
        self.stuck_timer += TICK_DT;
        if self.stuck_timer > 1.0 {
            let moved = me.mv.pos.distance(self.last_pos);
            if moved < 0.5 && self.enemy.is_none() {
                cmd.buttons |= buttons::JUMP;
                if let Some(k) = self.item_goal.take() {
                    self.unreachable.push((k, 30.0));
                }
                self.choose_goal(me, map, items_up);
                self.last_seen = None;
            }
            self.last_pos = me.mv.pos;
            self.stuck_timer = 0.0;
        }

        cmd.yaw = self.yaw;
        cmd.pitch = self.pitch.clamp(-1.5, 1.5);
        // Never walk, strafe or hop off a ledge into the void or lava.
        let (fwd, right) = crate::shared::movement::flat_axes(cmd.yaw);
        let flat_vel = Vec3::new(me.mv.vel.x, 0.0, me.mv.vel.z);
        if me.mv.on_ground && flat_vel.length() > 1.0 && !safe_ground(map, me.mv.pos + flat_vel * 0.45) {
            // Momentum is carrying us over an edge: brake against it.
            let back = -flat_vel.normalize();
            cmd.forward = back.dot(fwd).round() as i8;
            cmd.side = back.dot(right).round() as i8;
            cmd.buttons &= !buttons::JUMP;
        } else if me.mv.on_ground && (cmd.forward != 0 || cmd.side != 0) {
            let dir = (fwd * cmd.forward as f32 + right * cmd.side as f32).normalize_or_zero();
            // Jumps carry you further than steps.
            let reach = if cmd.buttons & buttons::JUMP != 0 { 1.2 + me.mv.horizontal_speed().max(4.0) * 0.6 } else { 0.8 + me.mv.horizontal_speed() * 0.25 };
            if !safe_ground(map, me.mv.pos + dir * reach) {
                if self.enemy.is_some() {
                    self.strafe = -self.strafe;
                    cmd.side = 0;
                    cmd.forward = 0;
                } else {
                    cmd.forward = 0;
                    cmd.side = 0;
                    if let Some(k) = self.item_goal.take() {
                        self.unreachable.push((k, 30.0));
                    }
                    self.target = Vec3::ZERO; // pick another destination next tick
                    self.last_seen = None;
                    self.waypoints.clear();
                    // A gap: maybe a jump pad gets us across.
                    if !map.pads.is_empty() && self.rand() < 0.6 {
                        let k = (self.rand() * map.pads.len() as f32) as usize % map.pads.len();
                        let pad = map.pads[k];
                        self.target = Vec3::new((pad.min.x + pad.max.x) * 0.5, pad.min.y, (pad.min.z + pad.max.z) * 0.5);
                        self.target_time = 0.0;
                    }
                }
                cmd.buttons &= !buttons::JUMP;
            }
        }
        cmd
    }
}
