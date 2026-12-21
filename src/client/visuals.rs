//! 3D scene management on the client: map geometry, animated player models,
//! the first-person weapon and arms, and short-lived effects.

use super::models::{self, body, bone_rotation, two_bone_ik, Outfit, WeaponModel};
use crate::shared::map::Map;
use crate::shared::player::hitboxes;
use super::content::ModContent;
use crate::shared::weapons::{Beam, ProjectileKind, WeaponKind};
use rust_engine::collision::CollisionWorld;
use rust_engine::prelude::*;
use std::collections::HashMap;

pub struct Meshes {
    pub cube: MeshHandle,
    pub sphere: MeshHandle,
    pub disc: MeshHandle,
}

/// Marks entities belonging to the loaded map.
pub struct MapTag;

/// A light whose brightness follows a flicker pattern.
pub struct LightStyle {
    pub style: u8,
    pub base: f32,
    pub phase: f32,
}

/// A torch flame (scales with its light's flicker).
pub struct Flame {
    pub style: u8,
    pub phase: f32,
    pub base_scale: Vec3,
}

/// Lava surface (gently bobs).
pub struct LavaSurface {
    pub base_y: f32,
}

/// Animated glow on jump pads and teleporters: (base position, base scale, kind).
pub struct TriggerGlow {
    pub pos: Vec3,
    pub scale: Vec3,
    pub phase: f32,
    pub portal: bool,
}

/// Brightness patterns, sampled 10 times per second: 'a' = dark, 'm' =
/// normal, 'z' = double brightness.
const LIGHT_STYLES: [&str; 8] = [
    "m",
    "mmnmmlmnomlmmnmlnommlmn",
    "acegikmoqsuwyywusqomkigeca",
    "mmmmnmmmlmmmmnnmmmlkmm",
    "zaazaazaazaa",
    "ijklmnopqrqponmlkj",
    "mnolmnmpmlmnomnl",
    "mmmamammmmammamaa",
];

pub fn light_level(style: u8, time: f32) -> f32 {
    let pattern = LIGHT_STYLES[style as usize % LIGHT_STYLES.len()].as_bytes();
    let i = (time * 10.0) as usize % pattern.len();
    (pattern[i].saturating_sub(b'a')) as f32 / 12.0
}

pub const PLAYER_COLORS: [[f32; 3]; 12] = [
    [0.95, 0.30, 0.25],
    [0.25, 0.55, 0.95],
    [0.30, 0.85, 0.40],
    [0.95, 0.80, 0.20],
    [0.80, 0.35, 0.90],
    [0.20, 0.85, 0.85],
    [0.95, 0.55, 0.20],
    [0.90, 0.45, 0.65],
    [0.55, 0.85, 0.25],
    [0.45, 0.45, 0.95],
    [0.85, 0.85, 0.85],
    [0.60, 0.40, 0.25],
];

pub fn player_color(id: u8) -> [f32; 3] {
    PLAYER_COLORS[id as usize % PLAYER_COLORS.len()]
}

pub fn view_rotation(yaw: f32, pitch: f32) -> Quat {
    Quat::from_rotation_y(-yaw) * Quat::from_rotation_x(pitch)
}

// ------------------------------------------------------------------ assets

struct CharacterHandles {
    pelvis: MeshHandle,
    torso: MeshHandle,
    head: MeshHandle,
    upper_arm: MeshHandle,
    forearm: MeshHandle,
    thigh: MeshHandle,
    shin: MeshHandle,
}

struct WeaponHandles {
    body: MeshHandle,
    mag: Option<MeshHandle>,
    model: WeaponModel,
}

fn weapon_handles(ctx: &mut Context, content: Option<&ModContent>) -> HashMap<WeaponKind, WeaponHandles> {
    WeaponKind::ALL
        .into_iter()
        .map(|w| {
            let model = weapon_model(w, content);
            let body = ctx.renderer.add_mesh(&model.body);
            let mag = model.mag.as_ref().map(|m| ctx.renderer.add_mesh(m));
            (w, WeaponHandles { body, mag, model })
        })
        .collect()
}

/// The model for a weapon slot: a mod's model file (`model = ...` in
/// weapons.cfg, or `models/<weapon>.obj`), else the built-in model of the
/// weapon it looks like.
fn weapon_model(w: WeaponKind, content: Option<&ModContent>) -> WeaponModel {
    let def = w.def();
    let muzzle = def.muzzle.map(Vec3::from);
    if let Some(c) = content {
        let path = def.model_file.map(String::from).unwrap_or_else(|| format!("models/{}.obj", format!("{w:?}").to_ascii_lowercase()));
        if let Some(mut body) = c.model(&path) {
            // Model colors are sRGB (what an image editor shows), like the built-in models.
            for v in &mut body.vertices {
                let c = srgb(v.color[0], v.color[1], v.color[2]);
                v.color = [c.x, c.y, c.z, v.color[3]];
            }
            return WeaponModel {
                body,
                mag: None,
                mag_pos: Vec3::ZERO,
                muzzle: muzzle.unwrap_or(Vec3::new(0.0, 0.05, -0.6)),
                support: Some(Vec3::new(0.0, -0.02, -0.3)),
                eject: Vec3::ZERO,
            };
        }
    }
    let mut m = models::weapon(w.look());
    if let Some(mz) = muzzle {
        m.muzzle = mz;
    }
    m
}

/// Materials for characters and guns: vertex colors times a grime layer.
#[derive(Clone, Copy)]
struct ModelMaterials {
    body: Material,
    gun: Material,
}

// ------------------------------------------------------------------ players

/// Animation inputs for a remote player this frame.
#[derive(Clone, Copy)]
pub struct PlayerPose {
    pub pos: Vec3,
    pub vel: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub ducked: bool,
    pub on_ground: bool,
    pub alive: bool,
    pub weapon: WeaponKind,
    pub reloading: bool,
    pub visible: bool,
}

// Part order: pelvis, torso, head, upper arm L/R, forearm L/R, thigh L/R,
// shin L/R, gun, magazine.
const P_GUN: usize = 11;
const P_MAG: usize = 12;
const PARTS: usize = 13;

pub struct PlayerModel {
    parts: [Entity; PARTS],
    outfit: Outfit,
    walk_phase: f32,
    smooth_vel: Vec3,
    lean: f32,
    kick: f32,
    reload_t: f32,
    switch_t: f32,
    last_weapon: WeaponKind,
    land_t: f32,
    was_on_ground: bool,
    breathe: f32,
    dead_for: Option<f32>,
    death_pos: Vec3,
    death_yaw: f32,
    death_dir: Vec3,
}

/// One part's model-space transform.
#[derive(Clone, Copy)]
struct Bone {
    pos: Vec3,
    rot: Quat,
}

fn bone(pos: Vec3, rot: Quat) -> Bone {
    Bone { pos, rot }
}

/// Model-space weapon transform for a pose (origin at the grip).
fn weapon_bone(pose: &PlayerPose, m: &PlayerModel, torso: Bone) -> Bone {
    let shoulder_mid = torso.pos + torso.rot * Vec3::new(0.0, body::SHOULDER_Y - 0.06, 0.0);
    let reach = match pose.weapon.look() {
        WeaponKind::Hammer => -0.3,
        WeaponKind::Translocator => -0.38,
        _ => -0.2,
    };
    let side = if pose.weapon == WeaponKind::Translocator { 0.04 } else { 0.1 };
    let lowered = (m.switch_t / 0.35).clamp(0.0, 1.0) * 0.9;
    let reload = (m.reload_t * std::f32::consts::PI * 2.0).sin().abs() * pose.reloading as u8 as f32;
    let pitch = pose.pitch - lowered - reload * 0.35;
    let rot = Quat::from_rotation_x(pitch) * Quat::from_rotation_z(reload * 0.6);
    let pos = shoulder_mid + Quat::from_rotation_x(pitch) * Vec3::new(side, -0.12, reach + m.kick * 0.07);
    bone(pos, rot)
}

