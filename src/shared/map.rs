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
//! light x y z  r g b  intensity range [style]   # style 0-9: flicker patterns
//! glow  amount                        # self-illumination for following brushes (0 = off)
//! torch x y z [style]                 # wall torch: flame plus flickering light
//! lava  x0 y0 z0  x1 y1 z1            # lava surface (not solid) that burns players
//! ambient intensity                   # ambient light level (default 0.35)
//! sunlight intensity                  # sun strength (0 = none)
//! sky texture_name                    # scrolling cloud sky
//! fog r g b density
//! jumppad x0 y0 z0  x1 y1 z1  vx vy vz   # launch players touching the box with this velocity
//! killz y                             # falling below this height kills (default: 25 m under the map)
//! teleport x0 y0 z0  x1 y1 z1  x y z yaw [hidden]  # touching the box sends you to x y z facing yaw (hidden: no visible field)
//! item  kind x y z                    # pickup: shotgun flak rocket grenade shock lightning rail mg health mega armor heavyarmor
//! ```

use rust_engine::collision::{Axis, Brush, CollisionWorld};
use super::rules::Team;
use super::weapons::WeaponKind;
use rust_engine::glam::Vec3;

#[derive(Debug, Clone)]
pub struct MapBrush {
    pub brush: Brush,
    pub color: [f32; 3],
    /// Texture name and tile size in meters.
    pub texture: Option<(String, f32)>,
    /// Self-illumination (0 = lit normally).
    pub glow: f32,
}

#[derive(Debug, Clone)]
pub struct MapLight {
    pub pos: Vec3,
    pub color: Vec3,
    pub intensity: f32,
    pub range: f32,
    /// Flicker pattern (0 = steady).
    pub style: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Weapon(WeaponKind),
    /// +25 health (up to 100).
    Health,
    /// +100 health (up to 200, slowly wears off).
    Mega,
    /// Armor shard: +50 armor (up to 150).
    Armor,
    /// Heavy armor: +100 armor (up to 200).
    HeavyArmor,
}

impl ItemKind {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "rocket" | "rockets" => ItemKind::Weapon(WeaponKind::Rocket),
            "grenade" | "grenades" => ItemKind::Weapon(WeaponKind::Grenade),
            "shock" => ItemKind::Weapon(WeaponKind::Shock),
            "lightning" => ItemKind::Weapon(WeaponKind::Lightning),
            "rail" | "railgun" | "awp" | "sniper" => ItemKind::Weapon(WeaponKind::Railgun),
            "shotgun" | "ssg" => ItemKind::Weapon(WeaponKind::Shotgun),
            "flak" => ItemKind::Weapon(WeaponKind::Flak),
            "mg" | "machinegun" | "ak" | "rifle" | "deagle" | "pistol" => ItemKind::Weapon(WeaponKind::Machinegun),
            "health" => ItemKind::Health,
            "mega" => ItemKind::Mega,
            "armor" => ItemKind::Armor,
            "heavyarmor" | "heavy_armor" => ItemKind::HeavyArmor,
            _ => return None,
        })
    }
    /// Seconds until it comes back after being picked up.
    pub fn respawn_time(self) -> f32 {
        match self {
            ItemKind::Weapon(_) => 15.0,
            ItemKind::Health => 20.0,
            ItemKind::Mega => 45.0,
            ItemKind::Armor => 25.0,
            ItemKind::HeavyArmor => 40.0,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            ItemKind::Weapon(w) => w.def().name,
            ItemKind::Health => "Health",
            ItemKind::Mega => "Mega Health",
            ItemKind::Armor => "Armor",
            ItemKind::HeavyArmor => "Heavy Armor",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct MapItem {
    pub kind: ItemKind,
    pub pos: Vec3,
}

/// Environment settings a map can override.
#[derive(Debug, Clone, Default)]
pub struct MapEnv {
    pub ambient: Option<f32>,
    pub sunlight: Option<f32>,
    pub sky: Option<String>,
    pub fog: Option<([f32; 3], f32)>,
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
    pub torches: Vec<(Vec3, u8)>,
    pub items: Vec<MapItem>,
    /// Lava volumes (min, max): drawn glowing, hurt players inside.
    pub lava: Vec<(Vec3, Vec3)>,
    pub pads: Vec<JumpPad>,
    /// Falling below this kills you (the void).
    pub kill_y: f32,
    kill_y_set: bool,
    pub teleports: Vec<Teleporter>,
    pub env: MapEnv,
    pub sun: Vec3,
    pub source: String,
}

/// Touch it and you fly: sets your velocity (Quake-style jump pad).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JumpPad {
    pub min: Vec3,
    pub max: Vec3,
    pub vel: Vec3,
}

/// Touch it and you appear at `dest` facing `yaw`, keeping your speed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Teleporter {
    pub min: Vec3,
    pub max: Vec3,
    pub dest: Vec3,
    pub yaw: f32,
    /// No shimmering field: an invisible trigger (e.g. catching falls under a lane).
    pub hidden: bool,
}

