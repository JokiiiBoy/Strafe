//! Source-engine style player movement ("pmove").
//!
//! Ground acceleration with friction, air acceleration with a tiny wish-speed
//! cap (which is what makes air strafing and bunny hopping work), jump
//! without friction on the landing tick, crouch-jumping, stair stepping and
//! sliding along any surface: steep ramps (> 45°) aren't ground, so you can
//! surf them.
//!
//! Units are meters; the default values are CS:GO's converted from inches.

use rust_engine::collision::CollisionWorld;
use rust_engine::glam::Vec3;
use serde::{Deserialize, Serialize};

pub const HULL_HALF_WIDTH: f32 = 0.406; // 16 units
pub const STAND_HEIGHT: f32 = 1.829; // 72 units
pub const CROUCH_HEIGHT: f32 = 1.372; // 54 units
pub const STAND_EYE: f32 = 1.626; // 64 units
pub const CROUCH_EYE: f32 = 1.168; // 46 units
const DUCK_DIFF: f32 = STAND_HEIGHT - CROUCH_HEIGHT;
const MIN_GROUND_NORMAL: f32 = 0.7;

/// Tunables. The server sends these to clients so prediction matches.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct MoveConfig {
    pub gravity: f32,
    pub max_speed: f32,
    pub accelerate: f32,
    pub air_accelerate: f32,
    /// Max speed you can *add* along your wish direction in the air.
    pub air_wish_cap: f32,
    pub friction: f32,
    pub stop_speed: f32,
    pub jump_speed: f32,
    pub step_size: f32,
    pub max_velocity: f32,
    /// Hold jump to bunny hop.
    pub auto_bhop: bool,
    pub crouch_speed_scale: f32,
    pub walk_speed_scale: f32,
}

impl Default for MoveConfig {
    fn default() -> Self {
        Self {
            gravity: 20.32,
            max_speed: 6.35,
            accelerate: 5.5,
            air_accelerate: 100.0,
            air_wish_cap: 0.762,
            friction: 5.2,
            stop_speed: 2.03,
            jump_speed: 7.67,
            step_size: 0.457,
            max_velocity: 88.9,
            auto_bhop: true,
            crouch_speed_scale: 0.34,
            walk_speed_scale: 0.52,
        }
    }
}

/// The movement part of a player's state.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Default)]
pub struct MoveState {
    /// Feet position (bottom center of the hull).
    pub pos: Vec3,
    pub vel: Vec3,
    pub ducked: bool,
    pub on_ground: bool,
    pub jump_held: bool,
}

/// Movement input for one tick.
#[derive(Debug, Clone, Copy, Default)]
pub struct MoveInput {
    /// -1..1
    pub forward: f32,
    /// -1..1 (positive = right)
    pub side: f32,
    pub yaw: f32,
    pub jump: bool,
    pub crouch: bool,
    pub walk: bool,
}

/// Things that happened during a move, for sounds and effects.
#[derive(Debug, Clone, Copy, Default)]
pub struct MoveEvents {
    pub jumped: bool,
    /// Downward speed at landing.
    pub landed: Option<f32>,
}

impl MoveState {
    pub fn height(&self) -> f32 {
        if self.ducked { CROUCH_HEIGHT } else { STAND_HEIGHT }
    }
    pub fn eye_height(&self) -> f32 {
        if self.ducked { CROUCH_EYE } else { STAND_EYE }
    }
    pub fn eye(&self) -> Vec3 {
        self.pos + Vec3::Y * self.eye_height()
    }
    pub fn half_extents(&self) -> Vec3 {
        half_extents(self.ducked)
    }
    pub fn center(&self) -> Vec3 {
        self.pos + Vec3::Y * (self.height() * 0.5)
    }
    pub fn horizontal_speed(&self) -> f32 {
        Vec3::new(self.vel.x, 0.0, self.vel.z).length()
    }
}

pub fn half_extents(ducked: bool) -> Vec3 {
    let h = if ducked { CROUCH_HEIGHT } else { STAND_HEIGHT };
    Vec3::new(HULL_HALF_WIDTH, h * 0.5, HULL_HALF_WIDTH)
}