/// Compute every part's model-space transform.
fn rig(pose: &PlayerPose, m: &PlayerModel, gun: &WeaponModel, dead: f32) -> [Bone; PARTS] {
    let forward = Vec3::NEG_Z;
    // Movement direction in model space drives the stepping.
    let local_vel = Quat::from_rotation_y(pose.yaw) * m.smooth_vel;
    let speed = Vec2::new(local_vel.x, local_vel.z).length();
    let amount = (speed / 6.35).min(1.2);
    let step_dir = if speed > 0.1 { Vec3::new(local_vel.x, 0.0, local_vel.z) / speed } else { Vec3::NEG_Z };

    let crumple = (dead / 0.25).min(1.0);
    let crouch_hip = 0.55;
    let mut hip_y = if pose.ducked { crouch_hip } else { 0.9 };
    hip_y -= (m.walk_phase * 2.0).cos().abs() * 0.03 * amount + m.land_t * 0.12 + crumple * 0.3;
    let breathe = m.breathe.sin() * 0.008;

    let pelvis = bone(Vec3::new(0.0, hip_y, 0.0), Quat::from_rotation_z(m.lean * 0.5));
    let torso_lean = if pose.ducked { -0.42 } else { -0.05 * amount };
    let torso = bone(
        pelvis.pos + Vec3::Y * 0.06,
        Quat::from_rotation_z(m.lean) * Quat::from_rotation_x(torso_lean + pose.pitch * 0.2 + breathe),
    );
    // The head sits where the hitbox is, looking where the player aims.
    let hb = hitboxes(Vec3::ZERO, pose.ducked);
    let head = bone(hb.head_center - Vec3::Y * (0.14 + crumple * 0.3), Quat::from_rotation_x(pose.pitch * 0.6));

    // Legs: two-bone IK toward animated foot targets.
    let mut legs = [(Bone { pos: Vec3::ZERO, rot: Quat::IDENTITY }, Bone { pos: Vec3::ZERO, rot: Quat::IDENTITY }); 2];
    for (i, side) in [-1.0f32, 1.0].into_iter().enumerate() {
        let hip = pelvis.pos + pelvis.rot * Vec3::new(side * body::HIP_X, -0.04, 0.0);
        let phase = m.walk_phase + if i == 0 { 0.0 } else { std::f32::consts::PI };
        let stride = 0.32 * amount;
        let mut foot = Vec3::new(side * 0.13, 0.04, if pose.ducked { -0.06 } else { 0.0 });
        if pose.on_ground && dead == 0.0 {
            foot += step_dir * (phase.sin() * stride);
            foot.y += phase.cos().max(0.0) * 0.12 * amount;
        } else if dead == 0.0 {
            foot += Vec3::new(0.0, 0.32 + side * 0.05, 0.08 - side * 0.12); // tucked jump pose
        }
        let knee_pole = Vec3::new(side * 0.15, 0.0, -1.0);
        let knee = two_bone_ik(hip, foot, body::THIGH, body::SHIN, knee_pole);
        let foot_end = knee + (foot - knee).normalize_or(Vec3::NEG_Y) * body::SHIN;
        legs[i] = (bone(hip, bone_rotation(hip, knee, forward)), bone(knee, bone_rotation(knee, foot_end, forward)));
    }

    // Weapon and arms: hands on the gun.
    let gun_b = weapon_bone(pose, m, torso);
    let to_model = |p: Vec3| gun_b.pos + gun_b.rot * p;
    let grip = to_model(Vec3::new(0.0, -0.04, 0.0));
    let mag_world = to_model(gun.mag_pos);
    let support = match (gun.support, pose.reloading && pose.weapon.look() != WeaponKind::Hammer) {
        (_, true) => {
            // Left hand goes to the magazine and down, as if swapping it.
            let t = (m.reload_t * std::f32::consts::PI * 2.0).sin().max(0.0);
            Some(mag_world - Vec3::Y * (0.05 + t * 0.18))
        }
        (Some(s), _) => Some(to_model(s)),
        (None, _) => None,
    };
    let mut arms = [(Bone { pos: Vec3::ZERO, rot: Quat::IDENTITY }, Bone { pos: Vec3::ZERO, rot: Quat::IDENTITY }); 2];
    for (i, side) in [-1.0f32, 1.0].into_iter().enumerate() {
        let shoulder = torso.pos + torso.rot * Vec3::new(side * body::SHOULDER_X, body::SHOULDER_Y - 0.04, 0.0);
        let target = if dead > 0.0 {
            shoulder + Vec3::new(side * 0.25, -0.45, 0.1)
        } else if side > 0.0 {
            grip
        } else {
            support.unwrap_or(shoulder + Vec3::new(-0.1, -0.5, -0.1))
        };
        let pole = Vec3::new(side * 0.8, -1.0, 0.3);
        let elbow = two_bone_ik(shoulder, target, body::UPPER_ARM, body::FOREARM, pole);
        let hand = elbow + (target - elbow).normalize_or(Vec3::NEG_Y) * body::FOREARM;
        let hand_fwd = gun_b.rot * Vec3::NEG_Z;
        arms[i] = (bone(shoulder, bone_rotation(shoulder, elbow, hand_fwd)), bone(elbow, bone_rotation(elbow, hand, hand_fwd)));
    }

    let mag_bone = bone(
        if pose.reloading { support.unwrap_or(mag_world) - gun_b.rot * Vec3::new(0.0, -0.05, 0.0) } else { mag_world },
        gun_b.rot,
    );
    [
        pelvis,
        torso,
        head,
        arms[0].0,
        arms[1].0,
        arms[0].1,
        arms[1].1,
        legs[0].0,
        legs[1].0,
        legs[0].1,
        legs[1].1,
        gun_b,
        mag_bone,
    ]
}

// ------------------------------------------------------------------ viewmodel

/// Animation inputs for the first-person weapon.
#[derive(Default, Clone, Copy)]
pub struct VmAnim {
    pub bob_phase: f32,
    pub bob_amount: f32,
    pub kick: f32,
    /// Hide the detachable part (the translocator's disc while it's thrown).
    pub hide_mag: bool,
    /// 0..1 progress through a reload (0 = not reloading).
    pub reload: f32,
    /// 1 = just switched, 0 = ready.
    pub deploy: f32,
    pub sway: Vec2,
    pub air: f32,
    /// 1 = just swung the knife.
    pub slash: f32,
    /// 1 = just fired the shotgun or railgun (kick and recover).
    pub bolt: f32,
    /// Impact hammer charge, 0..1.
    pub charge: f32,
    /// Time, for the charge rattle.
    pub time: f32,
    /// 0..1 inspect progress.
    pub inspect: f32,
    /// 1 = just landed.
    pub land: f32,
}

/// Where the gun's grip sits in camera space when idle.
fn vm_base(w: WeaponKind) -> Vec3 {
    match w.look() {
        WeaponKind::Hammer => Vec3::new(0.17, -0.22, -0.38),
        WeaponKind::Machinegun => Vec3::new(0.16, -0.21, -0.42),
        WeaponKind::Shotgun => Vec3::new(0.15, -0.2, -0.4),
        WeaponKind::Flak => Vec3::new(0.17, -0.25, -0.42),
        WeaponKind::Railgun => Vec3::new(0.16, -0.21, -0.4),
        WeaponKind::Rocket => Vec3::new(0.17, -0.24, -0.4),
        WeaponKind::Grenade => Vec3::new(0.17, -0.24, -0.5),
        WeaponKind::Shock => Vec3::new(0.16, -0.21, -0.42),
        WeaponKind::Lightning => Vec3::new(0.15, -0.19, -0.4),
        WeaponKind::Translocator => Vec3::new(0.15, -0.18, -0.36),
    }
}

/// First-person arm segment lengths (match models::fp_arm).
const FP_UPPER: f32 = 0.38;
const FP_FORE: f32 = 0.4;

struct Viewmodel {
    gun: Entity,
    mag: Entity,
    upper: [Entity; 2],
    fore: [Entity; 2],
    outfit: Option<Outfit>,
}

// ------------------------------------------------------------------ effects

struct Effect {
    entity: Entity,
    ttl: f32,
    kind: EffectKind,
}

enum EffectKind {
    Static,
    FadeLight,
    /// Grows from `from` to `to` scale over its lifetime.
    Puff { age: f32, life: f32, from: f32, to: f32, vel: Vec3 },
    Shell { vel: Vec3, spin: Vec3 },
    /// A beam that thins out over its lifetime.
    Beam { age: f32, life: f32, width: f32 },
}

pub struct Visuals {
    pub meshes: Meshes,
    textures: HashMap<String, TextureHandle>,
    mats: ModelMaterials,
    characters: HashMap<Outfit, CharacterHandles>,
    weapons: HashMap<WeaponKind, WeaponHandles>,
    shell_mesh: MeshHandle,
    players: HashMap<u8, PlayerModel>,
    vm: Viewmodel,
    effects: Vec<Effect>,
    impacts: std::collections::VecDeque<Entity>,
    rng: u32,
    projectiles: HashMap<u16, (Entity, ProjectileKind)>,
    displays: HashMap<u32, (Entity, Option<Entity>)>,
    /// Built-in textures a mod replaced (restored when leaving the server).
    overridden: Vec<String>,
}

