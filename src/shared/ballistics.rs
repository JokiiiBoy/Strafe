//! Bullet travel through the world, including wall penetration ("wallbangs").
//! Shared so the client's tracers and impacts match the server's hits.

use super::weapons::WeaponDef;
use rust_engine::collision::CollisionWorld;
use rust_engine::glam::Vec3;

pub struct BulletPath {
    /// Distance at which the bullet stopped (hit something it couldn't pierce, or max range).
    pub stop: f32,
    /// Entry and exit marks on surfaces: (point, normal).
    pub impacts: Vec<(Vec3, Vec3)>,
    /// (distance after which it applies, damage multiplier) for each wall pierced.
    pub walls: Vec<(f32, f32)>,
}

impl BulletPath {
    /// Damage multiplier for something hit at `dist`, and how many walls the bullet went through.
    pub fn at(&self, dist: f32) -> (f32, usize) {
        let mut mult = 1.0;
        let mut count = 0;
        for &(d, m) in &self.walls {
            if d <= dist {
                mult = m;
                count += 1;
            }
        }
        (mult, count)
    }
}

pub fn trace_bullet(world: &CollisionWorld, origin: Vec3, dir: Vec3, def: &WeaponDef) -> BulletPath {
    let mut path = BulletPath { stop: def.range, impacts: Vec::new(), walls: Vec::new() };
    let mut remaining = def.penetration;
    let mut mult = 1.0;
    for seg in world.ray_segments(origin, dir, def.range) {
        path.impacts.push((origin + dir * seg.enter, seg.enter_normal));
        let thickness = seg.thickness();
        if def.penetration <= 0.0 || thickness > remaining || seg.enter <= 0.0 {
            path.stop = seg.enter;
            return path;
        }
        remaining -= thickness;
        // Damage loss grows with wall thickness relative to the gun's power.
        mult *= 1.0 - 0.6 * thickness / def.penetration;
        if seg.exit < def.range {
            path.impacts.push((origin + dir * seg.exit, seg.exit_normal));
        }
        path.walls.push((seg.exit, mult));
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::weapons::WeaponKind;
    use rust_engine::collision::Brush;

    fn wall_world(thickness: f32) -> CollisionWorld {
        CollisionWorld::new(vec![Brush::cuboid(Vec3::new(5.0, -2.0, -2.0), Vec3::new(5.0 + thickness, 2.0, 2.0))])
    }

    #[test]
    fn railgun_pierces_thin_wall_but_not_thick() {
        let def = WeaponKind::Railgun.def();
        let thin = trace_bullet(&wall_world(0.2), Vec3::ZERO, Vec3::X, def);
        assert_eq!(thin.stop, def.range);
        assert_eq!(thin.impacts.len(), 2);
        let (mult, walls) = thin.at(10.0);
        assert!(walls == 1 && mult < 0.9 && mult > 0.8, "{mult}");
        assert_eq!(thin.at(4.0), (1.0, 0));

        let thick = trace_bullet(&wall_world(2.0), Vec3::ZERO, Vec3::X, def);
        assert!((thick.stop - 5.0).abs() < 1e-4);
    }

    #[test]
    fn hammer_never_penetrates() {
        let p = trace_bullet(&wall_world(0.05), Vec3::ZERO, Vec3::X, WeaponKind::Hammer.def());
        assert!(p.stop <= WeaponKind::Hammer.def().range);
    }
}