/// Flat forward and right vectors for a yaw (yaw 0 = -Z, positive turns right).
pub fn flat_axes(yaw: f32) -> (Vec3, Vec3) {
    let (s, c) = yaw.sin_cos();
    (Vec3::new(s, 0.0, -c), Vec3::new(c, 0.0, s))
}

fn trace(world: &CollisionWorld, s: &MoveState, from_feet: Vec3, to_feet: Vec3) -> rust_engine::collision::Trace {
    let off = Vec3::Y * (s.height() * 0.5);
    let mut t = world.trace_box(from_feet + off, to_feet + off, s.half_extents());
    t.end -= off;
    t
}

/// Advance one tick.
pub fn pmove(s: &mut MoveState, input: &MoveInput, speed_scale: f32, cfg: &MoveConfig, world: &CollisionWorld, dt: f32) -> MoveEvents {
    let mut events = MoveEvents::default();
    let was_on_ground = s.on_ground;

    unstick(s, world);
    duck(s, input, world);
    categorize(s, world);

    // Jump (before friction, so landing and jumping on the same tick keeps all speed).
    if input.jump {
        if s.on_ground && (cfg.auto_bhop || !s.jump_held) {
            s.vel.y = cfg.jump_speed;
            s.on_ground = false;
            events.jumped = true;
        }
        s.jump_held = true;
    } else {
        s.jump_held = false;
    }

    if s.on_ground {
        friction(s, cfg, dt);
    }

    let (fwd, right) = flat_axes(input.yaw);
    let wish = fwd * input.forward.clamp(-1.0, 1.0) + right * input.side.clamp(-1.0, 1.0);
    let wish_dir = wish.normalize_or_zero();
    let mut wish_speed = cfg.max_speed * speed_scale * wish.length().min(1.0);
    if s.ducked {
        wish_speed *= cfg.crouch_speed_scale;
    } else if input.walk {
        wish_speed *= cfg.walk_speed_scale;
    }

    if s.on_ground {
        s.vel.y = 0.0;
        accelerate(&mut s.vel, wish_dir, wish_speed, cfg.accelerate, dt);
        let max = cfg.max_speed * speed_scale;
        let speed = s.vel.length();
        if speed > max {
            s.vel *= max / speed;
        }
        if s.vel.length_squared() > 1e-8 {
            step_slide_move(s, cfg, world, dt);
        }
        if !events.jumped {
            stay_on_ground(s, cfg, world);
        }
    } else {
        s.vel.y -= cfg.gravity * dt * 0.5;
        air_accelerate(&mut s.vel, wish_dir, wish_speed, cfg.air_accelerate, cfg.air_wish_cap, dt);
        slide_move(s, world, dt);
        s.vel.y -= cfg.gravity * dt * 0.5;
    }

    let falling_speed = -s.vel.y;
    categorize(s, world);
    if s.on_ground {
        if !was_on_ground && falling_speed > 0.5 {
            events.landed = Some(falling_speed);
        }
        s.vel.y = 0.0;
    }

    let speed = s.vel.length();
    if speed > cfg.max_velocity {
        s.vel *= cfg.max_velocity / speed;
    }
    events
}

/// If we're inside geometry (spawned badly), nudge upward until free.
fn unstick(s: &mut MoveState, world: &CollisionWorld) {
    if !world.box_overlaps(s.center(), s.half_extents()) {
        return;
    }
    for i in 1..=40 {
        let up = s.pos + Vec3::Y * (i as f32 * 0.05);
        if !world.box_overlaps(up + Vec3::Y * (s.height() * 0.5), s.half_extents()) {
            s.pos = up;
            return;
        }
    }
}

fn duck(s: &mut MoveState, input: &MoveInput, world: &CollisionWorld) {
    if input.crouch && !s.ducked {
        s.ducked = true;
        if !s.on_ground {
            // In the air, tuck the feet up (the head stays put): crouch-jumps.
            s.pos.y += DUCK_DIFF;
        }
    } else if !input.crouch && s.ducked {
        let stand = half_extents(false);
        let fits = |feet: Vec3| !world.box_overlaps(feet + Vec3::Y * (STAND_HEIGHT * 0.5), stand);
        if s.on_ground {
            if fits(s.pos) {
                s.ducked = false;
            }
        } else {
            let lowered = s.pos - Vec3::Y * DUCK_DIFF;
            if fits(lowered) {
                s.pos = lowered;
                s.ducked = false;
            } else if fits(s.pos) {
                s.ducked = false;
            }
        }
    }
}

