//! 3D scene management on the client: map geometry, player models, the
//! first-person weapon, and short-lived effects.

use crate::shared::map::Map;
use crate::shared::movement::{CROUCH_HEIGHT, STAND_HEIGHT};
use crate::shared::player::hitboxes;
use crate::shared::weapons::WeaponKind;
use rust_engine::prelude::*;
use std::collections::HashMap;

pub struct Meshes {
    pub cube: MeshHandle,
    pub sphere: MeshHandle,
    pub cylinder: MeshHandle,
}

/// Marks entities belonging to the loaded map.
pub struct MapTag;

pub struct PlayerParts {
    pub body: Entity,
    pub head: Entity,
    pub visor: Entity,
    pub gun: Entity,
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
    players: HashMap<u8, PlayerParts>,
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
            cylinder: ctx.renderer.add_mesh(&Mesh::cylinder(16)),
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

    fn parts_for(&mut self, ctx: &mut Context, id: u8) -> &PlayerParts {
        let m = &self.meshes;
        self.players.entry(id).or_insert_with(|| {
            let c = player_color(id);
            let body_mat = Material::color(c[0], c[1], c[2]).with_roughness(0.55);
            let head_mat = Material::color(0.85, 0.72, 0.6).with_roughness(0.6);
            PlayerParts {
                body: ctx.world.spawn((Transform::IDENTITY, MeshRenderer::new(m.cylinder, body_mat))),
                head: ctx.world.spawn((Transform::IDENTITY, MeshRenderer::new(m.sphere, head_mat))),
                visor: ctx.world.spawn((
                    Transform::IDENTITY,
                    MeshRenderer::new(m.cube, Material::color(0.05, 0.05, 0.08).with_roughness(0.1).with_metallic(0.8)),
                )),
                gun: ctx.world.spawn((Transform::IDENTITY, MeshRenderer::new(m.cube, Material::color(0.1, 0.1, 0.1)))),
            }
        })
    }

    /// Place a remote player's model.
    #[allow(clippy::too_many_arguments)]
    pub fn update_player(&mut self, ctx: &mut Context, id: u8, pos: Vec3, yaw: f32, pitch: f32, ducked: bool, visible: bool) {
        let parts = self.parts_for(ctx, id);
        let (body, head, visor, gun) = (parts.body, parts.head, parts.visor, parts.gun);
        let hb = hitboxes(pos, ducked);
        let body_h = hb.body_max.y - pos.y;
        let facing = Quat::from_rotation_y(-yaw);
        let aim = view_rotation(yaw, pitch);
        let set = |ctx: &mut Context, e: Entity, t: Transform| {
            if let Ok((tr, r)) = ctx.world.query_one_mut::<(&mut Transform, &mut MeshRenderer)>(e) {
                *tr = t;
                r.visible = visible;
            }
        };
        set(ctx, body, Transform::from_translation(pos + Vec3::Y * body_h * 0.5).with_scale(Vec3::new(0.6, body_h, 0.6)).with_rotation(facing));
        set(ctx, head, Transform::from_translation(hb.head_center).with_uniform_scale(0.3));
        set(
            ctx,
            visor,
            Transform::from_translation(hb.head_center + aim * Vec3::new(0.0, 0.02, -0.12))
                .with_rotation(aim)
                .with_scale(Vec3::new(0.22, 0.08, 0.1)),
        );
        let chest = pos + Vec3::Y * (body_h * 0.75);
        set(
            ctx,
            gun,
            Transform::from_translation(chest + aim * Vec3::new(0.22, 0.0, -0.35))
                .with_rotation(aim)
                .with_scale(Vec3::new(0.07, 0.1, 0.65)),
        );
        let _ = (STAND_HEIGHT, CROUCH_HEIGHT);
    }

    pub fn remove_missing_players(&mut self, ctx: &mut Context, present: &[u8]) {
        let gone: Vec<u8> = self.players.keys().copied().filter(|id| !present.contains(id)).collect();
        for id in gone {
            if let Some(p) = self.players.remove(&id) {
                for e in [p.body, p.head, p.visor, p.gun] {
                    let _ = ctx.world.despawn(e);
                }
            }
        }
    }

    /// Gun position on a remote player (for tracers and muzzle flashes).
    pub fn remote_muzzle(pos: Vec3, yaw: f32, pitch: f32, ducked: bool) -> Vec3 {
        let hb = hitboxes(pos, ducked);
        let chest = pos + Vec3::Y * ((hb.body_max.y - pos.y) * 0.75);
        chest + view_rotation(yaw, pitch) * Vec3::new(0.22, 0.0, -0.7)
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
