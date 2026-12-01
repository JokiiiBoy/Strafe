//! Text map format.
//!
//! One command per line, `#` starts a comment. Coordinates in meters, Y up.
//!
//! ```text
//! name  Arena
//! sun   dx dy dz                      # direction sunlight travels
//! color r g b                         # sRGB color for the following brushes
//! tex   name [tile_meters]            # texture for the following brushes (`tex none` clears)
//! box   x0 y0 z0  x1 y1 z1            # axis-aligned box between two corners
//! ramp  x0 y0 z0  x1 y1 z1  +x        # wedge rising toward +x / -x / +z / -z
//! ridge x0 y0 z0  x1 y1 z1  x         # surf ramp: prism with its ridge along x or z
//! spawn x y z yaw_degrees [red|blue]   # team spawns are used in team modes
//! light x y z  r g b  intensity range
//! ```

use rust_engine::collision::{Axis, Brush, CollisionWorld};
use super::rules::Team;
use rust_engine::glam::Vec3;

#[derive(Debug, Clone)]
pub struct MapBrush {
    pub brush: Brush,
    pub color: [f32; 3],
    /// Texture name and tile size in meters.
    pub texture: Option<(String, f32)>,
}

#[derive(Debug, Clone)]
pub struct MapLight {
    pub pos: Vec3,
    pub color: Vec3,
    pub intensity: f32,
    pub range: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct Spawn {
    pub pos: Vec3,
    pub yaw: f32,
    pub team: Team,
}

#[derive(Debug, Clone)]
pub struct Map {
    pub name: String,
    pub brushes: Vec<MapBrush>,
    pub world: CollisionWorld,
    pub spawns: Vec<Spawn>,
    pub lights: Vec<MapLight>,
    pub sun: Vec3,
    pub source: String,
}

pub const DEFAULT_MAP: &str = include_str!("../../maps/arena.map");

impl Map {
    /// Spawns usable by `team`. Team modes prefer team spawns; maps without
    /// them are split down the middle along X.
    pub fn spawns_for(&self, team: Team) -> Vec<Spawn> {
        if team == Team::None {
            let free: Vec<Spawn> = self.spawns.iter().copied().filter(|s| s.team == Team::None).collect();
            return if free.is_empty() { self.spawns.clone() } else { free };
        }
        let own: Vec<Spawn> = self.spawns.iter().copied().filter(|s| s.team == team).collect();
        if !own.is_empty() {
            return own;
        }
        let side: Vec<Spawn> =
            self.spawns.iter().copied().filter(|s| (s.pos.x < 0.0) == (team == Team::Red)).collect();
        if side.is_empty() { self.spawns.clone() } else { side }
    }

    pub fn parse(source: &str) -> anyhow::Result<Self> {
        let mut map = Map {
            name: "unnamed".into(),
            brushes: Vec::new(),
            world: CollisionWorld::default(),
            spawns: Vec::new(),
            lights: Vec::new(),
            sun: Vec3::new(-0.4, -1.0, -0.3).normalize(),
            source: source.to_string(),
        };
        let mut color = [0.6, 0.6, 0.6];
        let mut texture: Option<(String, f32)> = None;
        for (n, raw) in source.lines().enumerate() {
            let line = raw.split('#').next().unwrap().trim();
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split_whitespace();
            let cmd = parts.next().unwrap();
            let rest: Vec<&str> = parts.collect();
            let err = |msg: &str| anyhow::anyhow!("map line {}: {msg}: `{raw}`", n + 1);
            let nums = |count: usize| -> anyhow::Result<Vec<f32>> {
                if rest.len() < count {
                    return Err(err(&format!("expected {count} numbers")));
                }
                rest[..count].iter().map(|s| s.parse::<f32>().map_err(|_| err("bad number"))).collect()
            };
            let corners = |v: &[f32]| (Vec3::new(v[0], v[1], v[2]), Vec3::new(v[3], v[4], v[5]));
            match cmd {
                "name" => map.name = rest.join(" "),
                "sun" => {
                    let v = nums(3)?;
                    map.sun = Vec3::new(v[0], v[1], v[2]).normalize();
                }
                "color" => {
                    let v = nums(3)?;
                    color = [v[0], v[1], v[2]];
                }
                "tex" => {
                    texture = match rest.first() {
                        None | Some(&"none") => None,
                        Some(name) => {
                            let tile = match rest.get(1) {
                                Some(t) => t.parse::<f32>().map_err(|_| err("bad tile size"))?.max(0.05),
                                None => 2.0,
                            };
                            Some((name.to_string(), tile))
                        }
                    };
                }
                "box" => {
                    let (a, b) = corners(&nums(6)?);
                    map.brushes.push(MapBrush { brush: Brush::cuboid(a, b), color, texture: texture.clone() });
                }
                "ramp" => {
                    let (a, b) = corners(&nums(6)?);
                    let axis = match rest.get(6).copied() {
                        Some("+x") => Axis::PosX,
                        Some("-x") => Axis::NegX,
                        Some("+z") => Axis::PosZ,
                        Some("-z") => Axis::NegZ,
                        _ => return Err(err("ramp direction must be +x, -x, +z or -z")),
                    };
                    map.brushes.push(MapBrush { brush: Brush::ramp(a, b, axis), color, texture: texture.clone() });
                }
                "ridge" => {
                    let (a, b) = corners(&nums(6)?);
                    let along_x = match rest.get(6).copied() {
                        Some("x") => true,
                        Some("z") => false,
                        _ => return Err(err("ridge axis must be x or z")),
                    };
                    map.brushes.push(MapBrush { brush: Brush::ridge(a, b, along_x), color, texture: texture.clone() });
                }
                "spawn" => {
                    let v = nums(4)?;
                    let team = match rest.get(4) {
                        Some(t) => Team::parse(t).ok_or_else(|| err("spawn team must be red, blue or any"))?,
                        None => Team::None,
                    };
                    map.spawns.push(Spawn { pos: Vec3::new(v[0], v[1], v[2]), yaw: v[3].to_radians(), team });
                }
                "light" => {
                    let v = nums(8)?;
                    map.lights.push(MapLight {
                        pos: Vec3::new(v[0], v[1], v[2]),
                        color: Vec3::new(v[3], v[4], v[5]),
                        intensity: v[6],
                        range: v[7],
                    });
                }
                other => return Err(err(&format!("unknown command `{other}`"))),
            }
        }
        if map.spawns.is_empty() {
            map.spawns.push(Spawn { pos: Vec3::new(0.0, 1.0, 0.0), yaw: 0.0, team: Team::None });
        }
        map.world = CollisionWorld::new(map.brushes.iter().map(|b| b.brush.clone()).collect());
        Ok(map)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_map_parses_and_spawns_are_free() {
        let map = Map::parse(DEFAULT_MAP).unwrap();
        assert!(map.brushes.len() > 20);
        assert!(map.spawns.len() >= 8);
        assert!(!map.spawns_for(Team::Red).is_empty() && !map.spawns_for(Team::Blue).is_empty());
        for spawn in &map.spawns {
            let pos = &spawn.pos;
            let half = super::super::movement::half_extents(false);
            let center = *pos + Vec3::Y * (half.y + 0.05);
            assert!(!map.world.box_overlaps(center, half), "spawn {pos} is inside geometry");
            // There's floor below each spawn.
            assert!(map.world.trace_ray(*pos + Vec3::Y * 0.1, *pos - Vec3::Y * 3.0).hit(), "spawn {pos} has no floor");
        }
    }
}