fn categorize(s: &mut MoveState, world: &CollisionWorld) {
    // Moving up fast: we've left the ground (jumped or launched off a ramp).
    if s.vel.y > 3.5 {
        s.on_ground = false;
        return;
    }
    let t = trace(world, s, s.pos, s.pos - Vec3::Y * 0.05);
    if t.fraction < 1.0 && t.normal.y >= MIN_GROUND_NORMAL && !t.all_solid {
        s.on_ground = true;
        if !t.start_solid {
            s.pos = t.end;
        }
    } else {
        s.on_ground = false;
    }
}

fn friction(s: &mut MoveState, cfg: &MoveConfig, dt: f32) {
    let speed = Vec3::new(s.vel.x, 0.0, s.vel.z).length();
    if speed < 0.001 {
        s.vel.x = 0.0;
        s.vel.z = 0.0;
        return;
    }
    let control = speed.max(cfg.stop_speed);
    let new_speed = (speed - control * cfg.friction * dt).max(0.0);
    let k = new_speed / speed;
    s.vel.x *= k;
    s.vel.z *= k;
}

fn accelerate(vel: &mut Vec3, wish_dir: Vec3, wish_speed: f32, accel: f32, dt: f32) {
    let add = wish_speed - vel.dot(wish_dir);
    if add <= 0.0 {
        return;
    }
    *vel += wish_dir * (accel * wish_speed * dt).min(add);
}

fn air_accelerate(vel: &mut Vec3, wish_dir: Vec3, wish_speed: f32, accel: f32, cap: f32, dt: f32) {
    let add = wish_speed.min(cap) - vel.dot(wish_dir);
    if add <= 0.0 {
        return;
    }
    *vel += wish_dir * (accel * wish_speed * dt).min(add);
}

fn clip_velocity(v: Vec3, normal: Vec3, overbounce: f32) -> Vec3 {
    let backoff = v.dot(normal) * overbounce;
    let mut out = v - normal * backoff;
    // Leave a tiny outward component: float error must never leave us moving
    // *into* the plane, or the next trace returns fraction 0 and we stall.
    let adjust = out.dot(normal);
    if adjust < 1e-3 {
        out += normal * (1e-3 - adjust);
    }
    out
}

/// Move along the velocity, sliding along every surface hit. Returns true if blocked.
fn slide_move(s: &mut MoveState, world: &CollisionWorld, dt: f32) -> bool {
    let primal = s.vel;
    let mut original = s.vel;
    let mut planes: Vec<Vec3> = Vec::with_capacity(5);
    let mut time_left = dt;
    let mut blocked = false;

    for _ in 0..4 {
        if s.vel.length_squared() < 1e-10 {
            break;
        }
        let t = trace(world, s, s.pos, s.pos + s.vel * time_left);
        if t.all_solid {
            s.vel = Vec3::ZERO;
            return true;
        }
        if t.fraction > 0.0 {
            s.pos = t.end;
            original = s.vel;
            planes.clear();
        }
        if t.fraction >= 1.0 {
            break;
        }
        blocked = true;
        time_left -= time_left * t.fraction;
        if planes.len() >= 5 {
            s.vel = Vec3::ZERO;
            break;
        }
        planes.push(t.normal);

        // Find a velocity that doesn't push into any of the planes.
        let mut found = None;
        for (i, &p) in planes.iter().enumerate() {
            let v = clip_velocity(original, p, 1.0);
            if planes.iter().enumerate().all(|(j, &q)| j == i || v.dot(q) >= 0.0) {
                found = Some(v);
                break;
            }
        }
        match found {
            Some(v) => s.vel = v,
            None if planes.len() == 2 => {
                // Slide along the crease.
                let dir = planes[0].cross(planes[1]).normalize_or_zero();
                s.vel = dir * dir.dot(s.vel);
            }
            None => {
                s.vel = Vec3::ZERO;
                break;
            }
        }
        // Don't oscillate in corners.
        if s.vel.dot(primal) <= 0.0 {
            s.vel = Vec3::ZERO;
            break;
        }
    }
    blocked
}