pub const DEFAULT_MAP: &str = include_str!("../../maps/arena.map");

/// Maps built into the game, by name.
pub const BUILTIN_MAPS: &[(&str, &str)] = &[
    ("arena", DEFAULT_MAP),
    ("foundry", include_str!("../../maps/foundry.map")),
    ("skyway", include_str!("../../maps/skyway.map")),
    ("rampage", include_str!("../../maps/rampage.map")),
    ("overdrive", include_str!("../../maps/overdrive.map")),
];

/// Map source for a built-in map name (`arena`, `foundry`, `default`) or a file path.
pub fn map_source(name_or_path: &str) -> anyhow::Result<String> {
    let key = name_or_path.trim().to_ascii_lowercase();
    if key.is_empty() || key == "default" {
        return Ok(DEFAULT_MAP.to_string());
    }
    if let Some((_, src)) = BUILTIN_MAPS.iter().find(|(n, _)| *n == key) {
        return Ok(src.to_string());
    }
    std::fs::read_to_string(name_or_path).map_err(|e| anyhow::anyhow!("can't read map {name_or_path}: {e}"))
}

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

    /// Is a player standing (feet at `pos`) in lava?
    /// Below the death plane (fell into the void).
    pub fn in_void(&self, pos: Vec3) -> bool {
        pos.y < self.kill_y
    }

    pub fn in_lava(&self, pos: Vec3) -> bool {
        self.lava.iter().any(|(lo, hi)| pos.x > lo.x && pos.x < hi.x && pos.z > lo.z && pos.z < hi.z && pos.y < hi.y + 0.05 && pos.y > lo.y - 0.5)
    }

    pub fn parse(source: &str) -> anyhow::Result<Self> {
        let mut map = Map {
            name: "unnamed".into(),
            brushes: Vec::new(),
            world: CollisionWorld::default(),
            spawns: Vec::new(),
            lights: Vec::new(),
            torches: Vec::new(),
            items: Vec::new(),
            lava: Vec::new(),
            pads: Vec::new(),
            kill_y: -25.0,
            kill_y_set: false,
            teleports: Vec::new(),
            env: MapEnv::default(),
            sun: Vec3::new(-0.4, -1.0, -0.3).normalize(),
            source: source.to_string(),
        };
        let mut color = [0.6, 0.6, 0.6];
        let mut texture: Option<(String, f32)> = None;
        let mut glow = 0.0f32;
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
                    map.brushes.push(MapBrush { brush: Brush::cuboid(a, b), color, texture: texture.clone(), glow });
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
                    map.brushes.push(MapBrush { brush: Brush::ramp(a, b, axis), color, texture: texture.clone(), glow });
                }
                "ridge" => {
                    let (a, b) = corners(&nums(6)?);
                    let along_x = match rest.get(6).copied() {
                        Some("x") => true,
                        Some("z") => false,
                        _ => return Err(err("ridge axis must be x or z")),
                    };
                    map.brushes.push(MapBrush { brush: Brush::ridge(a, b, along_x), color, texture: texture.clone(), glow });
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
                    let style = rest.get(8).and_then(|s| s.parse().ok()).unwrap_or(0);
                    map.lights.push(MapLight {
                        pos: Vec3::new(v[0], v[1], v[2]),
                        color: Vec3::new(v[3], v[4], v[5]),
                        intensity: v[6],
                        range: v[7],
                        style,
                    });
                }
                "glow" => glow = nums(1)?[0].max(0.0),
                "torch" => {
                    let v = nums(3)?;
                    let style = rest.get(3).and_then(|s| s.parse().ok()).unwrap_or(1);
                    map.torches.push((Vec3::new(v[0], v[1], v[2]), style));
                }
                "killz" => {
                    map.kill_y = nums(1)?[0];
                    map.kill_y_set = true;
                }
                "jumppad" => {
                    let v = nums(9)?;
                    let (a, b) = corners(&v[..6]);
                    map.pads.push(JumpPad { min: a.min(b), max: a.max(b), vel: Vec3::new(v[6], v[7], v[8]) });
                }
                "teleport" => {
                    let v = nums(10)?;
                    let (a, b) = corners(&v[..6]);
                    map.teleports.push(Teleporter { min: a.min(b), max: a.max(b), dest: Vec3::new(v[6], v[7], v[8]), yaw: v[9].to_radians(), hidden: rest.get(10) == Some(&"hidden") });
                }
                "lava" => {
                    let (a, b) = corners(&nums(6)?);
                    map.lava.push((a.min(b), a.max(b)));
                }
                "item" => {
                    let kind = rest.first().and_then(|k| ItemKind::parse(k)).ok_or_else(|| err("unknown item kind"))?;
                    let v: Vec<f32> = rest[1..]
                        .iter()
                        .take(3)
                        .map(|s| s.parse::<f32>().map_err(|_| err("bad number")))
                        .collect::<anyhow::Result<_>>()?;
                    if v.len() < 3 {
                        return Err(err("item needs kind x y z"));
                    }
                    map.items.push(MapItem { kind, pos: Vec3::new(v[0], v[1], v[2]) });
                }
                "ambient" => map.env.ambient = Some(nums(1)?[0]),
                "sunlight" => map.env.sunlight = Some(nums(1)?[0]),
                "sky" => map.env.sky = rest.first().map(|s| s.to_string()),
                "fog" => {
                    let v = nums(4)?;
                    map.env.fog = Some(([v[0], v[1], v[2]], v[3]));
                }
                other => return Err(err(&format!("unknown command `{other}`"))),
            }
        }
        if map.spawns.is_empty() {
            map.spawns.push(Spawn { pos: Vec3::new(0.0, 1.0, 0.0), yaw: 0.0, team: Team::None });
        }
        map.world = CollisionWorld::new(map.brushes.iter().map(|b| b.brush.clone()).collect());
        if !map.kill_y_set {
            let lowest = map.brushes.iter().map(|b| b.brush.mesh().bounds().0.y).fold(0.0f32, f32::min);
            map.kill_y = lowest - 25.0;
        }
        Ok(map)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_map_parses_and_spawns_are_free() {
        for (name, src) in BUILTIN_MAPS {
        let map = Map::parse(src).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(map.brushes.len() > 20);
        assert!(map.spawns.len() >= 8);
        assert!(!map.spawns_for(Team::Red).is_empty() && !map.spawns_for(Team::Blue).is_empty());
        for spawn in &map.spawns {
            let pos = &spawn.pos;
            let half = super::super::movement::half_extents(false);
            let center = *pos + Vec3::Y * (half.y + 0.05);
            assert!(!map.world.box_overlaps(center, half), "spawn {pos} is inside geometry");
            // There's floor below each spawn.
            assert!(map.world.trace_ray(*pos + Vec3::Y * 0.1, *pos - Vec3::Y * 3.0).hit(), "{name}: spawn {pos} has no floor");
        }
        // Teleporters arrive somewhere free, on a floor.
        for t in &map.teleports {
            let half = super::super::movement::half_extents(false);
            assert!(!map.world.box_overlaps(t.dest + Vec3::Y * (half.y + 0.05), half), "{name}: teleport dest {} blocked", t.dest);
            assert!(map.world.trace_ray(t.dest + Vec3::Y * 0.1, t.dest - Vec3::Y * 3.0).hit(), "{name}: teleport dest floats");
        }
        }
    }

    #[test]
    fn every_weapon_pickup_is_reachable() {
        for (name, src) in BUILTIN_MAPS {
        let map = Map::parse(src).unwrap();
        for it in &map.items {
            let center = it.pos + Vec3::Y * 0.6;
            assert!(!map.world.box_overlaps(center, Vec3::splat(0.4)), "{name}: {:?} at {} is inside geometry", it.kind, it.pos);
            assert!(map.world.trace_ray(it.pos + Vec3::Y * 0.1, it.pos - Vec3::Y * 3.0).hit(), "{:?} at {} floats", it.kind, it.pos);
        }
        // Every weapon except the spawn loadout can be found on the map.
        let spawn = crate::shared::weapons::WeaponState::arena_loadout();
        for w in crate::shared::weapons::WeaponKind::ALL.into_iter().filter(|w| !spawn.owns(*w)) {
            assert!(map.items.iter().any(|it| it.kind == ItemKind::Weapon(w)), "{name}: no {w:?} pickup");
        }
        }
    }

    #[test]
    fn overdrive_surf_and_bhop_lanes_work() {
        let map = Map::parse(&map_source("overdrive").unwrap()).unwrap();
        // Surf ridges: steeper than walkable (ground needs normal.y >= 0.7), so you slide.
        for x in [208.0, 146.0, 84.0, 22.0] {
            let t = map.world.trace_ray(Vec3::new(x, 40.0, -50.0), Vec3::new(x, 0.0, -78.0));
            assert!(t.hit() && t.normal.y > 0.3 && t.normal.y < 0.7, "ridge at x={x}: {t:?}");
        }
        // Bhop lane: no gap along it is wider than 8 m, and it reaches the far end.
        let mut last = None;
        let mut x = 0.0f32;
        while x < 262.0 {
            let floor = map.world.trace_ray(Vec3::new(x, 1.0, 70.0), Vec3::new(x, -3.0, 70.0)).hit();
            if floor {
                if let Some(l) = last {
                    assert!(x - l < 8.2, "gap of {} m at x={x}", x - l);
                }
                last = Some(x);
            }
            x += 0.1;
        }
        assert!(last.unwrap() > 255.0);
    }
}
