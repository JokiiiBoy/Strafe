//! 3D scene management on the client: map geometry, player models, the
//! first-person weapon, and short-lived effects.

use crate::shared::map::Map;
use crate::shared::player::hitboxes;
use crate::shared::weapons::WeaponKind;
use rust_engine::prelude::*;
use std::collections::HashMap;

pub struct Meshes {
    pub cube: MeshHandle,
    pub sphere: MeshHandle,
}

/// Marks entities belonging to the loaded map.
pub struct MapTag;

/// Body parts of a remote player's model.
const PARTS: usize = 8;
/// Index of the gun in [`layout`]'s part order.
const GUN: usize = 7;

pub struct PlayerModel {
    parts: [Entity; PARTS],
    walk_phase: f32,
    /// Seconds since death (None while alive).
    dead_for: Option<f32>,
    death_pos: Vec3,
    death_yaw: f32,
    color: [f32; 3],
}

/// What a remote player is doing this frame.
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
    pub visible: bool,
}

fn gun_size(w: WeaponKind) -> Vec3 {
    match w {
        WeaponKind::Rifle => Vec3::new(0.07, 0.1, 0.72),
        WeaponKind::Sniper => Vec3::new(0.07, 0.1, 0.98),
        WeaponKind::Pistol => Vec3::new(0.05, 0.09, 0.26),
        WeaponKind::Knife => Vec3::new(0.02, 0.04, 0.26),
    }
}

/// Model-space layout for a pose: (pivot, rotation, offset from pivot, size) per part.
fn layout(p: &PlayerPose, walk_phase: f32) -> [(Vec3, Quat, Vec3, Vec3); PARTS] {
    let hip = if p.ducked { 0.62 } else { 0.92 };
    let torso_h = if p.ducked { 0.45 } else { 0.6 };
    let lean = if p.ducked { -0.25 } else { 0.0 };
    let top = hip + torso_h;
    let hb = hitboxes(Vec3::ZERO, p.ducked);
    let speed = Vec2::new(p.vel.x, p.vel.z).length();
    let (swing_l, swing_r) = if !p.on_ground {
        (0.45, -0.25)
    } else {
        let amp = (speed / 6.35).min(1.0) * 0.65;
        (walk_phase.sin() * amp, -walk_phase.sin() * amp)
    };
    let crouch_leg = if p.ducked { -0.5 } else { 0.0 };
    let aim = std::f32::consts::FRAC_PI_2 + p.pitch;
    let shoulder_y = top - 0.08;
    let gs = gun_size(p.weapon);
    // Order: torso, head, visor, left leg, right leg, left arm, right arm, gun.
    [
        (Vec3::new(0.0, hip, 0.0), Quat::from_rotation_x(lean), Vec3::new(0.0, torso_h * 0.5, 0.0), Vec3::new(0.46, torso_h, 0.26)),
        (hb.head_center, Quat::from_rotation_x(p.pitch * 0.4), Vec3::ZERO, Vec3::splat(0.27)),
        (hb.head_center, Quat::from_rotation_x(p.pitch * 0.4), Vec3::new(0.0, 0.02, -0.14), Vec3::new(0.22, 0.07, 0.03)),
        (Vec3::new(-0.12, hip, 0.0), Quat::from_rotation_x(swing_l + crouch_leg), Vec3::new(0.0, -hip * 0.5, 0.0), Vec3::new(0.17, hip, 0.2)),
        (Vec3::new(0.12, hip, 0.0), Quat::from_rotation_x(swing_r + crouch_leg), Vec3::new(0.0, -hip * 0.5, 0.0), Vec3::new(0.17, hip, 0.2)),
        (
            Vec3::new(-0.27, shoulder_y, 0.0),
            Quat::from_rotation_y(-0.55) * Quat::from_rotation_x(aim),
            Vec3::new(0.0, -0.27, 0.0),
            Vec3::new(0.11, 0.54, 0.11),
        ),
        (Vec3::new(0.27, shoulder_y, 0.0), Quat::from_rotation_y(0.15) * Quat::from_rotation_x(aim), Vec3::new(0.0, -0.25, 0.0), Vec3::new(0.11, 0.5, 0.11)),
        (Vec3::new(0.12, shoulder_y - 0.06, 0.0), Quat::from_rotation_x(p.pitch), Vec3::new(0.0, 0.0, -gs.z * 0.5 - 0.22), gs),
    ]
}

struct Effect {
    entity: Entity,
    ttl: f32,
    fade_light: bool,
}

