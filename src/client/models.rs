//! Procedural models: characters (per team outfit) and weapons, built from
//! colored primitives into single meshes with the engine's vertex colors.
//!
//! Conventions: meters, -Z is forward, +Y up. Limb meshes hang down -Y from
//! their joint so a bone transform at the joint animates them. Weapon meshes
//! have their origin at the pistol grip.

use crate::shared::weapons::WeaponKind;
use rust_engine::glam::{Mat4, Quat, Vec2, Vec3, Vec4};
use rust_engine::mesh::{srgb, Mesh};

/// Which clothes a character wears.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Outfit {
    /// Red team: raiders.
    Red,
    /// Blue team: operators.
    Blue,
    /// Deathmatch: shirt and cap in one of the player colors.
    Solo([u8; 3]),
}

struct Colors {
    shirt: Vec4,
    vest: Vec4,
    pants: Vec4,
    boots: Vec4,
    gloves: Vec4,
    skin: Vec4,
    hat: Vec4,
    accent: Vec4,
}

impl Outfit {
    fn colors(self) -> Colors {
        let skin = srgb(0.84, 0.68, 0.55);
        match self {
            Outfit::Red => Colors {
                shirt: srgb(0.62, 0.16, 0.12),
                vest: srgb(0.30, 0.21, 0.14),
                pants: srgb(0.56, 0.49, 0.36),
                boots: srgb(0.20, 0.14, 0.10),
                gloves: srgb(0.13, 0.12, 0.11),
                skin,
                hat: srgb(0.14, 0.14, 0.15),
                accent: srgb(0.78, 0.18, 0.14),
            },
            Outfit::Blue => Colors {
                shirt: srgb(0.18, 0.26, 0.45),
                vest: srgb(0.33, 0.37, 0.41),
                pants: srgb(0.21, 0.25, 0.33),
                boots: srgb(0.10, 0.10, 0.12),
                gloves: srgb(0.10, 0.10, 0.11),
                skin,
                hat: srgb(0.29, 0.34, 0.41),
                accent: srgb(0.30, 0.60, 1.00),
            },
            Outfit::Solo(c) => {
                let col = srgb(c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0);
                Colors {
                    shirt: col,
                    vest: srgb(0.22, 0.23, 0.25),
                    pants: srgb(0.20, 0.21, 0.24),
                    boots: srgb(0.12, 0.11, 0.11),
                    gloves: srgb(0.12, 0.12, 0.12),
                    skin,
                    hat: col,
                    accent: col,
                }
            }
        }
    }
}

