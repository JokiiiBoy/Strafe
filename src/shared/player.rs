//! Player state, user commands and the per-tick simulation step.

use super::movement::{pmove, MoveConfig, MoveEvents, MoveInput, MoveState};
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
    pub alive: bool,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self { mv: MoveState::default(), weapon: WeaponState::default(), yaw: 0.0, pitch: 0.0, health: 100, alive: false }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SimEvents {
    pub mv: MoveEvents,
    pub weapon: WeaponEvents,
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
pub fn simulate(id: u8, ps: &mut PlayerState, cmd: &UserCmd, cfg: &MoveConfig, world: &CollisionWorld, dt: f32) -> SimEvents {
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
    ev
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