/// One box of a first-person weapon model, in camera space.
struct VmPart {
    entity: Entity,
    weapon: WeaponKind,
    offset: Vec3,
    scale: Vec3,
    rot: Quat,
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

pub struct Visuals {
    pub meshes: Meshes,
    players: HashMap<u8, PlayerModel>,
    viewmodel: Vec<VmPart>,
    effects: Vec<Effect>,
    impacts: std::collections::VecDeque<Entity>,
}

fn vm_parts() -> Vec<(WeaponKind, Vec3, Vec3, Material, Quat)> {
    let dark = Material::color(0.12, 0.12, 0.13).with_roughness(0.45).with_metallic(0.6);
    let wood = Material::color(0.52, 0.30, 0.14).with_roughness(0.7);
    let steel = Material::color(0.75, 0.76, 0.78).with_roughness(0.25).with_metallic(1.0);
    let green = Material::color(0.28, 0.38, 0.22).with_roughness(0.6);
    let id = Quat::IDENTITY;
    let v = Vec3::new;
    use WeaponKind::*;
    vec![
        // AK-47
        (Rifle, v(0.14, -0.16, -0.42), v(0.055, 0.08, 0.38), dark, id),
        (Rifle, v(0.14, -0.145, -0.74), v(0.025, 0.025, 0.3), dark, id),
        (Rifle, v(0.14, -0.168, -0.62), v(0.062, 0.06, 0.18), wood, id),
        (Rifle, v(0.14, -0.25, -0.47), v(0.04, 0.13, 0.06), dark, Quat::from_rotation_x(0.35)),
        // Deagle
        (Pistol, v(0.12, -0.13, -0.36), v(0.045, 0.06, 0.22), steel, id),
        (Pistol, v(0.12, -0.19, -0.29), v(0.04, 0.1, 0.05), dark, Quat::from_rotation_x(-0.25)),
        // Knife
        (Knife, v(0.13, -0.17, -0.3), v(0.03, 0.035, 0.1), dark, id),
        (Knife, v(0.13, -0.16, -0.42), v(0.008, 0.035, 0.16), steel, id),
        // AWP
        (Sniper, v(0.14, -0.17, -0.45), v(0.06, 0.08, 0.5), green, id),
        (Sniper, v(0.14, -0.15, -0.86), v(0.025, 0.025, 0.4), dark, id),
        (Sniper, v(0.14, -0.095, -0.45), v(0.045, 0.045, 0.26), dark, id),
        (Sniper, v(0.14, -0.23, -0.42), v(0.04, 0.06, 0.07), dark, id),
    ]
    .into_iter()
    .map(|(w, o, sc, m, r)| (w, vm_shift(o), sc * 0.8, m, r))
    .collect()
}

/// Moves authored part offsets to where the gun sits on screen.
fn vm_shift(o: Vec3) -> Vec3 {
    Vec3::new(o.x * 0.8 + 0.07, o.y * 0.8 - 0.05, o.z * 0.8 - 0.12)
}

/// Muzzle position in camera space.
pub fn muzzle_offset(w: WeaponKind) -> Vec3 {
    vm_shift(match w {
        WeaponKind::Rifle => Vec3::new(0.14, -0.145, -0.9),
        WeaponKind::Pistol => Vec3::new(0.12, -0.12, -0.48),
        WeaponKind::Knife => Vec3::new(0.13, -0.16, -0.5),
        WeaponKind::Sniper => Vec3::new(0.14, -0.15, -1.06),
    })
}

pub fn view_rotation(yaw: f32, pitch: f32) -> Quat {
    Quat::from_rotation_y(-yaw) * Quat::from_rotation_x(pitch)
}

/// Animation inputs for the first-person weapon.
#[derive(Default, Clone, Copy)]
pub struct VmAnim {
    pub bob_phase: f32,
    pub bob_amount: f32,
    pub kick: f32,
    pub reload: f32,
    pub deploy: f32,
    pub sway: Vec2,
    pub air: f32,
}

impl Visuals {
    pub fn new(ctx: &mut Context) -> Self {
        let meshes = Meshes {
            cube: ctx.renderer.add_mesh(&Mesh::cube()),
            sphere: ctx.renderer.add_mesh(&Mesh::sphere(20, 12)),
        };
        let mut viewmodel = Vec::new();
        for (weapon, offset, scale, material, rot) in vm_parts() {
            let entity = ctx.world.spawn((Transform::IDENTITY, MeshRenderer::new(meshes.cube, material).without_shadows()));
            viewmodel.push(VmPart { entity, weapon, offset, scale, rot });
        }
        Self { meshes, players: HashMap::new(), viewmodel, effects: Vec::new(), impacts: Default::default() }
    }

