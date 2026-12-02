//! Player state, user commands and the per-tick simulation step.

use super::movement::{pmove, MoveConfig, MoveEvents, MoveInput, MoveState};
use super::map::Map;
use super::projectile::{advance, translocate_destination, ProjState};
use super::weapons::ProjectileKind;
use super::weapons::{step_weapon, FireMode, WeaponEvents, WeaponInput, WeaponKind, WeaponState, HAMMER_JUMP};
use rust_engine::collision::CollisionWorld;
use rust_engine::glam::Vec3;
use serde::{Deserialize, Serialize};

pub mod buttons {
    pub const JUMP: u8 = 1;
    pub const CROUCH: u8 = 2;
    pub const WALK: u8 = 4;
    pub const ATTACK: u8 = 8;
    pub const ALT: u8 = 16;
    pub const RELOAD: u8 = 32;
}

/// One tick of player input, sent from client to server.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub struct UserCmd {
    pub seq: u32,
    pub forward: i8,
    pub side: i8,
    pub yaw: f32,
    pub pitch: f32,
    pub buttons: u8,
    /// Weapon slot to switch to (0 = none).
    pub select: u8,
    /// Server tick (fractional) the client was looking at, for lag compensation.
    pub view_tick: f32,
}

impl UserCmd {
    pub fn has(&self, b: u8) -> bool {
        self.buttons & b != 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlayerState {
    pub mv: MoveState,
    pub weapon: WeaponState,
    pub yaw: f32,
    pub pitch: f32,
    pub health: i32,
    /// Absorbs two thirds of incoming damage while it lasts.
    #[serde(default)]
    pub armor: i32,
    pub alive: bool,
    /// Translocator disc, simulated with the player so throws and teleports
    /// are predicted exactly.
    #[serde(default)]
    pub disc: Option<ProjState>,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self { mv: MoveState::default(), weapon: WeaponState::default(), yaw: 0.0, pitch: 0.0, health: 100, armor: 0, alive: false, disc: None }
    }
}

impl PlayerState {
    /// Apply damage, letting armor soak up two thirds of it. Returns the
    /// damage dealt (health + armor lost).
    pub fn take_damage(&mut self, damage: i32) -> i32 {
        let soaked = (damage * 2 / 3).min(self.armor).max(0);
        self.armor -= soaked;
        self.health -= damage - soaked;
        damage
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SimEvents {
    pub mv: MoveEvents,
    pub weapon: WeaponEvents,
    /// Touched a jump pad this tick.
    pub pad: bool,
    /// Went through a teleporter: (from, to, new yaw).
    pub teleported: Option<(Vec3, Vec3, f32)>,
    /// Translocator: threw the disc / pulled it back / teleported (from, to).
    pub disc_thrown: bool,
    pub disc_recalled: bool,
    pub translocated: Option<(Vec3, Vec3)>,
}

/// Jump pads and teleporters. Part of the shared simulation, so they're
/// predicted on the client exactly like movement.
fn touch_triggers(ps: &mut PlayerState, map: &Map, ev: &mut SimEvents) {
    let half = ps.mv.half_extents();
    let lo = ps.mv.pos - Vec3::new(half.x, 0.0, half.z);
    let hi = ps.mv.pos + Vec3::new(half.x, half.y * 2.0, half.z);
    let touching = |min: Vec3, max: Vec3| lo.cmplt(max).all() && hi.cmpgt(min).all();
    if let Some(pad) = map.pads.iter().find(|p| touching(p.min, p.max)) {
        // Only the first touch counts as an event (you may overlap it for a tick or two).
        ev.pad = ps.mv.vel.y < pad.vel.y * 0.9;
        ps.mv.vel = pad.vel;
        ps.mv.on_ground = false;
    }
    if let Some(t) = map.teleports.iter().find(|t| touching(t.min, t.max)) {
        let from = ps.mv.pos;
        // Keep your speed, now heading the way the exit faces.
        let speed = Vec3::new(ps.mv.vel.x, 0.0, ps.mv.vel.z).length();
        let (s, c) = t.yaw.sin_cos();
        ps.mv.pos = t.dest;
        ps.mv.vel = Vec3::new(s * speed, ps.mv.vel.y.max(0.0), -c * speed);
        ps.yaw = t.yaw;
        ev.teleported = Some((from, t.dest, t.yaw));
    }
}

/// Strip movement and attacks from a command (pre-round freeze). Client and
/// server apply the same filter so prediction stays in sync.
pub fn freeze_cmd(cmd: &mut UserCmd) {
    cmd.forward = 0;
    cmd.side = 0;
    cmd.buttons &= !(buttons::JUMP | buttons::ATTACK);
}

pub fn speed_scale(ps: &PlayerState) -> f32 {
    let mut s = ps.weapon.current.def().speed_scale;
    if ps.weapon.zoom > 0 {
        s *= 0.6;
    }
    s
}

/// Run one tick of a player's simulation. Identical on client and server.
pub fn simulate(id: u8, ps: &mut PlayerState, cmd: &UserCmd, cfg: &MoveConfig, map: &Map, dt: f32) -> SimEvents {
    let world = &map.world;
    let mut ev = SimEvents::default();
    if !ps.alive {
        return ev;
    }
    ps.yaw = cmd.yaw;
    ps.pitch = cmd.pitch.clamp(-1.55, 1.55);
    let input = MoveInput {
        forward: cmd.forward as f32,
        side: cmd.side as f32,
        yaw: cmd.yaw,
        jump: cmd.has(buttons::JUMP),
        crouch: cmd.has(buttons::CROUCH),
        walk: cmd.has(buttons::WALK),
    };
    let scale = speed_scale(ps);
    ev.mv = pmove(&mut ps.mv, &input, scale, cfg, world, dt);
    touch_triggers(ps, map, &mut ev);
    let winput = WeaponInput {
        attack: cmd.has(buttons::ATTACK),
        alt: cmd.has(buttons::ALT),
        reload: cmd.has(buttons::RELOAD),
        select: WeaponKind::from_slot(cmd.select),
    };
    let speed_frac = ps.mv.horizontal_speed() / cfg.max_speed;
    let seed = (id as u32) << 24 ^ cmd.seq;
    ev.weapon = step_weapon(
        &mut ps.weapon,
        &winput,
        ps.mv.eye(),
        ps.yaw,
        ps.pitch,
        speed_frac,
        ps.mv.on_ground,
        ps.mv.ducked,
        seed,
        dt,
    );
    if let Some(shot) = ev.weapon.shot.filter(|s| s.weapon.def().fire == FireMode::Melee) {
        hammer_jump(ps, shot.dir, shot.power, world);
    }
    if let Some(shot) = ev.weapon.shot.filter(|s| s.weapon.def().fire == FireMode::Translocate) {
        translocator(ps, &shot, world, &mut ev);
    }
    // The disc flies on whatever you're holding; falling off the map loses it.
    if let Some(d) = &mut ps.disc {
        if advance(d, world, dt, |_, _, _| None).is_some() {
            ps.disc = None;
        }
    }
    ev
}

/// UT-style translocator. Left click: throw the disc (or pull it back if
/// it's out). Right click: teleport to it, even while it's in the air,
/// keeping your momentum.
fn translocator(ps: &mut PlayerState, shot: &super::weapons::Shot, world: &CollisionWorld, ev: &mut SimEvents) {
    if !shot.alt {
        if ps.disc.take().is_some() {
            ev.disc_recalled = true;
        } else {
            let mut d = ProjState::launch(ProjectileKind::TransDisc, shot.origin, shot.dir);
            // Throwing on the move carries some of your speed.
            d.vel += Vec3::new(ps.mv.vel.x, 0.0, ps.mv.vel.z) * 0.5;
            ps.disc = Some(d);
            ev.disc_thrown = true;
        }
        return;
    }
    let Some(d) = ps.disc else { return };
    let Some(dest) = translocate_destination(world, d.pos, ps.mv.ducked) else { return };
    let from = ps.mv.pos;
    ps.mv.pos = dest;
    ps.mv.vel.y = ps.mv.vel.y.max(0.0); // don't keep a long fall's speed
    ps.mv.on_ground = false;
    ps.disc = None;
    ev.translocated = Some((from, dest));
}

/// Smashing the floor or a wall with the impact hammer launches you away
/// from it. Part of the shared simulation so it's predicted like movement.
pub fn hammer_jump(ps: &mut PlayerState, dir: Vec3, power: f32, world: &CollisionWorld) -> bool {
    let eye = ps.mv.eye();
    let range = WeaponKind::Hammer.def().range;
    let tr = world.trace_ray(eye, eye + dir * range);
    if !tr.hit() {
        return false;
    }
    let push = HAMMER_JUMP.0 + (HAMMER_JUMP.1 - HAMMER_JUMP.0) * power;
    let n = if tr.normal == Vec3::ZERO { -dir } else { tr.normal };
    // Mostly away from the surface you hit, a bit back along your aim.
    let away = (n * 0.7 - dir * 0.3).normalize_or(n);
    ps.mv.vel += away * push;
    if ps.mv.vel.y > 0.5 {
        ps.mv.on_ground = false;
    }
    true
}

/// Hit test volumes for a player at `pos` (feet).
pub struct Hitboxes {
    pub head_center: Vec3,
    pub head_half: Vec3,
    pub body_min: Vec3,
    pub body_max: Vec3,
}

pub fn hitboxes(pos: Vec3, ducked: bool) -> Hitboxes {
    let mv = MoveState { pos, ducked, ..Default::default() };
    let eye = mv.eye();
    let head_center = eye + Vec3::Y * 0.02;
    let head_half = Vec3::splat(0.14);
    Hitboxes {
        head_center,
        head_half,
        body_min: pos + Vec3::new(-0.3, 0.0, -0.3),
        body_max: Vec3::new(pos.x + 0.3, head_center.y - head_half.y, pos.z + 0.3),
    }
}

/// Ray vs AABB; returns distance along the (normalized) ray.
pub fn ray_aabb(origin: Vec3, dir: Vec3, min: Vec3, max: Vec3) -> Option<f32> {
    let inv = dir.recip();
    let t1 = (min - origin) * inv;
    let t2 = (max - origin) * inv;
    let enter = t1.min(t2).max_element();
    let exit = t1.max(t2).min_element();
    (exit >= enter.max(0.0)).then_some(enter.max(0.0))
}

/// Ray vs player: (distance, headshot).
pub fn ray_player(origin: Vec3, dir: Vec3, pos: Vec3, ducked: bool) -> Option<(f32, bool)> {
    let hb = hitboxes(pos, ducked);
    let head = ray_aabb(origin, dir, hb.head_center - hb.head_half, hb.head_center + hb.head_half);
    let body = ray_aabb(origin, dir, hb.body_min, hb.body_max);
    match (head, body) {
        (Some(h), Some(b)) => Some(if h <= b { (h, true) } else { (b, false) }),
        (Some(h), None) => Some((h, true)),
        (None, Some(b)) => Some((b, false)),
        (None, None) => None,
    }
}