pub fn outfit_from_rgb(c: [f32; 3]) -> Outfit {
    Outfit::Solo([(c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8])
}

fn q() -> Quat {
    Quat::IDENTITY
}

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn darker(c: Vec4, k: f32) -> Vec4 {
    Vec4::new(c.x * k, c.y * k, c.z * k, c.w)
}

/// Body proportions shared by the meshes and the animation rig.
pub mod body {
    pub const THIGH: f32 = 0.46;
    pub const SHIN: f32 = 0.46;
    pub const UPPER_ARM: f32 = 0.29;
    pub const FOREARM: f32 = 0.29;
    pub const SHOULDER_X: f32 = 0.23;
    pub const SHOULDER_Y: f32 = 0.5;
    pub const HIP_X: f32 = 0.1;
}

/// Meshes for every body part of one outfit.
pub struct CharacterMeshes {
    pub pelvis: Mesh,
    pub torso: Mesh,
    pub head: Mesh,
    pub upper_arm: Mesh,
    pub forearm: Mesh,
    pub thigh: Mesh,
    pub shin: Mesh,
}

pub fn character(outfit: Outfit) -> CharacterMeshes {
    let c = outfit.colors();
    let blue = matches!(outfit, Outfit::Blue);
    let red = matches!(outfit, Outfit::Red);

    // Pelvis: hips and belt, origin at hip joint height.
    let mut pelvis = Mesh::default();
    pelvis.add_box(v(0.0, 0.0, 0.0), v(0.34, 0.18, 0.22), q(), c.pants);
    pelvis.add_box(v(0.0, 0.07, 0.0), v(0.36, 0.05, 0.235), q(), darker(c.vest, 0.6));
    pelvis.add_box(v(0.0, 0.07, -0.12), v(0.06, 0.045, 0.01), q(), srgb(0.6, 0.55, 0.4)); // buckle
    pelvis.add_box(v(0.17, 0.0, 0.0), v(0.05, 0.12, 0.12), q(), darker(c.vest, 0.8)); // holster

    // Torso: origin at the hips, extends up TORSO.
    let mut torso = Mesh::default();
    torso.append(&Mesh::tapered_box(v(0.32, 0.24, 0.2), Vec2::new(0.42, 0.24), Vec2::ZERO), Mat4::from_translation(v(0.0, 0.12, 0.0)), c.shirt);
    torso.add_box(v(0.0, 0.39, 0.0), v(0.44, 0.24, 0.25), q(), c.shirt);
    torso.add_box(v(0.0, 0.52, 0.0), v(0.14, 0.04, 0.14), q(), darker(c.shirt, 0.8)); // collar
    if blue {
        // Plate carrier with magazine pouches and a team patch.
        torso.add_box(v(0.0, 0.3, -0.13), v(0.36, 0.34, 0.05), q(), c.vest);
        torso.add_box(v(0.0, 0.3, 0.13), v(0.36, 0.34, 0.05), q(), c.vest);
        for x in [-0.1, 0.0, 0.1] {
            torso.add_box(v(x, 0.2, -0.165), v(0.08, 0.11, 0.035), q(), darker(c.vest, 0.75));
        }
        torso.add_box(v(-0.24, 0.43, 0.0), v(0.03, 0.06, 0.08), q(), c.accent); // shoulder patch
        torso.add_box(v(0.24, 0.43, 0.0), v(0.03, 0.06, 0.08), q(), c.accent);
        torso.add_box(v(0.0, 0.38, 0.17), v(0.24, 0.26, 0.08), q(), darker(c.vest, 0.7)); // hydration pack
    } else if red {
        // Leather straps crossing the chest and a backpack.
        let strap = c.vest;
        torso.add_box(v(0.0, 0.32, -0.13), v(0.06, 0.48, 0.02), Quat::from_rotation_z(0.6), strap);
        torso.add_box(v(0.0, 0.32, -0.13), v(0.06, 0.48, 0.02), Quat::from_rotation_z(-0.6), strap);
        torso.add_box(v(0.0, 0.35, 0.18), v(0.3, 0.32, 0.12), q(), darker(c.vest, 0.9));
        torso.add_box(v(0.0, 0.47, 0.18), v(0.32, 0.06, 0.13), q(), darker(c.vest, 0.7));
        torso.add_box(v(0.1, 0.18, -0.13), v(0.1, 0.08, 0.04), q(), darker(c.vest, 0.8));
    } else {
        torso.add_box(v(0.0, 0.3, -0.13), v(0.34, 0.3, 0.04), q(), c.vest);
        torso.add_box(v(0.0, 0.3, 0.13), v(0.34, 0.3, 0.04), q(), c.vest);
    }

    // Head: origin at the base of the neck.
    let mut head = Mesh::default();
    head.add_box(v(0.0, 0.03, 0.0), v(0.1, 0.08, 0.1), q(), c.skin); // neck
    head.add_box(v(0.0, 0.14, 0.0), v(0.22, 0.24, 0.24), q(), c.skin);
    head.add_box(v(-0.05, 0.16, -0.121), v(0.035, 0.02, 0.01), q(), srgb(0.08, 0.07, 0.07)); // eyes
    head.add_box(v(0.05, 0.16, -0.121), v(0.035, 0.02, 0.01), q(), srgb(0.08, 0.07, 0.07));
    head.add_box(v(0.0, 0.12, -0.13), v(0.035, 0.05, 0.03), q(), darker(c.skin, 0.9)); // nose
    head.add_box(v(-0.115, 0.14, 0.0), v(0.02, 0.05, 0.04), q(), darker(c.skin, 0.92)); // ears
    head.add_box(v(0.115, 0.14, 0.0), v(0.02, 0.05, 0.04), q(), darker(c.skin, 0.92));
    if blue {
        head.add_box(v(0.0, 0.26, 0.0), v(0.26, 0.11, 0.28), q(), c.hat); // helmet
        head.add_box(v(0.0, 0.22, 0.01), v(0.27, 0.05, 0.29), q(), darker(c.hat, 0.8));
        head.add_box(v(0.0, 0.25, -0.15), v(0.2, 0.05, 0.02), q(), srgb(0.05, 0.08, 0.12)); // goggles
        head.add_box(v(0.0, 0.32, -0.08), v(0.04, 0.03, 0.05), q(), srgb(0.1, 0.1, 0.1)); // NVG mount
    } else if red {
        head.add_box(v(0.0, 0.26, 0.0), v(0.235, 0.1, 0.25), q(), c.hat); // beanie
        head.add_box(v(0.0, 0.22, 0.0), v(0.245, 0.03, 0.255), q(), darker(c.hat, 1.4));
        head.add_box(v(0.0, 0.075, -0.115), v(0.23, 0.1, 0.03), q(), c.accent); // bandana
        head.add_box(v(0.0, 0.045, -0.13), v(0.08, 0.06, 0.02), Quat::from_rotation_x(0.3), c.accent);
    } else {
        head.add_box(v(0.0, 0.26, 0.01), v(0.235, 0.08, 0.25), q(), c.hat); // cap
        head.add_box(v(0.0, 0.23, -0.15), v(0.2, 0.02, 0.1), q(), c.hat); // brim
    }

    // Arms: hang down from the shoulder / elbow.
    let mut upper_arm = Mesh::default();
    upper_arm.add_box(v(0.0, -0.14, 0.0), v(0.1, 0.29, 0.1), q(), c.shirt);
    if blue {
        upper_arm.add_box(v(0.0, -0.05, 0.0), v(0.115, 0.1, 0.115), q(), c.vest);
    }
    let mut forearm = Mesh::default();
    forearm.add_box(v(0.0, -0.1, 0.0), v(0.088, 0.2, 0.088), q(), if red { c.skin } else { darker(c.shirt, 0.9) });
    if red {
        forearm.add_box(v(0.0, -0.02, 0.0), v(0.095, 0.05, 0.095), q(), c.shirt); // rolled sleeve
    }
    forearm.add_box(v(0.0, -0.245, -0.005), v(0.085, 0.1, 0.1), q(), c.gloves); // hand

    // Legs.
    let mut thigh = Mesh::default();
    thigh.add_box(v(0.0, -0.23, 0.0), v(0.15, 0.46, 0.16), q(), c.pants);
    thigh.add_box(v(-0.085, -0.25, 0.0), v(0.03, 0.12, 0.09), q(), darker(c.pants, 0.8)); // cargo pocket
    let mut shin = Mesh::default();
    shin.add_box(v(0.0, -0.17, 0.0), v(0.13, 0.34, 0.14), q(), c.pants);
    if blue {
        shin.add_box(v(0.0, -0.04, -0.075), v(0.1, 0.1, 0.03), q(), c.vest); // knee pad
    }
    shin.append(&Mesh::tapered_box(v(0.14, 0.12, 0.27), Vec2::new(0.13, 0.15), Vec2::new(0.0, 0.04)), Mat4::from_translation(v(0.0, -0.4, -0.04)), c.boots);
    shin.add_box(v(0.0, -0.455, -0.045), v(0.145, 0.025, 0.28), q(), darker(c.boots, 0.5)); // sole

    CharacterMeshes { pelvis, torso, head, upper_arm, forearm, thigh, shin }
}

/// A weapon model and its attachment points (weapon space).
pub struct WeaponModel {
    pub body: Mesh,
    /// Detachable magazine (moves during reloads), positioned at `mag_pos`.
    pub mag: Option<Mesh>,
    pub mag_pos: Vec3,
    pub muzzle: Vec3,
    /// Where the left hand holds it (None = one-handed).
    pub support: Option<Vec3>,
    /// Shell ejection port.
    pub eject: Vec3,
}

/// Round tube from `a` to `b` with radii `ra` and `rb` (cone if one is 0).
fn tube(m: &mut Mesh, a: Vec3, b: Vec3, ra: f32, rb: f32, color: Vec4) {
    let d = b - a;
    let len = d.length().max(1e-4);
    let rot = Quat::from_rotation_arc(Vec3::Y, d / len);
    // Frustum: bottom (-Y) radius at `a`, top (+Y) at `b`.
    m.append(&Mesh::frustum(10, ra, rb), Mat4::from_scale_rotation_translation(Vec3::new(1.0, len, 1.0), rot, (a + b) * 0.5), color);
}

/// Straight tube along Z between two depths.
fn barrel(m: &mut Mesh, y: f32, z0: f32, z1: f32, r: f32, color: Vec4) {
    tube(m, v(0.0, y, z0), v(0.0, y, z1), r, r, color);
}

/// Straight tube along Z, off the center line.
fn barrel_at(m: &mut Mesh, x: f32, y: f32, z0: f32, z1: f32, r: f32, color: Vec4) {
    tube(m, v(x, y, z0), v(x, y, z1), r, r, color);
}

/// Box with softened (chamfered) edges.
fn rounded(m: &mut Mesh, center: Vec3, size: Vec3, bevel: f32, rot: Quat, color: Vec4) {
    m.append(&Mesh::beveled_box(size, bevel), Mat4::from_rotation_translation(rot, center), color);
}

pub fn weapon(kind: WeaponKind) -> WeaponModel {
    let steel = srgb(0.22, 0.23, 0.25);
    let black = srgb(0.07, 0.07, 0.08);
    let mut m = Mesh::default();
    match kind {
        WeaponKind::Machinegun => {
            // Chunky arena machinegun: boxy receiver, vented shroud, drum mag.
            let gun = srgb(0.30, 0.31, 0.33);
            let brass = srgb(0.62, 0.48, 0.22);
            rounded(&mut m, v(0.0, 0.04, -0.1), v(0.07, 0.09, 0.34), 0.016, q(), gun); // receiver
            rounded(&mut m, v(0.0, 0.095, -0.1), v(0.05, 0.02, 0.3), 0.006, q(), darker(gun, 0.7)); // top rail
            barrel(&mut m, 0.04, -0.27, -0.56, 0.032, darker(gun, 0.8)); // shroud
            for k in 0..5 {
                let z = -0.3 - k as f32 * 0.055;
                for k in 0..4 {
                    let a = k as f32 * std::f32::consts::FRAC_PI_2;
                    let (y, x) = (0.04 + a.sin() * 0.03, a.cos() * 0.03);
                    rounded(&mut m, v(x, y, z), v(0.012, 0.012, 0.03), 0.003, q(), black); // vents
                }
            }
            barrel(&mut m, 0.04, -0.56, -0.64, 0.014, black); // barrel
            tube(&mut m, v(0.0, 0.04, -0.62), v(0.0, 0.04, -0.66), 0.018, 0.022, black); // flash hider
            // Carry handle.
            rounded(&mut m, v(0.0, 0.165, -0.1), v(0.022, 0.018, 0.2), 0.006, q(), black);
            for z in [-0.19, -0.01] {
                rounded(&mut m, v(0.0, 0.13, z), v(0.02, 0.06, 0.02), 0.005, q(), black);
            }
            rounded(&mut m, v(0.0, -0.05, 0.02), v(0.036, 0.11, 0.048), 0.012, Quat::from_rotation_x(0.3), black); // grip
            tube(&mut m, v(0.0, -0.01, -0.02), v(0.0, -0.01, -0.09), 0.008, 0.008, gun); // trigger guard
            rounded(&mut m, v(0.0, 0.03, 0.17), v(0.05, 0.08, 0.16), 0.02, q(), darker(gun, 0.75)); // stock
            rounded(&mut m, v(0.0, 0.0, 0.25), v(0.055, 0.12, 0.02), 0.006, q(), black); // butt pad
            rounded(&mut m, v(0.0, -0.01, -0.36), v(0.034, 0.07, 0.05), 0.012, q(), black); // fore grip
            let mut mag = Mesh::default();
            // Drum magazine with a brass window.
            tube(&mut mag, v(-0.035, -0.06, 0.0), v(0.035, -0.06, 0.0), 0.065, 0.065, darker(gun, 0.6));
            tube(&mut mag, v(0.036, -0.06, 0.0), v(0.04, -0.06, 0.0), 0.04, 0.04, brass);
            tube(&mut mag, v(-0.04, -0.06, 0.0), v(-0.036, -0.06, 0.0), 0.04, 0.04, brass);
            rounded(&mut mag, v(0.0, -0.005, 0.0), v(0.03, 0.03, 0.05), 0.006, q(), darker(gun, 0.6));
            WeaponModel {
                body: m,
                mag: Some(mag),
                mag_pos: v(0.0, 0.0, -0.17),
                muzzle: v(0.0, 0.04, -0.66),
                support: Some(v(0.0, -0.02, -0.36)),
                eject: v(0.04, 0.06, -0.1),
            }
        }
        WeaponKind::Shotgun => {
            // Double-barreled super shotgun: side-by-side barrels, walnut stock.
            let wood = srgb(0.46, 0.25, 0.11);
            let blue_steel = srgb(0.17, 0.18, 0.22);
            rounded(&mut m, v(0.0, 0.03, -0.04), v(0.07, 0.07, 0.16), 0.016, q(), srgb(0.5, 0.5, 0.52)); // engraved receiver
            for x in [-0.019, 0.019] {
                barrel_at(&mut m, x, 0.055, -0.12, -0.72, 0.019, blue_steel); // barrels
                barrel_at(&mut m, x, 0.055, -0.715, -0.73, 0.021, black); // muzzles
            }
            rounded(&mut m, v(0.0, 0.08, -0.42), v(0.012, 0.01, 0.6), 0.003, q(), darker(blue_steel, 0.8)); // rib
            m.append(&Mesh::sphere(6, 4), Mat4::from_scale_rotation_translation(Vec3::splat(0.008), q(), v(0.0, 0.09, -0.71)), srgb(0.9, 0.85, 0.6)); // bead
            rounded(&mut m, v(0.0, 0.02, -0.3), v(0.06, 0.045, 0.24), 0.014, q(), wood); // forend
            rounded(&mut m, v(0.0, 0.075, 0.03), v(0.016, 0.03, 0.03), 0.005, Quat::from_rotation_x(-0.5), black); // top lever
            for x in [-0.012, 0.012] {
                rounded(&mut m, v(x, 0.065, 0.04), v(0.01, 0.026, 0.014), 0.003, Quat::from_rotation_x(-0.6), black); // hammers
            }
            rounded(&mut m, v(0.0, -0.035, 0.05), v(0.036, 0.09, 0.05), 0.013, Quat::from_rotation_x(0.45), wood); // wrist
            tube(&mut m, v(0.0, -0.01, -0.01), v(0.0, -0.01, -0.09), 0.008, 0.008, blue_steel); // trigger guard
            m.append(&Mesh::tapered_box(v(0.05, 0.3, 0.07), Vec2::new(0.052, 0.13), Vec2::new(0.0, -0.03)), Mat4::from_rotation_translation(Quat::from_rotation_x(1.45), v(0.0, -0.035, 0.24)), wood);
            rounded(&mut m, v(0.0, -0.06, 0.39), v(0.056, 0.15, 0.02), 0.006, Quat::from_rotation_x(0.12), black); // recoil pad
            WeaponModel { body: m, mag: None, mag_pos: Vec3::ZERO, muzzle: v(0.0, 0.055, -0.73), support: Some(v(0.0, -0.01, -0.3)), eject: v(0.0, 0.08, -0.08) }
        }
        WeaponKind::Flak => {
            // Flak cannon: fat barrel cluster, glowing ammo window, heat fins.
            let iron = srgb(0.32, 0.27, 0.22);
            let hot = srgb(1.0, 0.55, 0.15);
            rounded(&mut m, v(0.0, 0.04, -0.06), v(0.12, 0.13, 0.36), 0.03, q(), iron); // breech block
            rounded(&mut m, v(0.0, 0.04, -0.08), v(0.126, 0.04, 0.12), 0.01, q(), hot); // ammo window
            barrel(&mut m, 0.05, -0.24, -0.52, 0.06, darker(iron, 0.8)); // barrel housing
            for k in 0..4 {
                let z = -0.27 - k as f32 * 0.06;
                barrel(&mut m, 0.05, z - 0.008, z + 0.008, 0.075, darker(iron, 0.55)); // heat fins
            }
            tube(&mut m, v(0.0, 0.05, -0.52), v(0.0, 0.05, -0.6), 0.06, 0.075, black); // flared muzzle
            for a in [0.6f32, 2.2, 3.8, 5.4] {
                let (y, x) = (0.05 + a.sin() * 0.032, a.cos() * 0.032);
                barrel_at(&mut m, x, y, -0.585, -0.605, 0.016, srgb(0.03, 0.03, 0.03)); // bores
            }
            barrel_at(&mut m, 0.0, 0.05, -0.59, -0.605, 0.013, hot); // glowing core
            rounded(&mut m, v(0.0, 0.14, -0.08), v(0.03, 0.05, 0.16), 0.01, q(), black); // handle
            rounded(&mut m, v(0.0, -0.06, 0.03), v(0.04, 0.11, 0.05), 0.014, Quat::from_rotation_x(0.3), black); // grip
            rounded(&mut m, v(0.0, 0.03, 0.18), v(0.08, 0.1, 0.12), 0.025, q(), darker(iron, 0.7)); // rear block
            for x in [-0.064, 0.064] {
                tube(&mut m, v(x, 0.0, -0.2), v(x, 0.0, 0.1), 0.012, 0.012, srgb(0.5, 0.42, 0.25)); // side pipes
            }
            WeaponModel { body: m, mag: None, mag_pos: Vec3::ZERO, muzzle: v(0.0, 0.05, -0.6), support: Some(v(0.0, -0.02, -0.3)), eject: Vec3::ZERO }
        }
        WeaponKind::Railgun => {
            // Railgun: twin rails with glowing coils along the length.
            let body_c = srgb(0.24, 0.27, 0.25);
            let glow = srgb(0.35, 1.0, 0.45);
            rounded(&mut m, v(0.0, 0.04, -0.06), v(0.07, 0.1, 0.4), 0.02, q(), body_c); // body
            rounded(&mut m, v(0.0, 0.05, 0.02), v(0.074, 0.03, 0.14), 0.008, q(), glow); // power cell window
            for x in [-0.028, 0.028] {
                rounded(&mut m, v(x, 0.05, -0.55), v(0.014, 0.05, 0.7), 0.005, q(), darker(body_c, 0.7)); // rails
            }
            barrel(&mut m, 0.05, -0.2, -0.9, 0.01, black); // core
            for k in 0..9 {
                let z = -0.26 - k as f32 * 0.07;
                barrel(&mut m, 0.05, z - 0.01, z + 0.01, 0.034, glow); // coils
            }
            barrel(&mut m, 0.05, -0.88, -0.92, 0.04, darker(body_c, 0.6)); // muzzle cap
            // Sight.
            barrel(&mut m, 0.135, -0.18, 0.02, 0.016, black);
            barrel(&mut m, 0.135, -0.181, -0.185, 0.018, srgb(0.2, 0.6, 0.3));
            rounded(&mut m, v(0.0, 0.105, -0.08), v(0.02, 0.03, 0.04), 0.005, q(), black);
            rounded(&mut m, v(0.0, -0.05, 0.03), v(0.036, 0.1, 0.046), 0.012, Quat::from_rotation_x(0.3), black); // grip
            m.append(&Mesh::tapered_box(v(0.05, 0.24, 0.07), Vec2::new(0.05, 0.1), Vec2::ZERO), Mat4::from_rotation_translation(Quat::from_rotation_x(1.5), v(0.0, 0.0, 0.25)), body_c);
            rounded(&mut m, v(0.0, -0.01, -0.3), v(0.034, 0.06, 0.06), 0.012, q(), black); // fore grip
            WeaponModel { body: m, mag: None, mag_pos: Vec3::ZERO, muzzle: v(0.0, 0.05, -0.92), support: Some(v(0.0, -0.02, -0.3)), eject: Vec3::ZERO }
        }
        WeaponKind::Rocket => {
            // Three-barrel rotary launcher (right-click fires all three).
            let olive = srgb(0.36, 0.34, 0.24);
            rounded(&mut m, v(0.0, 0.06, 0.02), v(0.12, 0.12, 0.34), 0.03, q(), olive); // body
            for k in 0..3 {
                let a = k as f32 * std::f32::consts::TAU / 3.0 + 0.5;
                let (y, x) = (0.07 + a.sin() * 0.045, a.cos() * 0.045);
                barrel_at(&mut m, x, y, -0.14, -0.62, 0.032, darker(olive, 0.8)); // tubes
                barrel_at(&mut m, x, y, -0.6, -0.64, 0.037, black); // muzzle rings
                tube(&mut m, v(x, y, -0.6), v(x, y, -0.63), 0.02, 0.0, srgb(0.75, 0.18, 0.1)); // warheads
            }
            for z in [-0.25, -0.45] {
                barrel(&mut m, 0.07, z - 0.012, z + 0.012, 0.09, darker(olive, 0.6)); // clamp rings
            }
            rounded(&mut m, v(0.0, 0.16, -0.12), v(0.03, 0.05, 0.14), 0.008, q(), black); // sight
            rounded(&mut m, v(0.0, 0.18, -0.12), v(0.05, 0.012, 0.03), 0.004, q(), srgb(0.9, 0.2, 0.15)); // sight light
            rounded(&mut m, v(0.0, -0.04, 0.0), v(0.036, 0.1, 0.046), 0.012, Quat::from_rotation_x(0.25), black); // grip
            rounded(&mut m, v(0.0, -0.02, -0.33), v(0.032, 0.08, 0.042), 0.01, q(), black); // front grip
            tube(&mut m, v(0.0, 0.07, 0.19), v(0.0, 0.07, 0.25), 0.07, 0.085, black); // exhaust
            WeaponModel { body: m, mag: None, mag_pos: Vec3::ZERO, muzzle: v(0.0, 0.07, -0.65), support: Some(v(0.0, -0.03, -0.33)), eject: Vec3::ZERO }
        }
        WeaponKind::Grenade => {
            let brown = srgb(0.36, 0.26, 0.16);
            barrel(&mut m, 0.06, -0.18, -0.56, 0.037, steel); // barrel
            barrel(&mut m, 0.06, -0.55, -0.59, 0.045, black); // muzzle ring
            barrel(&mut m, 0.03, -0.06, -0.18, 0.06, brown); // revolving drum
            for k in 0..6 {
                let a = k as f32 * std::f32::consts::TAU / 6.0;
                let (y, x) = (0.03 + a.sin() * 0.06, a.cos() * 0.06);
                tube(&mut m, v(x, y, -0.065), v(x, y, -0.175), 0.012, 0.012, darker(brown, 0.6)); // flutes
            }
            rounded(&mut m, v(0.0, -0.045, 0.02), v(0.036, 0.1, 0.046), 0.012, Quat::from_rotation_x(0.3), black); // grip
            rounded(&mut m, v(0.0, 0.02, 0.18), v(0.04, 0.08, 0.2), 0.014, q(), steel); // stock
            WeaponModel { body: m, mag: None, mag_pos: Vec3::ZERO, muzzle: v(0.0, 0.06, -0.6), support: Some(v(0.0, -0.01, -0.3)), eject: Vec3::ZERO }
        }
        WeaponKind::Shock => {
            let white = srgb(0.78, 0.78, 0.84);
            let glow = srgb(0.75, 0.45, 1.0);
            rounded(&mut m, v(0.0, 0.05, -0.2), v(0.075, 0.12, 0.62), 0.025, q(), white); // body
            barrel(&mut m, 0.12, 0.05, -0.32, 0.022, darker(white, 0.6)); // spine
            for k in 0..4 {
                let z = -0.32 - k as f32 * 0.07;
                barrel(&mut m, 0.05, z - 0.017, z + 0.017, 0.05, glow); // energy coils
            }
            for x in [-0.025, 0.025] {
                tube(&mut m, v(x, 0.06, -0.52), v(x, 0.06, -0.66), 0.009, 0.005, black); // prongs
            }
            rounded(&mut m, v(0.0, -0.045, 0.02), v(0.036, 0.1, 0.046), 0.012, Quat::from_rotation_x(0.3), black); // grip
            rounded(&mut m, v(0.0, 0.03, 0.17), v(0.05, 0.09, 0.14), 0.02, q(), white); // stock
            WeaponModel { body: m, mag: None, mag_pos: Vec3::ZERO, muzzle: v(0.0, 0.06, -0.66), support: Some(v(0.0, -0.02, -0.36)), eject: Vec3::ZERO }
        }
        WeaponKind::Lightning => {
            let dark = srgb(0.2, 0.22, 0.28);
            let glow = srgb(0.5, 0.8, 1.0);
            rounded(&mut m, v(0.0, 0.04, -0.1), v(0.08, 0.1, 0.36), 0.022, q(), dark); // body
            for k in 0..3 {
                let z = -0.3 - k as f32 * 0.06;
                barrel(&mut m, 0.04, z - 0.012, z + 0.012, 0.05, glow); // coils
            }
            for x in [-0.03, 0.03] {
                tube(&mut m, v(x, 0.04, -0.34), v(x, 0.04, -0.55), 0.009, 0.005, steel); // prongs
            }
            rounded(&mut m, v(0.0, -0.045, 0.02), v(0.036, 0.1, 0.046), 0.012, Quat::from_rotation_x(0.3), black); // grip
            barrel(&mut m, 0.11, 0.01, -0.11, 0.026, darker(dark, 0.6)); // battery
            WeaponModel { body: m, mag: None, mag_pos: Vec3::ZERO, muzzle: v(0.0, 0.04, -0.55), support: Some(v(0.0, -0.02, -0.26)), eject: Vec3::ZERO }
        }
        WeaponKind::Translocator => {
            // A chunky disc launcher: the disc sits in a cradle on top and
            // leaves it when thrown (the "mag" is the loaded disc).
            let shell = srgb(0.32, 0.34, 0.38);
            let trim = srgb(0.85, 0.55, 0.15);
            let glow = srgb(0.45, 0.85, 1.0);
            rounded(&mut m, v(0.0, 0.02, -0.08), v(0.075, 0.075, 0.3), 0.025, q(), shell); // main body
            rounded(&mut m, v(0.0, 0.0, -0.22), v(0.065, 0.05, 0.08), 0.02, Quat::from_rotation_x(-0.25), darker(shell, 0.8)); // nose
            for x in [-0.045, 0.045] {
                rounded(&mut m, v(x, 0.065, -0.14), v(0.014, 0.03, 0.2), 0.006, q(), trim); // cradle rails
                tube(&mut m, v(x, 0.05, -0.04), v(x, 0.05, -0.2), 0.009, 0.009, glow); // launch coils
            }
            rounded(&mut m, v(0.0, 0.05, -0.02), v(0.08, 0.03, 0.06), 0.01, q(), darker(shell, 0.7)); // cradle back stop
            barrel(&mut m, 0.02, -0.235, -0.255, 0.032, glow); // emitter ring
            barrel(&mut m, 0.02, -0.252, -0.262, 0.018, srgb(1.0, 1.0, 1.0)); // emitter core
            rounded(&mut m, v(0.0, 0.01, 0.1), v(0.06, 0.06, 0.08), 0.02, q(), darker(shell, 0.85)); // battery
            rounded(&mut m, v(0.036, 0.01, 0.1), v(0.006, 0.03, 0.05), 0.003, q(), glow); // charge window
            tube(&mut m, v(-0.028, 0.04, 0.12), v(-0.04, 0.085, 0.15), 0.004, 0.003, black); // stub antenna
            m.append(&Mesh::sphere(6, 4), Mat4::from_scale_rotation_translation(Vec3::splat(0.008), q(), v(-0.04, 0.088, 0.15)), trim); // antenna tip
            rounded(&mut m, v(0.0, -0.05, 0.02), v(0.038, 0.11, 0.05), 0.014, Quat::from_rotation_x(0.3), black); // grip
            tube(&mut m, v(0.0, -0.01, -0.02), v(0.0, -0.01, -0.09), 0.008, 0.008, shell); // trigger guard
            let mut mag = trans_disc();
            for vert in &mut mag.vertices {
                vert.position = (Vec3::from(vert.position) * 0.6).to_array();
            }
            WeaponModel { body: m, mag: Some(mag), mag_pos: v(0.0, 0.085, -0.13), muzzle: v(0.0, 0.08, -0.26), support: None, eject: Vec3::ZERO }
        }
        WeaponKind::Hammer => {
            // Impact hammer: a pneumatic piston with a heavy striking plate.
            let yellow = srgb(0.78, 0.6, 0.12);
            let hazard = srgb(0.1, 0.1, 0.1);
            rounded(&mut m, v(0.0, 0.03, -0.08), v(0.09, 0.1, 0.24), 0.025, q(), yellow); // motor housing
            for k in 0..3 {
                let z = -0.02 - k as f32 * 0.06;
                rounded(&mut m, v(0.0, 0.03, z), v(0.094, 0.104, 0.02), 0.006, q(), hazard); // hazard stripes
            }
            barrel(&mut m, 0.03, -0.2, -0.4, 0.04, steel); // cylinder
            barrel(&mut m, 0.03, -0.4, -0.5, 0.022, srgb(0.7, 0.72, 0.75)); // piston rod
            for x in [-0.045, 0.045] {
                barrel_at(&mut m, x, 0.075, -0.18, -0.44, 0.008, black); // hydraulic lines
            }
            tube(&mut m, v(0.0, 0.03, -0.5), v(0.0, 0.03, -0.54), 0.05, 0.09, darker(steel, 0.8)); // plate bell
            barrel(&mut m, 0.03, -0.54, -0.58, 0.09, srgb(0.5, 0.5, 0.53)); // striking plate
            for a in 0..6 {
                let a = a as f32 * std::f32::consts::TAU / 6.0;
                let (y, x) = (0.03 + a.sin() * 0.065, a.cos() * 0.065);
                m.append(&Mesh::sphere(6, 4), Mat4::from_scale_rotation_translation(Vec3::splat(0.009), q(), v(x, y, -0.585)), black); // studs
            }
            rounded(&mut m, v(0.0, -0.05, 0.02), v(0.04, 0.11, 0.05), 0.014, Quat::from_rotation_x(0.3), black); // grip
            rounded(&mut m, v(0.0, 0.12, -0.1), v(0.03, 0.03, 0.16), 0.01, q(), black); // top handle
            rounded(&mut m, v(0.0, 0.03, 0.07), v(0.06, 0.08, 0.06), 0.015, q(), darker(yellow, 0.6)); // tank
            WeaponModel { body: m, mag: None, mag_pos: Vec3::ZERO, muzzle: v(0.0, 0.03, -0.58), support: Some(v(0.0, 0.1, -0.1)), eject: Vec3::ZERO }
        }
    }
}

/// The translocator disc (about 0.3 m across, centered): a dark puck with
/// a bright rim and dome. Vertex colors are near-white where it should glow
/// so a team-colored material tints the lights.
pub fn trans_disc() -> Mesh {
    let mut m = Mesh::default();
    let body = srgb(0.22, 0.22, 0.24);
    let light = srgb(1.0, 1.0, 1.0);
    tube(&mut m, v(0.0, -0.02, 0.0), v(0.0, 0.02, 0.0), 0.15, 0.13, body); // puck
    tube(&mut m, v(0.0, -0.028, 0.0), v(0.0, -0.02, 0.0), 0.12, 0.15, darker(body, 0.7)); // underside bevel
    tube(&mut m, v(0.0, -0.008, 0.0), v(0.0, 0.008, 0.0), 0.157, 0.157, light); // glowing rim band
    tube(&mut m, v(0.0, 0.02, 0.0), v(0.0, 0.05, 0.0), 0.06, 0.035, light); // dome
    for k in 0..3 {
        let a = k as f32 * std::f32::consts::TAU / 3.0;
        let (s, c) = a.sin_cos();
        rounded(&mut m, v(c * 0.1, 0.024, s * 0.1), v(0.06, 0.012, 0.02), 0.004, Quat::from_rotation_y(-a), darker(body, 1.6)); // fins
    }
    m
}

/// First-person arm: sleeve plus glove, hanging down -Y from the joint.
pub fn fp_arm(outfit: Outfit) -> (Mesh, Mesh) {
    let c = outfit.colors();
    let mut upper = Mesh::default();
    upper.add_box(v(0.0, -0.19, 0.0), v(0.1, 0.38, 0.1), q(), c.shirt);
    let mut fore = Mesh::default();
    let sleeve = if matches!(outfit, Outfit::Red) { c.skin } else { darker(c.shirt, 0.9) };
    fore.add_box(v(0.0, -0.15, 0.0), v(0.08, 0.3, 0.08), q(), sleeve);
    fore.add_box(v(0.0, -0.03, 0.0), v(0.09, 0.06, 0.09), q(), darker(c.shirt, 0.8)); // cuff
    fore.add_box(v(0.0, -0.31, 0.0), v(0.084, 0.04, 0.084), q(), c.gloves); // glove cuff
    fore.add_box(v(0.0, -0.36, -0.01), v(0.075, 0.09, 0.09), q(), c.gloves); // hand
    fore.add_box(v(0.032, -0.35, -0.05), v(0.022, 0.055, 0.022), q(), c.gloves); // thumb
    (upper, fore)
}

/// Two-bone IK: returns the middle joint (elbow/knee) for a limb from `root`
/// reaching toward `target`, bending toward `pole`.
pub fn two_bone_ik(root: Vec3, target: Vec3, l1: f32, l2: f32, pole: Vec3) -> Vec3 {
    let d = target - root;
    let dist = d.length().clamp(0.01, l1 + l2 - 1e-4);
    let dir = d.normalize_or(Vec3::NEG_Y);
    let cos_a = ((l1 * l1 + dist * dist - l2 * l2) / (2.0 * l1 * dist)).clamp(-1.0, 1.0);
    let sin_a = (1.0 - cos_a * cos_a).sqrt();
    let bend = (pole - dir * pole.dot(dir)).normalize_or(dir.any_orthonormal_vector());
    root + (dir * cos_a + bend * sin_a) * l1
}

/// Rotation that points a limb's -Y axis from `a` to `b`, keeping its -Z
/// axis close to `forward` (so feet and hands face the right way).
pub fn bone_rotation(a: Vec3, b: Vec3, forward: Vec3) -> Quat {
    let y = (a - b).normalize_or(Vec3::Y);
    let back = -forward;
    let z = (back - y * back.dot(y)).normalize_or(y.any_orthonormal_vector());
    let x = y.cross(z);
    Quat::from_mat3(&rust_engine::glam::Mat3::from_cols(x, y, z)).normalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ik_reaches_target_with_correct_lengths() {
        let root = Vec3::new(0.0, 1.0, 0.0);
        let target = Vec3::new(0.2, 0.3, -0.3);
        let mid = two_bone_ik(root, target, 0.46, 0.46, Vec3::NEG_Z);
        assert!((mid.distance(root) - 0.46).abs() < 1e-4);
        assert!((mid.distance(target) - 0.46).abs() < 1e-3);
        assert!(mid.z < root.z.min(target.z) + 0.01, "knee should bend forward: {mid}");
    }

    #[test]
    fn bone_rotation_points_down_the_bone() {
        let r = bone_rotation(Vec3::ZERO, Vec3::new(0.0, -1.0, -1.0), Vec3::NEG_Z);
        let down = r * Vec3::NEG_Y;
        assert!((down - Vec3::new(0.0, -1.0, -1.0).normalize()).length() < 1e-4);
    }

    #[test]
    fn models_build() {
        for o in [Outfit::Red, Outfit::Blue, Outfit::Solo([200, 50, 50])] {
            let c = character(o);
            assert!(c.torso.vertices.len() > 100 && c.head.vertices.len() > 100);
        }
        for w in WeaponKind::ALL {
            let m = weapon(w);
            assert!(!m.body.vertices.is_empty());
            assert!(m.muzzle.z < -0.2);
        }
    }
}