    pub fn load_map(&mut self, ctx: &mut Context, map: &Map) {
        let old: Vec<Entity> = ctx.world.query::<&MapTag>().iter().map(|(e, _)| e).collect();
        for e in old {
            let _ = ctx.world.despawn(e);
        }
        // Merge brushes by color: one mesh (and one draw call) per color.
        let mut groups: Vec<([f32; 3], Mesh)> = Vec::new();
        for b in &map.brushes {
            let mesh = b.brush.mesh();
            let group = match groups.iter_mut().find(|(c, _)| *c == b.color) {
                Some(g) => g,
                None => {
                    groups.push((b.color, Mesh::default()));
                    groups.last_mut().unwrap()
                }
            };
            let base = group.1.vertices.len() as u32;
            group.1.vertices.extend(mesh.vertices);
            group.1.indices.extend(mesh.indices.iter().map(|i| i + base));
        }
        for (c, mesh) in groups {
            let handle = ctx.renderer.add_mesh(&mesh);
            let material = Material::color(c[0], c[1], c[2]).with_roughness(0.85).with_grid(0.75, 1.0);
            ctx.world.spawn((Transform::IDENTITY, MeshRenderer::new(handle, material), MapTag));
        }
        for l in &map.lights {
            ctx.world.spawn((
                Transform::from_translation(l.pos),
                PointLight { color: l.color, intensity: l.intensity, range: l.range },
                MapTag,
            ));
        }
        ctx.lighting.sun_direction = map.sun;
        ctx.lighting.shadow_extent = 35.0;
        ctx.lighting.sun_intensity = 3.2;
    }

    fn model_for(&mut self, ctx: &mut Context, id: u8, color: [f32; 3]) -> &mut PlayerModel {
        if self.players.get(&id).is_some_and(|m| m.color != color) {
            let m = self.players.remove(&id).unwrap();
            for e in m.parts {
                let _ = ctx.world.despawn(e);
            }
        }
        let cube = self.meshes.cube;
        self.players.entry(id).or_insert_with(|| {
            let shirt = Material::color(color[0], color[1], color[2]).with_roughness(0.6);
            let sleeves = Material::color(color[0] * 0.8, color[1] * 0.8, color[2] * 0.8).with_roughness(0.6);
            let pants = Material::color(0.16, 0.17, 0.2).with_roughness(0.8);
            let skin = Material::color(0.86, 0.72, 0.6).with_roughness(0.7);
            let visor = Material::color(0.05, 0.05, 0.08).with_roughness(0.1).with_metallic(0.8);
            let gun = Material::color(0.1, 0.1, 0.11).with_roughness(0.4).with_metallic(0.5);
            let mats = [shirt, skin, visor, pants, pants, sleeves, sleeves, gun];
            let parts = mats.map(|m| ctx.world.spawn((Transform::IDENTITY, MeshRenderer::new(cube, m))));
            PlayerModel { parts, walk_phase: 0.0, dead_for: None, death_pos: Vec3::ZERO, death_yaw: 0.0, color }
        })
    }

