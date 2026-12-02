//! Projectile physics shared by server (authoritative) and client (instant
//! prediction of your own rockets/grenades/balls/discs).

use super::movement::half_extents;
use super::weapons::ProjectileKind;
use rust_engine::collision::CollisionWorld;
use rust_engine::glam::Vec3;

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjState {
    pub kind: ProjectileKind,
    pub pos: Vec3,
    pub vel: Vec3,
    pub age: f32,
    pub resting: bool,
}

/// Why a projectile stopped existing this step.
#[derive(Debug, Clone, Copy)]
pub struct Detonation {
    pub pos: Vec3,
    /// Player hit directly, if any.
    pub direct: Option<u8>,
}

impl ProjState {
    pub fn launch(kind: ProjectileKind, origin: Vec3, dir: Vec3) -> Self {
        let p = kind.params();
        Self { kind, pos: origin + dir * 0.2, vel: dir * p.speed + Vec3::Y * p.lift, age: 0.0, resting: false }
    }
}

/// Advance one step. `hit_player(pos, dir, max_len)` returns the closest
/// player hit along the segment as (distance, id).
pub fn advance(p: &mut ProjState, world: &CollisionWorld, dt: f32, hit_player: impl Fn(Vec3, Vec3, f32) -> Option<(f32, u8)>) -> Option<Detonation> {
    let params = p.kind.params();
    p.age += dt;
    if p.age > params.fuse || p.pos.y < -30.0 {
        return Some(Detonation { pos: p.pos, direct: None });
    }
    if p.resting {
        return None;
    }
    p.vel.y -= params.gravity * dt;
    let step = p.vel * dt;
    let len = step.length();
    if len < 1e-6 {
        return None;
    }
    let dir = step / len;
    let player = if p.kind == ProjectileKind::TransDisc { None } else { hit_player(p.pos, dir, len + params.radius) };
    let tr = world.trace_box(p.pos, p.pos + step, Vec3::splat(params.radius));
    let wall_dist = tr.fraction * len;
    if let Some((d, id)) = player.filter(|(d, _)| *d <= wall_dist + params.radius) {
        return Some(Detonation { pos: p.pos + dir * d.min(len), direct: Some(id) });
    }
    if tr.fraction < 1.0 || tr.start_solid {
        if params.bounce > 0.0 {
            p.pos = tr.end;
            let n = if tr.normal == Vec3::ZERO { Vec3::Y } else { tr.normal };
            p.vel = (p.vel - n * 2.0 * p.vel.dot(n)) * params.bounce;
            if n.y > 0.7 && p.vel.length() < 1.5 {
                p.resting = p.kind == ProjectileKind::TransDisc;
                p.vel = Vec3::ZERO;
            }
            return None;
        }
        return Some(Detonation { pos: tr.end, direct: None });
    }
    p.pos += step;
    None
}

/// Where a player lands when translocating to a disc at `disc` (feet
/// position), or None if there's no room.
pub fn translocate_destination(world: &CollisionWorld, disc: Vec3, ducked: bool) -> Option<Vec3> {
    let half = half_extents(ducked);
    (0..10)
        .map(|k| Vec3::new(disc.x, disc.y - 0.1 + k as f32 * 0.15, disc.z))
        .find(|f| !world.box_overlaps(*f + Vec3::Y * half.y, half))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_engine::collision::Brush;

    fn floor() -> CollisionWorld {
        CollisionWorld::new(vec![Brush::cuboid(Vec3::new(-50.0, -1.0, -50.0), Vec3::new(50.0, 0.0, 50.0))])
    }

    #[test]
    fn rocket_explodes_on_the_floor() {
        let w = floor();
        let mut p = ProjState::launch(ProjectileKind::Rocket, Vec3::new(0.0, 1.5, 0.0), Vec3::new(0.0, -1.0, -1.0).normalize());
        let det = (0..64).find_map(|_| advance(&mut p, &w, 1.0 / 64.0, |_, _, _| None)).expect("no explosion");
        assert!(det.pos.y.abs() < 0.2 && det.direct.is_none());
    }

    #[test]
    fn disc_comes_to_rest_and_has_room() {
        let w = floor();
        let mut p = ProjState::launch(ProjectileKind::TransDisc, Vec3::new(0.0, 1.5, 0.0), Vec3::NEG_Z);
        for _ in 0..64 * 4 {
            assert!(advance(&mut p, &w, 1.0 / 64.0, |_, _, _| None).is_none());
        }
        assert!(p.resting);
        let dest = translocate_destination(&w, p.pos, false).unwrap();
        assert!(dest.y >= 0.0 && dest.y < 0.4, "{dest}");
    }
}