/// Ground movement that can climb steps up to `step_size`.
fn step_slide_move(s: &mut MoveState, cfg: &MoveConfig, world: &CollisionWorld, dt: f32) {
    let start = *s;
    let blocked = slide_move(s, world, dt);
    if !blocked {
        return;
    }
    let down_result = *s;

    // Try again from a stepped-up position.
    *s = start;
    let up = trace(world, s, s.pos, s.pos + Vec3::Y * cfg.step_size);
    if up.all_solid || up.start_solid {
        *s = down_result;
        return;
    }
    s.pos = up.end;
    slide_move(s, world, dt);
    let down = trace(world, s, s.pos, s.pos - Vec3::Y * (cfg.step_size + 0.01));
    if down.all_solid || down.start_solid {
        *s = down_result;
        return;
    }
    s.pos = down.end;
    let landed_on_ground = down.fraction < 1.0 && down.normal.y >= MIN_GROUND_NORMAL;
    let flat = |p: Vec3| Vec3::new(p.x - start.pos.x, 0.0, p.z - start.pos.z).length_squared();
    if !landed_on_ground || flat(down_result.pos) >= flat(s.pos) {
        *s = down_result;
    } else {
        s.vel.y = down_result.vel.y;
    }
}

/// Keep walking players glued to the floor when going down stairs/slopes.
fn stay_on_ground(s: &mut MoveState, cfg: &MoveConfig, world: &CollisionWorld) {
    let start = s.pos + Vec3::Y * 0.02;
    let t = trace(world, s, start, s.pos - Vec3::Y * cfg.step_size);
    if t.fraction > 0.0 && t.fraction < 1.0 && !t.start_solid && t.normal.y >= MIN_GROUND_NORMAL {
        s.pos = t.end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_engine::collision::Brush;

    fn flat_world() -> CollisionWorld {
        CollisionWorld::new(vec![Brush::cuboid(Vec3::new(-200.0, -1.0, -200.0), Vec3::new(200.0, 0.0, 200.0))])
    }

    fn run(s: &mut MoveState, world: &CollisionWorld, ticks: usize, mut input: impl FnMut(usize, &MoveState) -> MoveInput) {
        let cfg = MoveConfig::default();
        for i in 0..ticks {
            let inp = input(i, s);
            pmove(s, &inp, 1.0, &cfg, world, 1.0 / 64.0);
        }
    }

    #[test]
    fn falls_and_lands() {
        let w = flat_world();
        let mut s = MoveState { pos: Vec3::new(0.0, 3.0, 0.0), ..Default::default() };
        run(&mut s, &w, 128, |_, _| MoveInput::default());
        assert!(s.on_ground);
        assert!(s.pos.y.abs() < 0.01, "{:?}", s.pos);
    }

    #[test]
    fn jump_height_matches_source() {
        let w = flat_world();
        let mut s = MoveState::default();
        run(&mut s, &w, 4, |_, _| MoveInput::default());
        let mut peak: f32 = 0.0;
        run(&mut s, &w, 64, |i, s| {
            peak = peak.max(s.pos.y);
            MoveInput { jump: i == 0, ..Default::default() }
        });
        // 57 units ≈ 1.45 m
        assert!((peak - 1.45).abs() < 0.06, "peak {peak}");
    }

    #[test]
    fn ground_speed_is_capped() {
        let w = flat_world();
        let mut s = MoveState::default();
        run(&mut s, &w, 200, |_, _| MoveInput { forward: 1.0, side: 1.0, ..Default::default() });
        let cfg = MoveConfig::default();
        assert!((s.horizontal_speed() - cfg.max_speed).abs() < 0.05, "{}", s.horizontal_speed());
        assert!((s.pos.y).abs() < 0.01);
    }

    #[test]
    fn bunny_hop_air_strafing_gains_speed() {
        let w = flat_world();
        let cfg = MoveConfig::default();
        let mut s = MoveState::default();
        // Get up to running speed.
        run(&mut s, &w, 64, |_, _| MoveInput { forward: 1.0, ..Default::default() });
        // Hold jump, strafe right while turning right (and vice versa).
        let mut yaw = 0.0f32;
        run(&mut s, &w, 64 * 6, |i, _| {
            let dir = if (i / 40) % 2 == 0 { 1.0 } else { -1.0 };
            yaw += dir * 0.035;
            MoveInput { side: dir, yaw, jump: true, ..Default::default() }
        });
        assert!(s.horizontal_speed() > cfg.max_speed * 1.6, "speed {}", s.horizontal_speed());
    }

    #[test]
    fn walls_block() {
        let mut w = flat_world();
        w.brushes.push(Brush::cuboid(Vec3::new(3.0, 0.0, -10.0), Vec3::new(4.0, 5.0, 10.0)));
        let mut s = MoveState::default();
        run(&mut s, &w, 200, |_, _| MoveInput { forward: 1.0, yaw: std::f32::consts::FRAC_PI_2, ..Default::default() });
        assert!(s.pos.x <= 3.0 - HULL_HALF_WIDTH + 0.002, "{:?}", s.pos);
        assert!(s.pos.x > 2.4);
    }

    #[test]
    fn steps_up_stairs_but_not_walls() {
        let mut w = flat_world();
        let east = std::f32::consts::FRAC_PI_2;
        w.brushes.push(Brush::cuboid(Vec3::new(2.0, 0.0, -5.0), Vec3::new(30.0, 0.3, 5.0)));
        let mut s = MoveState::default();
        run(&mut s, &w, 128, |_, _| MoveInput { forward: 1.0, yaw: east, ..Default::default() });
        assert!(s.pos.x > 4.0 && (s.pos.y - 0.3).abs() < 0.01, "stair {:?}", s.pos);

        let mut w = flat_world();
        w.brushes.push(Brush::cuboid(Vec3::new(2.0, 0.0, -5.0), Vec3::new(30.0, 0.8, 5.0)));
        let mut s = MoveState::default();
        run(&mut s, &w, 128, |_, _| MoveInput { forward: 1.0, yaw: east, ..Default::default() });
        assert!(s.pos.x < 2.0 && s.pos.y.abs() < 0.01, "wall {:?}", s.pos);
    }

    #[test]
    fn crouch_jump_reaches_higher_ledge() {
        let east = std::f32::consts::FRAC_PI_2;
        let make = || {
            let mut w = flat_world();
            w.brushes.push(Brush::cuboid(Vec3::new(1.5, 0.0, -5.0), Vec3::new(10.0, 1.7, 5.0)));
            w
        };
        // Plain jump fails on a 1.7 m ledge...
        let w = make();
        let mut s = MoveState::default();
        run(&mut s, &w, 128, |i, _| MoveInput { forward: 1.0, yaw: east, jump: i == 10, ..Default::default() });
        assert!(s.pos.y < 0.1, "plain jump {:?}", s.pos);
        // ...crouch-jump makes it.
        let mut s = MoveState::default();
        run(&mut s, &w, 128, |i, _| MoveInput {
            forward: 1.0,
            yaw: east,
            jump: i == 10,
            crouch: (12..60).contains(&i),
            ..Default::default()
        });
        assert!((s.pos.y - 1.7).abs() < 0.02, "crouch jump {:?}", s.pos);
    }

    #[test]
    fn surfing_a_steep_ramp_keeps_speed() {
        // Ridge along X, 6 m tall and 10 m wide: ~50° slopes.
        let w = CollisionWorld::new(vec![
            Brush::ridge(Vec3::new(-100.0, 0.0, -5.0), Vec3::new(100.0, 6.0, 5.0), true),
            Brush::cuboid(Vec3::new(-200.0, -1.0, -200.0), Vec3::new(200.0, 0.0, 200.0)),
        ]);
        // Start against the +Z slope at mid height, moving fast along +X.
        let mut s = MoveState { pos: Vec3::new(-60.0, 3.0, 3.4), vel: Vec3::new(15.0, 0.0, 0.0), ..Default::default() };
        let start_speed = s.vel.length();
        // Hold strafe into the ramp (toward -Z) while looking along +X.
        let east = std::f32::consts::FRAC_PI_2;
        run(&mut s, &w, 128, |_, _| MoveInput { side: -1.0, yaw: east, ..Default::default() });
        assert!(!s.on_ground, "surf ramp counted as ground");
        assert!(s.pos.x > -32.0, "barely moved: {:?}", s.pos);
        assert!(s.pos.y > 0.5, "fell off the ramp: {:?}", s.pos);
        assert!(s.vel.length() > start_speed * 0.95, "lost speed: {}", s.vel.length());
    }
}