    /// Animate and place a remote player's model.
    pub fn update_player(&mut self, ctx: &mut Context, id: u8, color: [f32; 3], pose: PlayerPose, dt: f32) {
        let model = self.model_for(ctx, id, color);
        let speed = Vec2::new(pose.vel.x, pose.vel.z).length();
        if pose.on_ground {
            model.walk_phase += speed * dt * 2.2;
        }
        // Death: fall over backwards where they died, then disappear.
        let (pos, yaw, tilt, visible) = if pose.alive {
            model.dead_for = None;
            (pose.pos, pose.yaw, 0.0, pose.visible)
        } else {
            let t = match model.dead_for {
                Some(t) => t + dt,
                None => {
                    model.death_pos = pose.pos;
                    model.death_yaw = pose.yaw;
                    0.0
                }
            };
            model.dead_for = Some(t);
            let fall = (t / 0.35).min(1.0);
            (model.death_pos, model.death_yaw, fall * fall * std::f32::consts::FRAC_PI_2, pose.visible && t < 3.0)
        };
        let root_rot = Quat::from_rotation_y(-yaw) * Quat::from_rotation_x(tilt);
        let parts = model.parts;
        for (i, (pivot, rot, off, size)) in layout(&pose, model.walk_phase).into_iter().enumerate() {
            let local_pos = pivot + rot * off;
            let t = Transform::from_translation(pos + root_rot * local_pos).with_rotation(root_rot * rot).with_scale(size);
            if let Ok((tr, r)) = ctx.world.query_one_mut::<(&mut Transform, &mut MeshRenderer)>(parts[i]) {
                *tr = t;
                r.visible = visible;
            }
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
        for part in &self.viewmodel {
            if let Ok(r) = ctx.world.query_one_mut::<&mut MeshRenderer>(part.entity) {
                r.visible = false;
            }
        }
    }

    /// Gun muzzle of a remote player's model (for tracers and muzzle flashes).
    pub fn remote_muzzle(pose: &PlayerPose) -> Vec3 {
        let l = layout(pose, 0.0);
        let (pivot, rot, off, size) = l[GUN];
        let tip = pivot + rot * (off + Vec3::new(0.0, 0.0, -size.z * 0.5));
        pose.pos + Quat::from_rotation_y(-pose.yaw) * tip
    }

    pub fn update_viewmodel(&mut self, ctx: &mut Context, eye: Vec3, rot: Quat, weapon: WeaponKind, visible: bool, a: &VmAnim) {
        let bob = Vec3::new(a.bob_phase.sin() * 0.008, -a.bob_phase.sin().abs() * 0.01, 0.0) * a.bob_amount;
        let reload = (a.reload * std::f32::consts::PI).sin();
        let anim_off = bob
            + Vec3::new(-a.sway.x * 0.02, a.sway.y * 0.02 - 0.18 * reload - 0.25 * a.deploy + 0.015 * a.air, 0.06 * a.kick);
        let anim_rot = Quat::from_rotation_x(0.12 * a.kick - 0.7 * reload) * Quat::from_rotation_z(0.25 * reload);
        for part in &self.viewmodel {
            if let Ok((tr, r)) = ctx.world.query_one_mut::<(&mut Transform, &mut MeshRenderer)>(part.entity) {
                r.visible = visible && part.weapon == weapon;
                let local = anim_rot * part.offset + anim_off;
                *tr = Transform::from_translation(eye + rot * local).with_rotation(rot * anim_rot * part.rot).with_scale(part.scale);
            }
        }
    }

    fn spawn_effect(&mut self, ctx: &mut Context, bundle: impl rust_engine::hecs::DynamicBundle, ttl: f32, fade_light: bool) {
        let entity = ctx.world.spawn(bundle);
        self.effects.push(Effect { entity, ttl, fade_light });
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
        self.spawn_effect(ctx, (t, MeshRenderer::new(self.meshes.cube, m).without_shadows()), 0.06, false);
    }

    pub fn muzzle_flash(&mut self, ctx: &mut Context, at: Vec3) {
        let m = Material { base_color: Vec4::new(1.0, 0.75, 0.35, 1.0), ..Default::default() }.unlit();
        self.spawn_effect(
            ctx,
            (
                Transform::from_translation(at).with_uniform_scale(0.1),
                MeshRenderer::new(self.meshes.sphere, m).without_shadows(),
                PointLight { color: Vec3::new(1.0, 0.7, 0.35), intensity: 12.0, range: 6.0 },
            ),
            0.045,
            true,
        );
    }

    pub fn impact(&mut self, ctx: &mut Context, at: Vec3, normal: Vec3) {
        let mark = Material::color(0.04, 0.04, 0.04).with_roughness(1.0);
        let rot = Quat::from_rotation_arc(Vec3::Z, normal.normalize_or(Vec3::Y));
        let e = ctx.world.spawn((
            Transform::from_translation(at + normal * 0.004).with_rotation(rot).with_scale(Vec3::new(0.07, 0.07, 0.005)),
            MeshRenderer::new(self.meshes.cube, mark).without_shadows(),
        ));
        self.impacts.push_back(e);
        while self.impacts.len() > 96 {
            let old = self.impacts.pop_front().unwrap();
            let _ = ctx.world.despawn(old);
        }
        let spark = Material { base_color: Vec4::new(1.0, 0.85, 0.5, 1.0), ..Default::default() }.unlit();
        self.spawn_effect(
            ctx,
            (Transform::from_translation(at + normal * 0.05).with_uniform_scale(0.07), MeshRenderer::new(self.meshes.sphere, spark).without_shadows()),
            0.07,
            false,
        );
    }

    pub fn blood(&mut self, ctx: &mut Context, at: Vec3, headshot: bool) {
        let m = Material { base_color: Vec4::new(0.7, 0.02, 0.02, 1.0), ..Default::default() }.unlit();
        let s = if headshot { 0.28 } else { 0.16 };
        self.spawn_effect(
            ctx,
            (Transform::from_translation(at).with_uniform_scale(s), MeshRenderer::new(self.meshes.sphere, m).without_shadows()),
            0.12,
            false,
        );
    }

    pub fn update_effects(&mut self, ctx: &mut Context, dt: f32) {
        let mut i = 0;
        while i < self.effects.len() {
            self.effects[i].ttl -= dt;
            if self.effects[i].ttl <= 0.0 {
                let e = self.effects.swap_remove(i);
                let _ = ctx.world.despawn(e.entity);
            } else {
                if self.effects[i].fade_light {
                    if let Ok(l) = ctx.world.query_one_mut::<&mut PointLight>(self.effects[i].entity) {
                        l.intensity *= 0.7;
                    }
                }
                i += 1;
            }
        }
    }
}