impl Visuals {
    pub fn new(ctx: &mut Context) -> Self {
        let meshes = Meshes {
            cube: ctx.renderer.add_mesh(&Mesh::cube()),
            sphere: ctx.renderer.add_mesh(&Mesh::sphere(16, 10)),
            disc: ctx.renderer.add_mesh(&models::trans_disc()),
        };
        let weapons = weapon_handles(ctx, None);
        let mut textures = HashMap::new();
        for name in super::textures::NAMES {
            let px = super::textures::texture(name);
            let size = super::textures::SIZE as u32;
            if let Some(h) = ctx.renderer.add_texture(&px, size, size) {
                textures.insert(name.to_string(), h);
            }
        }
        let mut body = Material::color(1.0, 1.0, 1.0).with_roughness(0.8);
        let mut gun = Material::color(1.0, 1.0, 1.0).with_roughness(0.45).with_metallic(0.35);
        if let Some(&t) = textures.get("grime") {
            body = body.with_texture(t);
        }
        if let Some(&t) = textures.get("gunmetal") {
            gun = gun.with_texture(t);
        }
        let mats = ModelMaterials { body, gun };
        let mut shell = Mesh::default();
        shell.add_box(Vec3::ZERO, Vec3::new(0.012, 0.012, 0.035), Quat::IDENTITY, srgb(0.85, 0.65, 0.25));
        let shell_mesh = ctx.renderer.add_mesh(&shell);
        let hidden = |ctx: &mut Context, mesh: MeshHandle, mat: Material| {
            let mut r = MeshRenderer::new(mesh, mat).without_shadows();
            r.visible = false;
            ctx.world.spawn((Transform::IDENTITY, r))
        };
        let rifle = weapons[&WeaponKind::Machinegun].body;
        let vm = Viewmodel {
            gun: hidden(ctx, rifle, mats.gun),
            mag: hidden(ctx, rifle, mats.gun),
            upper: [hidden(ctx, meshes.cube, mats.body), hidden(ctx, meshes.cube, mats.body)],
            fore: [hidden(ctx, meshes.cube, mats.body), hidden(ctx, meshes.cube, mats.body)],
            outfit: None,
        };
        Self {
            meshes,
            textures,
            mats,
            characters: HashMap::new(),
            weapons,
            shell_mesh,
            players: HashMap::new(),
            vm,
            effects: Vec::new(),
            impacts: Default::default(),
            rng: 0x2545_F491,
            projectiles: HashMap::new(),
            displays: HashMap::new(),
            overridden: Vec::new(),
        }
    }

    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        self.rng as f32 / u32::MAX as f32
    }

    pub fn load_map(&mut self, ctx: &mut Context, map: &Map) {
        let old: Vec<Entity> = ctx.world.query::<&MapTag>().iter().map(|(e, _)| e).collect();
        for e in old {
            let _ = ctx.world.despawn(e);
        }
        // One mesh per (color, texture) group.
        type Key = ([f32; 3], Option<(String, f32)>, f32);
        let mut groups: Vec<(Key, Mesh)> = Vec::new();
        for b in &map.brushes {
            let mesh = b.brush.mesh();
            let key: Key = (b.color, b.texture.clone(), b.glow);
            let group = match groups.iter_mut().find(|(k, _)| *k == key) {
                Some(g) => g,
                None => {
                    groups.push((key, Mesh::default()));
                    groups.last_mut().unwrap()
                }
            };
            group.1.append(&mesh, Mat4::IDENTITY, Vec4::ONE);
        }
        for ((c, tex, glow), mesh) in groups {
            let handle = ctx.renderer.add_mesh(&mesh);
            let base = Material::color(c[0], c[1], c[2]).with_roughness(0.95).with_emissive(glow);
            let material = match tex.and_then(|(name, tile)| self.textures.get(&name).map(|t| (*t, tile))) {
                Some((t, tile)) => base.with_world_texture(t, tile),
                None => base.with_roughness(0.85).with_grid(0.75, 1.0),
            };
            ctx.world.spawn((Transform::IDENTITY, MeshRenderer::new(handle, material), MapTag));
        }
        let phase_of = |p: Vec3| (p.x * 1.7 + p.z * 3.1).abs() % 10.0;
        for l in &map.lights {
            ctx.world.spawn((
                Transform::from_translation(l.pos),
                PointLight { color: l.color, intensity: l.intensity, range: l.range },
                LightStyle { style: l.style, base: l.intensity, phase: phase_of(l.pos) },
                MapTag,
            ));
        }
        // Torches: an iron holder, a flame and a flickering light.
        let holder = Material::color(0.2, 0.19, 0.18).with_roughness(0.6).with_metallic(0.5);
        let flame_mat = match self.textures.get("flame") {
            Some(&t) => Material::color(1.0, 1.0, 1.0).unlit().with_texture(t),
            None => Material::color(1.0, 0.7, 0.3).unlit(),
        };
        for &(pos, style) in &map.torches {
            let phase = phase_of(pos);
            ctx.world.spawn((
                Transform::from_translation(pos - Vec3::Y * 0.22).with_scale(Vec3::new(0.12, 0.32, 0.12)),
                MeshRenderer::new(self.meshes.cube, holder),
                MapTag,
            ));
            ctx.world.spawn((
                Transform::from_translation(pos - Vec3::Y * 0.02).with_scale(Vec3::new(0.2, 0.06, 0.2)),
                MeshRenderer::new(self.meshes.cube, holder),
                MapTag,
            ));
            let base_scale = Vec3::new(0.16, 0.3, 0.16);
            ctx.world.spawn((
                Transform::from_translation(pos + Vec3::Y * 0.14).with_scale(base_scale),
                MeshRenderer::new(self.meshes.sphere, flame_mat).without_shadows(),
                Flame { style, phase, base_scale },
                MapTag,
            ));
            ctx.world.spawn((
                Transform::from_translation(pos + Vec3::Y * 0.3),
                PointLight { color: Vec3::new(1.0, 0.58, 0.24), intensity: 16.0, range: 10.0 },
                LightStyle { style, base: 16.0, phase },
                MapTag,
            ));
        }
        // Lava: glowing (unlit) textured surfaces.
        for &(lo, hi) in &map.lava {
            let mesh = rust_engine::collision::Brush::cuboid(lo, hi).mesh();
            let handle = ctx.renderer.add_mesh(&mesh);
            let mat = match self.textures.get("lava") {
                Some(&t) => Material::color(1.0, 1.0, 1.0).unlit().with_world_texture(t, 3.0),
                None => Material::color(1.0, 0.45, 0.1).unlit(),
            };
            ctx.world.spawn((Transform::IDENTITY, MeshRenderer::new(handle, mat).without_shadows(), LavaSurface { base_y: 0.0 }, MapTag));
        }
        // Jump pads: a metal base with glowing rings that pulse upward.
        let base_mat = Material::color(0.25, 0.25, 0.27).with_metallic(0.7).with_roughness(0.4);
        let ring = Material::color(0.15, 1.0, 0.3).unlit();
        let disc = ctx.renderer.add_mesh(&Mesh::frustum(16, 1.0, 1.0));
        for (k, pad) in map.pads.iter().enumerate() {
            let center = (pad.min + pad.max) * 0.5;
            let r = ((pad.max.x - pad.min.x).min(pad.max.z - pad.min.z) * 0.5).max(0.3);
            let floor = Vec3::new(center.x, pad.min.y, center.z);
            ctx.world.spawn((Transform::from_translation(floor + Vec3::Y * 0.04).with_scale(Vec3::new(r, 0.08, r)), MeshRenderer::new(disc, base_mat), MapTag));
            for j in 0..3 {
                let scale = Vec3::new(r * 0.85, 0.06, r * 0.85);
                ctx.world.spawn((
                    Transform::from_translation(floor),
                    MeshRenderer::new(disc, ring).without_shadows(),
                    TriggerGlow { pos: floor, scale, phase: j as f32 / 3.0 + k as f32 * 0.37, portal: false },
                    MapTag,
                ));
            }
            ctx.world.spawn((Transform::from_translation(floor + Vec3::Y * 0.5), PointLight { color: Vec3::new(0.3, 1.0, 0.45), intensity: 9.0, range: 5.0 }, MapTag));
        }
        // Teleporters: a shimmering field filling the trigger box.
        let field = Material::color(0.55, 0.35, 1.0).unlit();
        for (k, t) in map.teleports.iter().enumerate().filter(|(_, t)| !t.hidden) {
            let center = (t.min + t.max) * 0.5;
            let size = (t.max - t.min).max(Vec3::splat(0.05));
            for j in 0..2 {
                let scale = size * Vec3::new(0.9, 0.95, 0.9);
                ctx.world.spawn((
                    Transform::from_translation(center).with_scale(scale),
                    MeshRenderer::new(self.meshes.cube, field).without_shadows(),
                    TriggerGlow { pos: center, scale, phase: j as f32 * 0.5 + k as f32 * 0.21, portal: true },
                    MapTag,
                ));
            }
            ctx.world.spawn((Transform::from_translation(center), PointLight { color: Vec3::new(0.6, 0.4, 1.0), intensity: 10.0, range: 6.0 }, MapTag));
        }
        // Old-school lighting; maps can override it (ambient/sunlight/sky/fog).
        let env = &map.env;
        let l = &mut ctx.lighting;
        l.sun_direction = map.sun;
        l.shadow_extent = 35.0;
        l.sun_intensity = env.sunlight.unwrap_or(3.0);
        l.sun_color = Vec3::new(0.85, 0.75, 0.95);
        l.ambient_sky = Vec3::new(0.6, 0.55, 0.62);
        l.ambient_ground = Vec3::new(0.4, 0.3, 0.22);
        l.ambient_intensity = env.ambient.unwrap_or(0.5);
        l.sky_zenith = Vec3::new(0.16, 0.3, 0.6);
        l.sky_horizon = Vec3::new(0.72, 0.64, 0.5);
        let (fog_color, fog_density) = env.fog.unwrap_or(([0.62, 0.56, 0.45], 0.011));
        l.fog_color = Vec3::from(fog_color);
        l.fog_density = fog_density;
        l.sky_texture = env.sky.as_ref().and_then(|s| self.textures.get(s).copied());
        l.sky_scroll = 0.02;
        l.sky_scale = 1.1;
        if l.sky_texture.is_some() {
            l.sky_horizon = Vec3::from(fog_color);
        }
        // Like the classics: no sun shadows in dim, torch-lit maps.
        l.shadows = l.sun_intensity >= 1.5;
        l.soft_shadows = false;
    }

    fn character(&mut self, ctx: &mut Context, outfit: Outfit) -> &CharacterHandles {
        self.characters.entry(outfit).or_insert_with(|| {
            let c = models::character(outfit);
            CharacterHandles {
                pelvis: ctx.renderer.add_mesh(&c.pelvis),
                torso: ctx.renderer.add_mesh(&c.torso),
                head: ctx.renderer.add_mesh(&c.head),
                upper_arm: ctx.renderer.add_mesh(&c.upper_arm),
                forearm: ctx.renderer.add_mesh(&c.forearm),
                thigh: ctx.renderer.add_mesh(&c.thigh),
                shin: ctx.renderer.add_mesh(&c.shin),
            }
        })
    }

    fn model_for(&mut self, ctx: &mut Context, id: u8, outfit: Outfit) {
        if self.players.get(&id).is_some_and(|m| m.outfit != outfit) {
            let m = self.players.remove(&id).unwrap();
            for e in m.parts {
                let _ = ctx.world.despawn(e);
            }
        }
        if self.players.contains_key(&id) {
            return;
        }
        let h = self.character(ctx, outfit);
        let meshes = [h.pelvis, h.torso, h.head, h.upper_arm, h.upper_arm, h.forearm, h.forearm, h.thigh, h.thigh, h.shin, h.shin];
        let rifle = self.weapons[&WeaponKind::Machinegun].body;
        let mut parts = [Entity::DANGLING; PARTS];
        for (i, mesh) in meshes.into_iter().enumerate() {
            parts[i] = ctx.world.spawn((Transform::IDENTITY, MeshRenderer::new(mesh, self.mats.body)));
        }
        parts[P_GUN] = ctx.world.spawn((Transform::IDENTITY, MeshRenderer::new(rifle, self.mats.gun)));
        parts[P_MAG] = ctx.world.spawn((Transform::IDENTITY, MeshRenderer::new(rifle, self.mats.gun)));
        self.players.insert(
            id,
            PlayerModel {
                parts,
                outfit,
                walk_phase: 0.0,
                smooth_vel: Vec3::ZERO,
                lean: 0.0,
                kick: 0.0,
                reload_t: 0.0,
                switch_t: 0.0,
                last_weapon: WeaponKind::Machinegun,
                land_t: 0.0,
                was_on_ground: true,
                breathe: id as f32,
                dead_for: None,
                death_pos: Vec3::ZERO,
                death_yaw: 0.0,
                death_dir: Vec3::Z,
            },
        );
    }

    /// A remote player fired: kick their gun and eject a shell.
    pub fn on_remote_shot(&mut self, ctx: &mut Context, id: u8, pose: &PlayerPose) {
        if let Some(m) = self.players.get_mut(&id) {
            m.kick = 1.0;
        }
        if matches!(pose.weapon.look(), WeaponKind::Machinegun | WeaponKind::Shotgun) {
            if let Some((pos, rot)) = self.remote_gun(id, pose) {
                let w = &self.weapons[&pose.weapon].model;
                let at = pos + rot * w.eject;
                let out = rot * Vec3::new(1.0, 0.6, 0.2);
                self.spawn_shell(ctx, at, out * 2.5);
            }
        }
    }

    /// Remember which way a player will fall (away from their killer).
    pub fn on_death(&mut self, id: u8, from: Vec3, victim_pos: Vec3) {
        if let Some(m) = self.players.get_mut(&id) {
            let d = victim_pos - from;
            m.death_dir = Vec3::new(d.x, 0.0, d.z).normalize_or(Vec3::Z);
        }
    }

    /// Animate and place a remote player's model.
    pub fn update_player(&mut self, ctx: &mut Context, id: u8, outfit: Outfit, pose: PlayerPose, dt: f32) {
        self.model_for(ctx, id, outfit);
        let gun_body = self.weapons[&pose.weapon].body;
        let gun_mag = self.weapons[&pose.weapon].mag;
        let m = self.players.get_mut(&id).unwrap();
        m.smooth_vel += (pose.vel - m.smooth_vel) * (dt * 10.0).min(1.0);
        let speed = Vec2::new(m.smooth_vel.x, m.smooth_vel.z).length();
        if pose.on_ground {
            m.walk_phase += speed.min(8.0) * dt * 2.4;
        }
        let local = Quat::from_rotation_y(pose.yaw) * m.smooth_vel;
        let target_lean = (-local.x / 6.35).clamp(-1.0, 1.0) * 0.12;
        m.lean += (target_lean - m.lean) * (dt * 6.0).min(1.0);
        m.kick *= (-dt * 12.0).exp();
        m.breathe += dt * 1.7;
        m.reload_t = if pose.reloading { m.reload_t + dt * 0.45 } else { 0.0 };
        if pose.weapon != m.last_weapon {
            m.switch_t = 0.35;
            m.last_weapon = pose.weapon;
        }
        m.switch_t = (m.switch_t - dt).max(0.0);
        if pose.on_ground && !m.was_on_ground {
            m.land_t = 1.0;
        }
        m.was_on_ground = pose.on_ground;
        m.land_t *= (-dt * 8.0).exp();

        let (pos, yaw, tilt_rot, visible, dead) = if pose.alive {
            m.dead_for = None;
            (pose.pos, pose.yaw, Quat::IDENTITY, pose.visible, 0.0)
        } else {
            let t = match m.dead_for {
                Some(t) => t + dt,
                None => {
                    m.death_pos = pose.pos;
                    m.death_yaw = pose.yaw;
                    0.0
                }
            };
            m.dead_for = Some(t);
            let fall = ((t - 0.1) / 0.45).clamp(0.0, 1.0);
            let angle = fall * fall * 1.45;
            let axis = Vec3::Y.cross(m.death_dir).normalize_or(Vec3::X);
            (m.death_pos, m.death_yaw, Quat::from_axis_angle(axis, angle), pose.visible && t < 4.0, t + 0.001)
        };
        let gun = &self.weapons[&pose.weapon].model;
        let bones = rig(&pose, m, gun, dead);
        let root_rot = tilt_rot * Quat::from_rotation_y(-yaw);
        let parts = m.parts;
        for i in 0..PARTS {
            let b = bones[i];
            let t = Transform::from_translation(pos + root_rot * b.pos).with_rotation(root_rot * b.rot);
            if let Ok((tr, r)) = ctx.world.query_one_mut::<(&mut Transform, &mut MeshRenderer)>(parts[i]) {
                *tr = t;
                r.visible = visible;
                if i == P_GUN {
                    r.mesh = gun_body;
                } else if i == P_MAG {
                    match gun_mag {
                        Some(h) => r.mesh = h,
                        None => r.visible = false,
                    }
                }
            }
        }
    }

    fn remote_gun(&self, id: u8, pose: &PlayerPose) -> Option<(Vec3, Quat)> {
        let m = self.players.get(&id)?;
        let gun = &self.weapons[&pose.weapon].model;
        let bones = rig(pose, m, gun, 0.0);
        let root = Quat::from_rotation_y(-pose.yaw);
        Some((pose.pos + root * bones[P_GUN].pos, root * bones[P_GUN].rot))
    }

    /// Muzzle of a remote player's gun (for tracers and flashes).
    pub fn remote_muzzle(&self, id: u8, pose: &PlayerPose) -> Vec3 {
        match self.remote_gun(id, pose) {
            Some((pos, rot)) => pos + rot * self.weapons[&pose.weapon].model.muzzle,
            None => pose.pos + Vec3::Y * 1.4,
        }
    }

    pub fn remove_missing_players(&mut self, ctx: &mut Context, present: &[u8]) {
        let gone: Vec<u8> = self.players.keys().copied().filter(|id| !present.contains(id)).collect();
        for id in gone {
            if let Some(m) = self.players.remove(&id) {
                for e in m.parts {
                    let _ = ctx.world.despawn(e);
                }
            }
        }
    }

    /// Remove all player models and effects (on disconnect).
    pub fn clear(&mut self, ctx: &mut Context) {
        self.remove_missing_players(ctx, &[]);
        for e in self.effects.drain(..) {
            let _ = ctx.world.despawn(e.entity);
        }
        for e in self.impacts.drain(..) {
            let _ = ctx.world.despawn(e);
        }
        for (_, (e, _)) in self.projectiles.drain() {
            let _ = ctx.world.despawn(e);
        }
        for e in [self.vm.gun, self.vm.mag, self.vm.upper[0], self.vm.upper[1], self.vm.fore[0], self.vm.fore[1]] {
            if let Ok(r) = ctx.world.query_one_mut::<&mut MeshRenderer>(e) {
                r.visible = false;
            }
        }
    }

    // ------------------------------------------------------------ viewmodel

    /// Camera-space transform of the first-person gun for the given animation.
    fn vm_gun(w: WeaponKind, a: &VmAnim) -> (Vec3, Quat) {
        use std::f32::consts::PI;
        let bob = Vec3::new(a.bob_phase.sin() * 0.008, -a.bob_phase.sin().abs() * 0.01, 0.0) * a.bob_amount;
        let reload = (a.reload * PI).sin();
        let inspect = (a.inspect * PI).sin();
        let slash = (a.slash * PI).sin();
        let bolt = (a.bolt * PI).sin();
        let mut pos = vm_base(w) + bob;
        pos += Vec3::new(-a.sway.x * 0.02, a.sway.y * 0.02 + 0.015 * a.air - 0.04 * a.land, 0.055 * a.kick);
        pos.y -= 0.04 * reload + 0.28 * a.deploy;
        pos.x -= 0.05 * reload;
        pos += Vec3::new(-0.08, 0.06, -0.2) * inspect;
        // Hammer: pull back and rattle while charging, punch forward on release.
        let rattle = (a.time * 70.0).sin() * 0.004 * a.charge;
        pos += Vec3::new(rattle, -0.02 * a.charge + rattle, 0.09 * a.charge);
        pos += Vec3::new(-0.02, 0.02, -0.2) * slash;
        let rot = Quat::from_rotation_y(-0.03 + 0.65 * inspect)
            * Quat::from_rotation_x(0.12 * a.kick + 0.15 * reload + 0.25 * bolt - 0.6 * a.deploy + 0.08 * a.charge)
            * Quat::from_rotation_z(0.45 * reload + 0.5 * inspect + 0.15 * bolt);
        (pos, rot)
    }

    /// Muzzle position in camera space (without animation).
    pub fn muzzle_offset(&self, w: WeaponKind) -> Vec3 {
        let (pos, rot) = Self::vm_gun(w, &VmAnim::default());
        pos + rot * self.weapons[&w].model.muzzle
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_viewmodel(&mut self, ctx: &mut Context, eye: Vec3, cam: Quat, weapon: WeaponKind, outfit: Outfit, visible: bool, a: &VmAnim) {
        if self.vm.outfit != Some(outfit) {
            let (upper, fore) = models::fp_arm(outfit);
            let (hu, hf) = (ctx.renderer.add_mesh(&upper), ctx.renderer.add_mesh(&fore));
            for (e, h) in [(self.vm.upper[0], hu), (self.vm.upper[1], hu), (self.vm.fore[0], hf), (self.vm.fore[1], hf)] {
                if let Ok(r) = ctx.world.query_one_mut::<&mut MeshRenderer>(e) {
                    r.mesh = h;
                }
            }
            self.vm.outfit = Some(outfit);
        }
        let w = &self.weapons[&weapon];
        let (gpos, grot) = Self::vm_gun(weapon, a);
        let to_cam = |p: Vec3| gpos + grot * p;
        // Magazine drops out and comes back during the reload.
        let mag_drop = if a.reload > 0.0 { ((a.reload - 0.15) / 0.3).clamp(0.0, 1.0) * (1.0 - ((a.reload - 0.6) / 0.25).clamp(0.0, 1.0)) } else { 0.0 };
        let mag_local = w.model.mag_pos - Vec3::Y * (mag_drop * 0.25);
        let grip = to_cam(Vec3::new(0.0, -0.045, 0.0));
        let support = match w.model.support {
            Some(_) if a.reload > 0.0 => Some(to_cam(mag_local - Vec3::Y * 0.06)),
            Some(s) => Some(to_cam(s)),
            None => None,
        };
        let world = |p: Vec3| eye + cam * p;
        let set = |ctx: &mut Context, e: Entity, pos: Vec3, rot: Quat, mesh: Option<MeshHandle>, vis: bool| {
            if let Ok((tr, r)) = ctx.world.query_one_mut::<(&mut Transform, &mut MeshRenderer)>(e) {
                *tr = Transform::from_translation(world(pos)).with_rotation(cam * rot);
                r.visible = vis;
                if let Some(m) = mesh {
                    r.mesh = m;
                }
            }
        };
        set(ctx, self.vm.gun, gpos, grot, Some(w.body), visible);
        set(ctx, self.vm.mag, to_cam(mag_local), grot, w.mag, visible && w.mag.is_some() && !a.hide_mag);
        let fwd = grot * Vec3::NEG_Z;
        for (i, side) in [-1.0f32, 1.0].into_iter().enumerate() {
            let shoulder = if side > 0.0 { Vec3::new(0.26, -0.44, -0.04) } else { Vec3::new(-0.1, -0.44, -0.2) };
            let target = if side > 0.0 { Some(grip) } else { support };
            let (Some(target), true) = (target, visible) else {
                set(ctx, self.vm.upper[i], Vec3::ZERO, Quat::IDENTITY, None, false);
                set(ctx, self.vm.fore[i], Vec3::ZERO, Quat::IDENTITY, None, false);
                continue;
            };
            let elbow = two_bone_ik(shoulder, target, FP_UPPER, FP_FORE, Vec3::new(side, -1.0, 0.2));
            let hand = elbow + (target - elbow).normalize_or(Vec3::NEG_Y) * FP_FORE;
            set(ctx, self.vm.upper[i], shoulder, bone_rotation(shoulder, elbow, fwd), None, true);
            set(ctx, self.vm.fore[i], elbow, bone_rotation(elbow, hand, fwd), None, true);
        }
    }

    /// Shell ejected by the local player's gun.
    pub fn local_shell(&mut self, ctx: &mut Context, eye: Vec3, cam: Quat, weapon: WeaponKind) {
        if !matches!(weapon.look(), WeaponKind::Machinegun | WeaponKind::Shotgun) {
            return;
        }
        let (gpos, grot) = Self::vm_gun(weapon, &VmAnim::default());
        let at = eye + cam * (gpos + grot * self.weapons[&weapon].model.eject);
        let vel = cam * Vec3::new(1.4 + self.rand(), 1.2 + self.rand() * 0.6, 0.3);
        self.spawn_shell(ctx, at, vel);
    }

    // -------------------------------------------------------------- effects

    fn spawn_effect(&mut self, ctx: &mut Context, bundle: impl rust_engine::hecs::DynamicBundle, ttl: f32, kind: EffectKind) {
        let entity = ctx.world.spawn(bundle);
        self.effects.push(Effect { entity, ttl, kind });
    }

    fn spawn_shell(&mut self, ctx: &mut Context, at: Vec3, vel: Vec3) {
        if self.effects.iter().filter(|e| matches!(e.kind, EffectKind::Shell { .. })).count() > 40 {
            return;
        }
        let spin = Vec3::new(self.rand() * 20.0, self.rand() * 30.0, 10.0);
        let r = MeshRenderer::new(self.shell_mesh, Material::color(1.0, 1.0, 1.0).with_metallic(0.8).with_roughness(0.3)).without_shadows();
        self.spawn_effect(ctx, (Transform::from_translation(at), r), 1.6, EffectKind::Shell { vel, spin });
    }

    /// Show projectiles (id, kind, position, velocity, owner color); remove vanished ones.
    pub fn update_projectiles(&mut self, ctx: &mut Context, list: &[(u16, ProjectileKind, Vec3, Vec3, [f32; 3])], time: f32, cam: Vec3) {
        let present: Vec<u16> = list.iter().map(|p| p.0).collect();
        let gone: Vec<u16> = self.projectiles.keys().copied().filter(|id| !present.contains(id)).collect();
        for id in gone {
            if let Some((e, _)) = self.projectiles.remove(&id) {
                let _ = ctx.world.despawn(e);
            }
        }
        for &(id, kind, pos, vel, color) in list {
            let (mesh, material, light) = match kind {
                ProjectileKind::Rocket => (
                    self.meshes.cube,
                    Material::color(0.35, 0.38, 0.25).with_roughness(0.5),
                    Some(PointLight { color: Vec3::new(1.0, 0.6, 0.25), intensity: 6.0, range: 5.0 }),
                ),
                ProjectileKind::Grenade => (self.meshes.sphere, Material::color(0.25, 0.3, 0.2).with_roughness(0.4), None),
                ProjectileKind::ShockBall => (
                    self.meshes.sphere,
                    Material::color(0.8, 0.5, 1.0).unlit(),
                    Some(PointLight { color: Vec3::new(0.7, 0.4, 1.0), intensity: 10.0, range: 7.0 }),
                ),
                ProjectileKind::TransDisc => (
                    self.meshes.disc,
                    Material::color(color[0] * 0.6 + 0.4, color[1] * 0.6 + 0.4, color[2] * 0.6 + 0.4).with_emissive(0.5).with_metallic(0.4),
                    Some(PointLight { color: Vec3::from(color), intensity: 5.0, range: 4.0 }),
                ),
                // Lots of these fly at once: glowing, but no light of their own.
                ProjectileKind::FlakChunk => (self.meshes.cube, Material::color(1.0, 0.62, 0.2).unlit(), None),
                ProjectileKind::FlakShell => (
                    self.meshes.sphere,
                    Material::color(0.45, 0.33, 0.2).with_emissive(0.3),
                    Some(PointLight { color: Vec3::new(1.0, 0.55, 0.2), intensity: 5.0, range: 4.0 }),
                ),
            };
            let entity = self.projectiles.entry(id).or_insert_with(|| {
                let e = ctx.world.spawn((Transform::from_translation(pos), MeshRenderer::new(mesh, material).without_shadows()));
                if let Some(l) = light {
                    let _ = ctx.world.insert_one(e, l);
                }
                (e, kind)
            }).0;
            let dir = vel.normalize_or(Vec3::NEG_Z);
            let t = match kind {
                ProjectileKind::Rocket => Transform::from_translation(pos)
                    .with_rotation(Quat::from_rotation_arc(Vec3::NEG_Z, dir))
                    .with_scale(Vec3::new(0.09, 0.09, 0.34)),
                ProjectileKind::Grenade => Transform::from_translation(pos)
                    .with_rotation(Quat::from_rotation_x(time * 9.0))
                    .with_uniform_scale(0.22),
                ProjectileKind::ShockBall => Transform::from_translation(pos).with_uniform_scale(0.42 + (time * 30.0).sin() * 0.04),
                // Spins fast in flight, slowly once it lands.
                ProjectileKind::TransDisc => Transform::from_translation(pos + Vec3::Y * 0.03)
                    .with_rotation(Quat::from_rotation_y(time * if vel.length() > 0.5 { 18.0 } else { 2.0 }))
                    .with_uniform_scale(1.2),
                ProjectileKind::FlakChunk => Transform::from_translation(pos)
                    .with_rotation(Quat::from_rotation_arc(Vec3::NEG_Z, dir) * Quat::from_rotation_z(id as f32))
                    .with_scale(Vec3::new(0.05, 0.05, 0.05 + vel.length() * 0.006)),
                ProjectileKind::FlakShell => Transform::from_translation(pos)
                    .with_rotation(Quat::from_rotation_x(time * 7.0))
                    .with_uniform_scale(0.2),
            };
            if let Ok(tr) = ctx.world.query_one_mut::<&mut Transform>(entity) {
                *tr = t;
            }
            if kind == ProjectileKind::TransDisc {
                if let Ok(l) = ctx.world.query_one_mut::<&mut PointLight>(entity) {
                    l.intensity = if (time * 4.0).fract() < 0.5 { 4.0 } else { 0.5 };
                }
            }
            // Translocator disc: a short glowing trail in its color while flying.
            if kind == ProjectileKind::TransDisc && vel.length() > 2.0 && self.effects.len() < 500 {
                let glow = Material { base_color: Vec4::new(color[0] * 0.5 + 0.5, color[1] * 0.5 + 0.5, color[2] * 0.5 + 0.5, 1.0), ..Default::default() }.unlit();
                self.spawn_effect(
                    ctx,
                    (Transform::from_translation(pos).with_uniform_scale(0.05), MeshRenderer::new(self.meshes.sphere, glow).without_shadows()),
                    0.25,
                    EffectKind::Puff { age: 0.0, life: 0.25, from: 0.06, to: 0.0, vel: Vec3::ZERO },
                );
            }
            // Rocket and flak shell smoke trail.
            if matches!(kind, ProjectileKind::Rocket | ProjectileKind::FlakShell) && self.effects.len() < 400 && pos.distance(cam) > 2.0 {
                let smoke = Material::color(0.55, 0.52, 0.5).with_roughness(1.0);
                let life = 0.6;
                self.spawn_effect(
                    ctx,
                    (Transform::from_translation(pos - dir * 0.2).with_uniform_scale(0.06), MeshRenderer::new(self.meshes.sphere, smoke).without_shadows()),
                    life,
                    EffectKind::Puff { age: 0.0, life, from: 0.08, to: 0.3, vel: Vec3::Y * 0.3 },
                );
            }
        }
    }

    /// Show a weapon model (with its magazine) at a transform; `slot` keys the
    /// display so it can be moved each frame (weapon racks, pickups, showcase).
    pub fn display_weapon(&mut self, ctx: &mut Context, slot: u32, kind: WeaponKind, at: Transform, visible: bool) {
        let w = &self.weapons[&kind];
        let (body, mag, mag_pos) = (w.body, w.mag, w.model.mag_pos);
        let gun = self.mats.gun;
        let (e, m) = *self.displays.entry(slot).or_insert_with(|| {
            let e = ctx.world.spawn((Transform::IDENTITY, MeshRenderer::new(body, gun)));
            let m = ctx.world.spawn((Transform::IDENTITY, MeshRenderer::new(body, gun)));
            (e, Some(m))
        });
        if let Ok((t, r)) = ctx.world.query_one_mut::<(&mut Transform, &mut MeshRenderer)>(e) {
            *t = at;
            r.mesh = body;
            r.visible = visible;
        }
        if let Some(m) = m {
            if let Ok((t, r)) = ctx.world.query_one_mut::<(&mut Transform, &mut MeshRenderer)>(m) {
                *t = Transform::from_translation(at.translation + at.rotation * (mag_pos * at.scale)).with_rotation(at.rotation).with_scale(at.scale);
                r.visible = visible && mag.is_some();
                if let Some(h) = mag {
                    r.mesh = h;
                }
            }
        }
    }

    /// Use a server's mod content (or `None` for vanilla): textures, and
    /// weapon models for the current weapon table. Reload the map afterwards
    /// so new texture names resolve.
    pub fn apply_content(&mut self, ctx: &mut Context, content: Option<&ModContent>) {
        // Back to the built-in images first.
        for name in std::mem::take(&mut self.overridden) {
            if let Some(&h) = self.textures.get(&name) {
                let px = super::textures::texture(&name);
                let size = super::textures::SIZE as u32;
                ctx.renderer.replace_texture(h, &px, size, size);
            }
        }
        if let Some(c) = content {
            for (name, rgba, w, h) in c.textures() {
                if let Some(&handle) = self.textures.get(&name) {
                    ctx.renderer.replace_texture(handle, &rgba, w, h);
                    if super::textures::NAMES.contains(&name.as_str()) {
                        self.overridden.push(name);
                    }
                } else if let Some(handle) = ctx.renderer.add_texture(&rgba, w, h) {
                    self.textures.insert(name, handle);
                } else {
                    log::warn!("no room for mod texture {name}");
                }
            }
        }
        self.weapons = weapon_handles(ctx, content);
    }

    /// Map pickups: floating spinning weapons, health crates, mega health orb.
    pub fn display_item(&mut self, ctx: &mut Context, slot: u32, kind: crate::shared::map::ItemKind, pos: Vec3, visible: bool, time: f32) {
        use crate::shared::map::ItemKind;
        let bob = (time * 2.0 + slot as f32).sin() * 0.08;
        let spin = Quat::from_rotation_y(time * 1.5 + slot as f32);
        match kind {
            ItemKind::Weapon(w) => {
                let at = Transform::from_translation(pos + Vec3::Y * (0.7 + bob)).with_rotation(spin).with_uniform_scale(1.3);
                self.display_weapon(ctx, 1000 + slot, w, at, visible);
            }
            ItemKind::Armor | ItemKind::HeavyArmor => {
                let key = 2000 + slot;
                let heavy = kind == ItemKind::HeavyArmor;
                if let std::collections::hash_map::Entry::Vacant(slot) = self.displays.entry(key) {
                    // A little armored vest: chest plate, shoulder pads, glowing trim.
                    let (plate, trim) = if heavy { (srgb(0.6, 0.12, 0.08), srgb(1.0, 0.45, 0.2)) } else { (srgb(0.62, 0.52, 0.18), srgb(1.0, 0.85, 0.35)) };
                    let mut m = Mesh::default();
                    m.append(&Mesh::tapered_box(Vec3::new(0.32, 0.38, 0.16), Vec2::new(0.4, 0.2), Vec2::ZERO), Mat4::IDENTITY, plate);
                    for x in [-0.2, 0.2] {
                        m.append(&Mesh::beveled_box(Vec3::new(0.14, 0.08, 0.2), 0.02), Mat4::from_translation(Vec3::new(x, 0.17, 0.0)), plate);
                    }
                    m.add_box(Vec3::new(0.0, 0.05, -0.085), Vec3::new(0.2, 0.04, 0.01), Quat::IDENTITY, trim);
                    m.add_box(Vec3::new(0.0, -0.06, -0.085), Vec3::new(0.16, 0.04, 0.01), Quat::IDENTITY, trim);
                    let h = ctx.renderer.add_mesh(&m);
                    let light = if heavy { Vec3::new(1.0, 0.4, 0.2) } else { Vec3::new(1.0, 0.85, 0.4) };
                    let e = ctx.world.spawn((
                        Transform::IDENTITY,
                        MeshRenderer::new(h, Material::color(1.0, 1.0, 1.0).with_metallic(0.6).with_roughness(0.35)),
                        PointLight { color: light, intensity: 4.0, range: 3.5 },
                    ));
                    slot.insert((e, None));
                }
                let (e, _) = self.displays[&key];
                let scale = if heavy { 1.3 } else { 1.0 };
                if let Ok((t, r)) = ctx.world.query_one_mut::<(&mut Transform, &mut MeshRenderer)>(e) {
                    *t = Transform::from_translation(pos + Vec3::Y * (0.6 + bob)).with_rotation(spin).with_uniform_scale(scale);
                    r.visible = visible;
                }
                if let Ok(l) = ctx.world.query_one_mut::<&mut PointLight>(e) {
                    l.intensity = if visible { 4.0 } else { 0.0 };
                }
            }
            ItemKind::Health | ItemKind::Mega => {
                let key = 2000 + slot;
                if !self.displays.contains_key(&key) {
                    let e = if kind == ItemKind::Health {
                        let mut m = Mesh::default();
                        m.append(&Mesh::beveled_box(Vec3::splat(0.4), 0.04), Mat4::IDENTITY, srgb(0.9, 0.9, 0.88));
                        for (s, r) in [(Vec3::new(0.3, 0.1, 0.42), 0.0), (Vec3::new(0.1, 0.3, 0.42), 0.0)] {
                            let _ = r;
                            m.add_box(Vec3::ZERO, s, Quat::IDENTITY, srgb(0.8, 0.1, 0.08));
                            m.add_box(Vec3::ZERO, Vec3::new(s.z, s.y, s.x), Quat::IDENTITY, srgb(0.8, 0.1, 0.08));
                        }
                        let h = ctx.renderer.add_mesh(&m);
                        ctx.world.spawn((Transform::IDENTITY, MeshRenderer::new(h, Material::color(1.0, 1.0, 1.0).with_roughness(0.6))))
                    } else {
                        ctx.world.spawn((
                            Transform::IDENTITY,
                            MeshRenderer::new(self.meshes.sphere, Material::color(0.25, 0.45, 1.0).with_emissive(0.45)),
                            PointLight { color: Vec3::new(0.4, 0.6, 1.0), intensity: 8.0, range: 5.0 },
                        ))
                    };
                    self.displays.insert(key, (e, None));
                }
                let (e, _) = self.displays[&key];
                let scale = if kind == ItemKind::Mega { 0.55 + (time * 4.0).sin() * 0.05 } else { 1.0 };
                if let Ok((t, r)) = ctx.world.query_one_mut::<(&mut Transform, &mut MeshRenderer)>(e) {
                    *t = Transform::from_translation(pos + Vec3::Y * (0.5 + bob)).with_rotation(spin).with_uniform_scale(scale);
                    r.visible = visible;
                }
                if let Ok(l) = ctx.world.query_one_mut::<&mut PointLight>(e) {
                    l.intensity = if visible { 8.0 } else { 0.0 };
                }
            }
        }
    }

    /// Fireball, smoke and a light flash. The shock combo is a purple blast.
    pub fn explosion(&mut self, ctx: &mut Context, pos: Vec3, radius: f32, combo: bool, ground: Option<(Vec3, Vec3)>) {
        // Scorch mark on the surface it went off against.
        if let Some((at, normal)) = ground {
            let mark = Material::color(0.03, 0.025, 0.02).with_roughness(1.0);
            let rot = Quat::from_rotation_arc(Vec3::Z, normal.normalize_or(Vec3::Y)) * Quat::from_rotation_z(self.rand() * 3.0);
            let size = radius * 0.45;
            let e = ctx.world.spawn((
                Transform::from_translation(at + normal * 0.005).with_rotation(rot).with_scale(Vec3::new(size, size * 0.8, 0.006)),
                MeshRenderer::new(self.meshes.cube, mark).without_shadows(),
            ));
            self.push_decal(ctx, e);
        }
        // Hot sparks and stone debris thrown out, bouncing off the level.
        let hot = Material { base_color: if combo { Vec4::new(0.85, 0.6, 1.0, 1.0) } else { Vec4::new(1.0, 0.8, 0.35, 1.0) }, ..Default::default() }.unlit();
        let rock = Material::color(0.18, 0.15, 0.12).with_roughness(1.0);
        for k in 0..14 {
            let dir = Vec3::new(self.rand() - 0.5, self.rand() * 0.9 + 0.1, self.rand() - 0.5).normalize_or(Vec3::Y);
            let spark = k < 8;
            let speed = if spark { 7.0 + self.rand() * 6.0 } else { 3.0 + self.rand() * 3.0 };
            let size = if spark { 0.03 } else { 0.05 + self.rand() * 0.05 };
            let spin = Vec3::new(self.rand() * 20.0, self.rand() * 20.0, 5.0);
            let r = MeshRenderer::new(if spark { self.meshes.sphere } else { self.meshes.cube }, if spark { hot } else { rock }).without_shadows();
            let life = if spark { 0.35 + self.rand() * 0.3 } else { 1.2 + self.rand() * 0.6 };
            self.spawn_effect(ctx, (Transform::from_translation(pos + dir * 0.2).with_uniform_scale(size), r), life, EffectKind::Shell { vel: dir * speed, spin });
        }
        let (core, light) = if combo {
            (Vec4::new(0.8, 0.5, 1.0, 1.0), Vec3::new(0.7, 0.4, 1.0))
        } else {
            (Vec4::new(1.0, 0.62, 0.2, 1.0), Vec3::new(1.0, 0.55, 0.2))
        };
        let fire = Material { base_color: core, ..Default::default() }.unlit();
        self.spawn_effect(
            ctx,
            (
                Transform::from_translation(pos).with_uniform_scale(0.3),
                MeshRenderer::new(self.meshes.sphere, fire).without_shadows(),
                PointLight { color: light, intensity: 40.0, range: radius * 4.0 },
            ),
            0.35,
            EffectKind::Puff { age: 0.0, life: 0.35, from: 0.4, to: radius * 0.7, vel: Vec3::ZERO },
        );
        for _ in 0..6 {
            let jitter = Vec3::new(self.rand() - 0.5, self.rand() * 0.8, self.rand() - 0.5);
            let smoke = Material::color(0.3, 0.28, 0.26).with_roughness(1.0);
            let life = 0.7 + self.rand() * 0.5;
            self.spawn_effect(
                ctx,
                (Transform::from_translation(pos).with_uniform_scale(0.2), MeshRenderer::new(self.meshes.sphere, smoke).without_shadows()),
                life,
                EffectKind::Puff { age: 0.0, life, from: 0.3, to: radius * 0.4, vel: jitter * 2.5 },
            );
        }
    }

    /// Weapon beams: thick fading shock beam, or jagged lightning.
    pub fn beam(&mut self, ctx: &mut Context, from: Vec3, to: Vec3, style: Beam) {
        let d = to - from;
        let len = d.length();
        if len < 0.2 {
            return;
        }
        if style == Beam::Lightning {
            let mat = Material { base_color: Vec4::new(0.7, 0.9, 1.0, 1.0), ..Default::default() }.unlit();
            let segments = ((len / 1.5) as usize).clamp(3, 16);
            let side = d.cross(Vec3::Y).normalize_or(Vec3::X);
            let up = side.cross(d / len);
            let mut prev = from;
            for k in 1..=segments {
                let f = k as f32 / segments as f32;
                let jitter = if k == segments { Vec3::ZERO } else { (side * (self.rand() - 0.5) + up * (self.rand() - 0.5)) * 0.35 };
                let next = from + d * f + jitter;
                let seg = next - prev;
                let sl = seg.length().max(0.01);
                let t = Transform::from_translation(prev + seg * 0.5)
                    .with_rotation(Quat::from_rotation_arc(Vec3::NEG_Z, seg / sl))
                    .with_scale(Vec3::new(0.06, 0.06, sl));
                self.spawn_effect(ctx, (t, MeshRenderer::new(self.meshes.cube, mat).without_shadows()), 0.05, EffectKind::Static);
                prev = next;
            }
            return;
        }
        if style == Beam::Rail {
            self.rail(ctx, from, to);
            return;
        }
        let mat = Material { base_color: Vec4::new(0.75, 0.45, 1.0, 1.0), ..Default::default() }.unlit();
        self.thick_beam(ctx, from, to, 0.07, mat, 0.3, Some(PointLight { color: Vec3::new(0.6, 0.35, 1.0), intensity: 6.0, range: 4.0 }));
    }

    /// A fading beam built from segments that widen with distance from the
    /// camera, so it never gets thinner than about a pixel (thin geometry
    /// drops out entirely under the retro pixel filter).
    #[allow(clippy::too_many_arguments)]
    fn thick_beam(&mut self, ctx: &mut Context, from: Vec3, to: Vec3, width: f32, mat: Material, life: f32, light: Option<PointLight>) {
        let d = to - from;
        let len = d.length();
        if len < 0.05 {
            return;
        }
        let dir = d / len;
        let rot = Quat::from_rotation_arc(Vec3::NEG_Z, dir);
        let cam = ctx.camera.position;
        let segments = ((len / 2.0).ceil() as usize).clamp(1, 64);
        let seg_len = len / segments as f32;
        for k in 0..segments {
            let mid = from + dir * (seg_len * (k as f32 + 0.5));
            let w = width.max(mid.distance(cam) * 0.006);
            let t = Transform::from_translation(mid).with_rotation(rot).with_scale(Vec3::new(w, w, seg_len * 1.02));
            let r = MeshRenderer::new(self.meshes.cube, mat).without_shadows();
            let kind = EffectKind::Beam { age: 0.0, life, width: w };
            match (k, light) {
                (0, Some(l)) => self.spawn_effect(ctx, (t, r, l), life, kind),
                _ => self.spawn_effect(ctx, (t, r), life, kind),
            }
        }
    }

    /// Railgun: a bright core with a slowly dissolving spiral around it.
    fn rail(&mut self, ctx: &mut Context, from: Vec3, to: Vec3) {
        let d = to - from;
        let len = d.length();
        let dir = d / len;
        let core = Material { base_color: Vec4::new(0.85, 1.0, 0.9, 1.0), ..Default::default() }.unlit();
        self.thick_beam(ctx, from, to, 0.035, core, 0.6, Some(PointLight { color: Vec3::new(0.4, 1.0, 0.5), intensity: 8.0, range: 5.0 }));
        let cam = ctx.camera.position;
        let side = dir.any_orthonormal_vector();
        let up = dir.cross(side);
        let step = (len / 260.0).max(0.12);
        let count = ((len / step) as usize).min(260);
        let spiral = Material { base_color: Vec4::new(0.3, 0.95, 0.45, 1.0), ..Default::default() }.unlit();
        let budget = 700usize.saturating_sub(self.effects.len());
        for k in 0..count.min(budget) {
            let along = k as f32 * step + 0.3;
            let a = along * 5.0;
            let at = from + dir * along;
            // Far away, beads and radius grow so the spiral stays visible through the pixel filter.
            let far = at.distance(cam);
            let size = 0.045f32.max(far * 0.006);
            let off = (side * a.cos() + up * a.sin()) * 0.09f32.max(far * 0.008);
            let life = 0.9 + self.rand() * 0.4;
            self.spawn_effect(
                ctx,
                (Transform::from_translation(at + off).with_uniform_scale(size), MeshRenderer::new(self.meshes.sphere, spiral).without_shadows()),
                life,
                EffectKind::Puff { age: 0.0, life, from: size, to: 0.0, vel: off * 1.2 + Vec3::Y * 0.1 },
            );
        }
    }

    /// Impact hammer shockwave where it connected.
    pub fn hammer_blast(&mut self, ctx: &mut Context, at: Vec3) {
        let mat = Material { base_color: Vec4::new(1.0, 0.95, 0.8, 1.0), ..Default::default() }.unlit();
        self.spawn_effect(
            ctx,
            (
                Transform::from_translation(at).with_uniform_scale(0.1),
                MeshRenderer::new(self.meshes.sphere, mat).without_shadows(),
                PointLight { color: Vec3::new(1.0, 0.85, 0.5), intensity: 8.0, range: 4.0 },
            ),
            0.18,
            EffectKind::Puff { age: 0.0, life: 0.18, from: 0.1, to: 0.7, vel: Vec3::ZERO },
        );
        let dust = Material::color(0.5, 0.46, 0.42).with_roughness(1.0);
        for _ in 0..6 {
            let vel = Vec3::new(self.rand() - 0.5, self.rand() * 0.6, self.rand() - 0.5) * 3.0;
            self.spawn_effect(
                ctx,
                (Transform::from_translation(at).with_uniform_scale(0.06), MeshRenderer::new(self.meshes.sphere, dust).without_shadows()),
                0.5,
                EffectKind::Puff { age: 0.0, life: 0.5, from: 0.08, to: 0.25, vel },
            );
        }
    }

    /// Shotgun blast: a tracer per pellet and one big flash.
    pub fn pellets(&mut self, ctx: &mut Context, muzzle: Vec3, ends: &[Vec3]) {
        for &e in ends {
            self.tracer(ctx, muzzle, e, Vec3::new(1.0, 0.85, 0.5));
        }
        if let Some(&first) = ends.first() {
            self.muzzle_flash(ctx, muzzle, (first - muzzle).normalize_or(Vec3::NEG_Z), WeaponKind::Shotgun);
        }
    }

    /// Shimmer where a player translocated out and in.
    pub fn teleport_flash(&mut self, ctx: &mut Context, at: Vec3) {
        let mat = Material { base_color: Vec4::new(0.6, 0.9, 1.0, 1.0), ..Default::default() }.unlit();
        self.spawn_effect(
            ctx,
            (
                Transform::from_translation(at + Vec3::Y * 0.9).with_uniform_scale(1.0),
                MeshRenderer::new(self.meshes.sphere, mat).without_shadows(),
                PointLight { color: Vec3::new(0.5, 0.85, 1.0), intensity: 20.0, range: 6.0 },
            ),
            0.3,
            EffectKind::Puff { age: 0.0, life: 0.3, from: 1.2, to: 0.05, vel: Vec3::ZERO },
        );
    }

    pub fn tracer(&mut self, ctx: &mut Context, from: Vec3, to: Vec3, color: Vec3) {
        let d = to - from;
        let len = d.length();
        if len < 0.5 {
            return;
        }
        let rot = Quat::from_rotation_arc(Vec3::NEG_Z, d / len);
        let t = Transform::from_translation(from + d * 0.5).with_rotation(rot).with_scale(Vec3::new(0.012, 0.012, len));
        let m = Material { base_color: color.extend(1.0), ..Default::default() }.unlit();
        self.spawn_effect(ctx, (t, MeshRenderer::new(self.meshes.cube, m).without_shadows()), 0.06, EffectKind::Static);
    }

    /// Star-shaped muzzle flash facing along `dir`, with a light; colored
    /// and sized per weapon.
    pub fn muzzle_flash(&mut self, ctx: &mut Context, at: Vec3, dir: Vec3, weapon: WeaponKind) {
        let (color, size) = match weapon.look() {
            WeaponKind::Shotgun => (Vec3::new(1.0, 0.8, 0.4), 1.8),
            WeaponKind::Flak => (Vec3::new(1.0, 0.55, 0.2), 1.6),
            WeaponKind::Rocket => (Vec3::new(1.0, 0.6, 0.3), 1.4),
            WeaponKind::Grenade => (Vec3::new(1.0, 0.7, 0.35), 1.1),
            WeaponKind::Shock => (Vec3::new(0.75, 0.45, 1.0), 1.2),
            WeaponKind::Lightning => (Vec3::new(0.6, 0.85, 1.0), 0.8),
            WeaponKind::Railgun => (Vec3::new(0.4, 1.0, 0.5), 1.3),
            _ => (Vec3::new(1.0, 0.82, 0.45), 1.0),
        };
        let hot = Material { base_color: color.extend(1.0), ..Default::default() }.unlit();
        let core = Material { base_color: (color * 0.3 + Vec3::splat(0.7)).extend(1.0), ..Default::default() }.unlit();
        let face = Quat::from_rotation_arc(Vec3::NEG_Z, dir.normalize_or(Vec3::NEG_Z));
        let roll = self.rand() * std::f32::consts::PI;
        let spikes = if size > 1.3 { 4 } else { 3 };
        for k in 0..spikes {
            let r = face * Quat::from_rotation_z(roll + k as f32 * std::f32::consts::PI / spikes as f32);
            let len = 0.2 * size * (0.8 + self.rand() * 0.4);
            let t = Transform::from_translation(at + dir * 0.04).with_rotation(r).with_scale(Vec3::new(len, 0.025 * size, 0.02));
            self.spawn_effect(ctx, (t, MeshRenderer::new(self.meshes.cube, hot).without_shadows()), 0.045, EffectKind::Static);
        }
        let t = Transform::from_translation(at + dir * 0.06 * size).with_rotation(face).with_scale(Vec3::new(0.06, 0.06, 0.16) * size);
        self.spawn_effect(
            ctx,
            (t, MeshRenderer::new(self.meshes.sphere, core).without_shadows(), PointLight { color, intensity: 12.0 * size, range: 6.0 * size }),
            0.05,
            EffectKind::FadeLight,
        );
        // Heavy guns puff smoke out of the barrel.
        if size >= 1.4 {
            let smoke = Material::color(0.4, 0.38, 0.36).with_roughness(1.0);
            for _ in 0..2 {
                let vel = dir * (1.0 + self.rand()) + Vec3::Y * 0.3;
                self.spawn_effect(
                    ctx,
                    (Transform::from_translation(at + dir * 0.1).with_uniform_scale(0.04), MeshRenderer::new(self.meshes.sphere, smoke).without_shadows()),
                    0.5,
                    EffectKind::Puff { age: 0.0, life: 0.5, from: 0.05, to: 0.18, vel },
                );
            }
        }
    }

    pub fn impact(&mut self, ctx: &mut Context, at: Vec3, normal: Vec3) {
        let mark = Material::color(0.04, 0.04, 0.04).with_roughness(1.0);
        let rot = Quat::from_rotation_arc(Vec3::Z, normal.normalize_or(Vec3::Y));
        let e = ctx.world.spawn((
            Transform::from_translation(at + normal * 0.004).with_rotation(rot).with_scale(Vec3::new(0.07, 0.07, 0.005)),
            MeshRenderer::new(self.meshes.cube, mark).without_shadows(),
        ));
        self.push_decal(ctx, e);
        let spark = Material { base_color: Vec4::new(1.0, 0.85, 0.5, 1.0), ..Default::default() }.unlit();
        self.spawn_effect(
            ctx,
            (Transform::from_translation(at + normal * 0.05).with_uniform_scale(0.06), MeshRenderer::new(self.meshes.sphere, spark).without_shadows()),
            0.06,
            EffectKind::Static,
        );
        // A couple of sparks skipping off the surface.
        for _ in 0..2 {
            let jitter = Vec3::new(self.rand() - 0.5, self.rand() - 0.5, self.rand() - 0.5);
            let vel = (normal + jitter).normalize_or(normal) * (3.0 + self.rand() * 3.0);
            let r = MeshRenderer::new(self.meshes.sphere, spark).without_shadows();
            self.spawn_effect(ctx, (Transform::from_translation(at + normal * 0.05).with_uniform_scale(0.018), r), 0.25, EffectKind::Shell { vel, spin: Vec3::ZERO });
        }
        // Dust puffs drifting off the surface.
        for _ in 0..2 {
            let jitter = Vec3::new(self.rand() - 0.5, self.rand() - 0.5, self.rand() - 0.5) * 0.4;
            let dust = Material::color(0.62, 0.58, 0.52).with_roughness(1.0);
            let life = 0.35 + self.rand() * 0.2;
            self.spawn_effect(
                ctx,
                (Transform::from_translation(at + normal * 0.06).with_uniform_scale(0.03), MeshRenderer::new(self.meshes.sphere, dust).without_shadows()),
                life,
                EffectKind::Puff { age: 0.0, life, from: 0.04, to: 0.16, vel: (normal + jitter) * 0.8 },
            );
        }
    }

    /// Keep a bounded number of decals (bullet holes, scorch marks).
    fn push_decal(&mut self, ctx: &mut Context, e: Entity) {
        self.impacts.push_back(e);
        while self.impacts.len() > 128 {
            let old = self.impacts.pop_front().unwrap();
            let _ = ctx.world.despawn(old);
        }
    }

    pub fn blood(&mut self, ctx: &mut Context, at: Vec3, headshot: bool) {
        let m = Material { base_color: Vec4::new(0.6, 0.02, 0.02, 1.0), ..Default::default() }.unlit();
        let count = if headshot { 5 } else { 3 };
        for _ in 0..count {
            let jitter = Vec3::new(self.rand() - 0.5, self.rand() * 0.6, self.rand() - 0.5);
            let life = 0.25 + self.rand() * 0.15;
            self.spawn_effect(
                ctx,
                (Transform::from_translation(at).with_uniform_scale(0.05), MeshRenderer::new(self.meshes.sphere, m).without_shadows()),
                life,
                EffectKind::Puff { age: 0.0, life, from: 0.07, to: 0.02, vel: jitter * 2.0 },
            );
        }
    }

    /// Animate flickering lights, torch flames and lava.
    pub fn update_lights(&mut self, ctx: &mut Context, time: f32) {
        for (_, (light, style)) in ctx.world.query_mut::<(&mut PointLight, &LightStyle)>() {
            light.intensity = style.base * light_level(style.style, time + style.phase);
        }
        for (_, (t, flame)) in ctx.world.query_mut::<(&mut Transform, &Flame)>() {
            let level = light_level(flame.style, time + flame.phase).clamp(0.4, 1.6);
            let wobble = ((time * 23.0 + flame.phase * 7.0).sin() * 0.08) + 1.0;
            t.scale = flame.base_scale * Vec3::new(wobble, level * wobble, wobble);
        }
        for (_, (t, lava)) in ctx.world.query_mut::<(&mut Transform, &LavaSurface)>() {
            t.translation.y = lava.base_y + (time * 0.8).sin() * 0.03;
        }
        for (_, (t, g)) in ctx.world.query_mut::<(&mut Transform, &TriggerGlow)>() {
            let u = (time * 0.9 + g.phase).fract();
            if g.portal {
                // Two layers breathing in and out of phase, slowly turning.
                let k = 0.85 + 0.15 * (u * std::f32::consts::TAU).sin();
                t.scale = g.scale * Vec3::new(k, 1.0, k);
                t.rotation = Quat::from_rotation_y(time * 0.6 + g.phase * 3.0);
            } else {
                // Rings rise off the pad and shrink away.
                t.translation = g.pos + Vec3::Y * (0.1 + u * 1.6);
                t.scale = g.scale * (1.0 - u * 0.6);
            }
        }
    }

    pub fn update_effects(&mut self, ctx: &mut Context, world: Option<&CollisionWorld>, dt: f32) {
        let mut i = 0;
        while i < self.effects.len() {
            self.effects[i].ttl -= dt;
            if self.effects[i].ttl <= 0.0 {
                let e = self.effects.swap_remove(i);
                let _ = ctx.world.despawn(e.entity);
                continue;
            }
            let entity = self.effects[i].entity;
            match &mut self.effects[i].kind {
                EffectKind::Static => {}
                EffectKind::FadeLight => {
                    if let Ok(l) = ctx.world.query_one_mut::<&mut PointLight>(entity) {
                        l.intensity *= 0.7;
                    }
                }
                EffectKind::Puff { age, life, from, to, vel } => {
                    *age += dt;
                    let k = (*age / *life).min(1.0);
                    let scale = *from + (*to - *from) * k;
                    if let Ok(t) = ctx.world.query_one_mut::<&mut Transform>(entity) {
                        t.translation += *vel * dt;
                        t.scale = Vec3::splat(scale);
                    }
                    *vel *= (-dt * 3.0).exp();
                    if let Ok(l) = ctx.world.query_one_mut::<&mut PointLight>(entity) {
                        l.intensity *= (-dt * 10.0).exp();
                    }
                }
                EffectKind::Beam { age, life, width } => {
                    *age += dt;
                    let w = *width * (1.0 - *age / *life).max(0.05);
                    if let Ok(t) = ctx.world.query_one_mut::<&mut Transform>(entity) {
                        t.scale.x = w;
                        t.scale.y = w;
                    }
                    if let Ok(l) = ctx.world.query_one_mut::<&mut PointLight>(entity) {
                        l.intensity *= (-dt * 12.0).exp();
                    }
                }
                EffectKind::Shell { vel, spin } => {
                    vel.y -= 9.0 * dt;
                    if let Ok(t) = ctx.world.query_one_mut::<&mut Transform>(entity) {
                        let next = t.translation + *vel * dt;
                        // Bounce off the level.
                        if let Some(w) = world {
                            let tr = w.trace_ray(t.translation, next);
                            if tr.fraction < 1.0 {
                                *vel = (*vel - tr.normal * 1.6 * vel.dot(tr.normal)) * 0.35;
                                *spin *= 0.5;
                                t.translation = tr.end + tr.normal * 0.006;
                            } else {
                                t.translation = next;
                            }
                        } else {
                            t.translation = next;
                        }
                        t.rotation = (Quat::from_scaled_axis(*spin * dt) * t.rotation).normalize();
                    }
                }
            }
            i += 1;
        }
    }
}
