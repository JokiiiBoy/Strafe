//! Weapon definitions and the deterministic weapon state machine.

use rust_engine::glam::Vec3;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WeaponKind {
    Knife = 0,
    Pistol = 1,
    Rifle = 2,
    Sniper = 3,
    Rocket = 4,
    Grenade = 5,
    Shock = 6,
    Lightning = 7,
    Translocator = 8,
}

pub const WEAPON_COUNT: usize = 9;

impl WeaponKind {
    pub const ALL: [WeaponKind; WEAPON_COUNT] = [
        WeaponKind::Knife,
        WeaponKind::Pistol,
        WeaponKind::Rifle,
        WeaponKind::Sniper,
        WeaponKind::Rocket,
        WeaponKind::Grenade,
        WeaponKind::Shock,
        WeaponKind::Lightning,
        WeaponKind::Translocator,
    ];
    pub fn index(self) -> usize {
        self as usize
    }
    /// Number keys: 1 AK, 2 Deagle, 3 knife, 4 AWP, 5 rockets, 6 grenades,
    /// 7 shock rifle, 8 lightning gun, 9 translocator.
    pub fn from_slot(slot: u8) -> Option<Self> {
        match slot {
            1 => Some(WeaponKind::Rifle),
            2 => Some(WeaponKind::Pistol),
            3 => Some(WeaponKind::Knife),
            4 => Some(WeaponKind::Sniper),
            5 => Some(WeaponKind::Rocket),
            6 => Some(WeaponKind::Grenade),
            7 => Some(WeaponKind::Shock),
            8 => Some(WeaponKind::Lightning),
            9 => Some(WeaponKind::Translocator),
            _ => None,
        }
    }
    pub fn slot(self) -> u8 {
        (1..=9).find(|&s| Self::from_slot(s) == Some(self)).unwrap_or(1)
    }
    pub fn def(self) -> &'static WeaponDef {
        &WEAPONS[self.index()]
    }
}

/// Kinds of projectile a weapon can launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProjectileKind {
    Rocket,
    Grenade,
    ShockBall,
    TransDisc,
}

impl ProjectileKind {
    /// (speed, upward boost, gravity, bounciness, fuse seconds, radius)
    pub fn params(self) -> ProjectileParams {
        match self {
            ProjectileKind::Rocket => ProjectileParams { speed: 26.0, lift: 0.0, gravity: 0.0, bounce: 0.0, fuse: 8.0, radius: 0.1 },
            ProjectileKind::Grenade => ProjectileParams { speed: 18.0, lift: 2.5, gravity: 20.0, bounce: 0.55, fuse: 2.5, radius: 0.12 },
            ProjectileKind::ShockBall => ProjectileParams { speed: 14.0, lift: 0.0, gravity: 0.0, bounce: 0.0, fuse: 5.0, radius: 0.25 },
            ProjectileKind::TransDisc => ProjectileParams { speed: 17.0, lift: 3.0, gravity: 20.0, bounce: 0.35, fuse: f32::INFINITY, radius: 0.15 },
        }
    }
    /// Explosion (damage at the center, radius, knockback) when it detonates.
    pub fn explosion(self) -> Option<Explosion> {
        match self {
            ProjectileKind::Rocket => Some(Explosion { damage: 100.0, radius: 3.6, knockback: 11.0 }),
            ProjectileKind::Grenade => Some(Explosion { damage: 100.0, radius: 3.6, knockback: 9.0 }),
            ProjectileKind::ShockBall => Some(Explosion { damage: 55.0, radius: 1.8, knockback: 5.0 }),
            ProjectileKind::TransDisc => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ProjectileParams {
    pub speed: f32,
    pub lift: f32,
    pub gravity: f32,
    pub bounce: f32,
    pub fuse: f32,
    pub radius: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct Explosion {
    pub damage: f32,
    pub radius: f32,
    pub knockback: f32,
}

/// The shock combo: shooting a shock ball with the shock beam.
pub const SHOCK_COMBO: Explosion = Explosion { damage: 150.0, radius: 4.8, knockback: 13.0 };

/// What the primary fire does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FireMode {
    Hitscan,
    Projectile(ProjectileKind),
    /// Throw the disc, or teleport to it if it's already out.
    Translocate,
}

/// What right-click does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AltMode {
    None,
    /// Cycle the scope's zoom levels.
    Zoom,
    /// Launch a projectile (with its own fire interval).
    Projectile(ProjectileKind, f32),
    /// Translocator: recall the disc.
    Recall,
}

pub struct WeaponDef {
    pub name: &'static str,
    pub short: &'static str,
    pub damage: f32,
    pub headshot_mult: f32,
    /// Damage multiplier per 10 m traveled.
    pub falloff: f32,
    pub fire_interval: f32,
    pub automatic: bool,
    /// Rounds per magazine. 0 = needs no ammo (knife, translocator).
    pub mag: u16,
    /// Spare ammo. Weapons with no reserve never reload (arena style).
    pub reserve: u16,
    pub reload_time: f32,
    pub deploy_time: f32,
    pub range: f32,
    /// Spread cone (radians) when standing still.
    pub base_spread: f32,
    /// Extra spread at full running speed.
    pub move_spread: f32,
    /// Extra spread while airborne.
    pub air_spread: f32,
    /// Vertical recoil per shot (radians).
    pub recoil: f32,
    /// Movement speed multiplier while holding this weapon.
    pub speed_scale: f32,
    /// Bullets continue through players (collaterals!).
    pub penetrates_players: bool,
    /// Meters of wall a bullet can go through (wallbangs).
    pub penetration: f32,
    /// Vertical FOV (degrees) for each zoom level; empty = no scope.
    pub zoom_fovs: &'static [f32],
    pub fire: FireMode,
    pub alt: AltMode,
}

const BASE: WeaponDef = WeaponDef {
    name: "",
    short: "",
    damage: 0.0,
    headshot_mult: 1.0,
    falloff: 1.0,
    fire_interval: 0.5,
    automatic: false,
    mag: 0,
    reserve: 0,
    reload_time: 0.0,
    deploy_time: 0.4,
    range: 200.0,
    base_spread: 0.0,
    move_spread: 0.0,
    air_spread: 0.0,
    recoil: 0.0,
    speed_scale: 1.0,
    penetrates_players: false,
    penetration: 0.0,
    zoom_fovs: &[],
    fire: FireMode::Hitscan,
    alt: AltMode::None,
};

pub static WEAPONS: [WeaponDef; WEAPON_COUNT] = [
    WeaponDef { name: "Knife", short: "KNIFE", damage: 55.0, fire_interval: 0.5, automatic: true, deploy_time: 0.25, range: 1.9, ..BASE },
    WeaponDef {
        name: "Deagle",
        short: "DEAGLE",
        damage: 53.0,
        headshot_mult: 4.0,
        falloff: 0.92,
        fire_interval: 0.225,
        mag: 7,
        reserve: 35,
        reload_time: 2.0,
        deploy_time: 0.35,
        base_spread: 0.004,
        move_spread: 0.05,
        air_spread: 0.12,
        recoil: 0.035,
        speed_scale: 0.96,
        penetration: 0.5,
        ..BASE
    },
    WeaponDef {
        name: "AK-47",
        short: "AK47",
        damage: 36.0,
        headshot_mult: 4.0,
        falloff: 0.98,
        fire_interval: 0.1,
        automatic: true,
        mag: 30,
        reserve: 90,
        reload_time: 2.4,
        deploy_time: 0.5,
        range: 300.0,
        base_spread: 0.003,
        move_spread: 0.07,
        air_spread: 0.15,
        recoil: 0.011,
        speed_scale: 0.86,
        penetration: 0.8,
        ..BASE
    },
    WeaponDef {
        name: "AWP",
        short: "AWP",
        damage: 115.0,
        headshot_mult: 4.0,
        falloff: 0.99,
        fire_interval: 1.4,
        mag: 5,
        reserve: 30,
        reload_time: 3.0,
        deploy_time: 0.6,
        range: 400.0,
        // Unscoped: noscopes are possible at close range (that's the point).
        base_spread: 0.035,
        move_spread: 0.08,
        air_spread: 0.06,
        recoil: 0.06,
        speed_scale: 0.8,
        penetrates_players: true,
        penetration: 1.6,
        zoom_fovs: &[30.0, 8.0],
        alt: AltMode::Zoom,
        ..BASE
    },
    WeaponDef {
        name: "Rocket Launcher",
        short: "ROCKETS",
        damage: 100.0,
        fire_interval: 0.8,
        automatic: true,
        mag: 20,
        deploy_time: 0.45,
        recoil: 0.03,
        speed_scale: 0.92,
        fire: FireMode::Projectile(ProjectileKind::Rocket),
        ..BASE
    },
    WeaponDef {
        name: "Grenade Launcher",
        short: "GRENADES",
        damage: 100.0,
        fire_interval: 0.6,
        automatic: true,
        mag: 25,
        deploy_time: 0.4,
        recoil: 0.02,
        speed_scale: 0.94,
        fire: FireMode::Projectile(ProjectileKind::Grenade),
        ..BASE
    },
    WeaponDef {
        name: "Shock Rifle",
        short: "SHOCK",
        damage: 45.0,
        headshot_mult: 1.0,
        fire_interval: 0.7,
        automatic: true,
        mag: 40,
        deploy_time: 0.4,
        range: 300.0,
        recoil: 0.02,
        speed_scale: 0.95,
        alt: AltMode::Projectile(ProjectileKind::ShockBall, 0.55),
        ..BASE
    },
    WeaponDef {
        name: "Lightning Gun",
        short: "LIGHTNING",
        damage: 8.0,
        headshot_mult: 1.0,
        fire_interval: 0.05,
        automatic: true,
        mag: 150,
        deploy_time: 0.35,
        range: 32.0,
        speed_scale: 0.95,
        ..BASE
    },
    WeaponDef {
        name: "Translocator",
        short: "TRANSLOC",
        fire_interval: 0.35,
        deploy_time: 0.2,
        fire: FireMode::Translocate,
        alt: AltMode::Recall,
        ..BASE
    },
];

/// Per-player weapon state. Timers count down in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WeaponState {
    pub current: WeaponKind,
    pub mags: [u16; WEAPON_COUNT],
    pub reserves: [u16; WEAPON_COUNT],
    pub cooldown: f32,
    pub reload: f32,
    pub deploy: f32,
    /// Spray position; grows with each shot and recovers over time.
    pub recoil_index: f32,
    pub since_shot: f32,
    pub zoom: u8,
    pub attack_held: bool,
    pub alt_held: bool,
    /// Bit per [`WeaponKind`]: which weapons the player has.
    pub owned: u16,
}

impl Default for WeaponState {
    fn default() -> Self {
        let mut s = Self {
            current: WeaponKind::Rifle,
            mags: [0; WEAPON_COUNT],
            reserves: [0; WEAPON_COUNT],
            cooldown: 0.0,
            reload: 0.0,
            deploy: 0.0,
            recoil_index: 0.0,
            since_shot: 10.0,
            zoom: 0,
            attack_held: false,
            alt_held: false,
            owned: u16::MAX,
        };
        for w in WeaponKind::ALL {
            s.mags[w.index()] = w.def().mag;
            s.reserves[w.index()] = w.def().reserve;
        }
        s
    }
}

impl WeaponState {
    pub fn owns(&self, w: WeaponKind) -> bool {
        self.owned & (1 << w.index()) != 0
    }

    /// Give a weapon (with full ammo). Returns false if it was already
    /// owned and full.
    pub fn give(&mut self, w: WeaponKind) -> bool {
        let i = w.index();
        let def = w.def();
        let had = self.owns(w);
        if had && self.mags[i] >= def.mag && self.reserves[i] >= def.reserve {
            return false;
        }
        self.owned |= 1 << i;
        self.mags[i] = def.mag;
        self.reserves[i] = def.reserve;
        true
    }

    /// Arena loadout: knife, Deagle, AK and translocator; power weapons are pickups.
    pub fn arena_loadout() -> Self {
        let mut s = Self { owned: 0, ..Self::default() };
        for w in [WeaponKind::Knife, WeaponKind::Pistol, WeaponKind::Rifle, WeaponKind::Translocator] {
            s.owned |= 1 << w.index();
        }
        for w in WeaponKind::ALL {
            if !s.owns(w) {
                s.mags[w.index()] = 0;
                s.reserves[w.index()] = 0;
            }
        }
        s
    }
}

/// Weapon input for one tick.
#[derive(Debug, Clone, Copy, Default)]
pub struct WeaponInput {
    pub attack: bool,
    pub alt: bool,
    pub reload: bool,
    pub select: Option<WeaponKind>,
}

/// A bullet (or knife swing) fired this tick.
#[derive(Debug, Clone, Copy)]
pub struct Shot {
    pub weapon: WeaponKind,
    pub origin: Vec3,
    pub dir: Vec3,
    pub scoped: bool,
    /// Right-click fire (shock ball, translocator recall).
    pub alt: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct WeaponEvents {
    pub shot: Option<Shot>,
    pub dry_fire: bool,
    pub reload_started: bool,
    pub switched: bool,
    pub zoom_changed: bool,
}

/// Small deterministic hash-based RNG (same results on client and server).
pub fn rand01(seed: u32, n: u32) -> f32 {
    let mut x = seed.wrapping_mul(0x9E37_79B1) ^ n.wrapping_mul(0x85EB_CA77);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^= x >> 15;
    (x >> 8) as f32 / (1u32 << 24) as f32
}

/// Recoil (pitch up, yaw) applied to bullets after `index` shots of a spray.
pub fn recoil_offset(kind: WeaponKind, index: f32) -> (f32, f32) {
    let def = kind.def();
    if kind != WeaponKind::Rifle {
        return (def.recoil * index.min(3.0), 0.0);
    }
    // AK-style spray: climbs for ~9 shots, then wanders left and right.
    let climb = index.min(9.0);
    let after = (index - 9.0).max(0.0);
    let pitch = def.recoil * (climb + after * 0.15);
    let yaw = def.recoil * (0.6 * (index * 0.55).sin() * (index / 6.0).min(1.0) + after * 0.25 * (after * 0.35).sin());
    (pitch, yaw)
}

/// Aim direction for yaw/pitch.
pub fn view_dir(yaw: f32, pitch: f32) -> Vec3 {
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    Vec3::new(cp * sy, sp, -cp * cy)
}

/// Spread cone half-angle for the current situation.
pub fn current_spread(ws: &WeaponState, speed_frac: f32, on_ground: bool, ducked: bool) -> f32 {
    let def = ws.current.def();
    let mut spread = def.base_spread + def.move_spread * speed_frac.clamp(0.0, 1.0);
    if !on_ground {
        spread += def.air_spread;
    }
    if ws.current == WeaponKind::Sniper && ws.zoom > 0 {
        spread -= def.base_spread; // scoped: perfectly accurate when still
    }
    if ducked {
        spread *= 0.8;
    }
    spread.max(0.0)
}

/// Advance the weapon state one tick. `seed` must be identical on client and
/// server for the same command (it drives spread).
#[allow(clippy::too_many_arguments)]
pub fn step_weapon(
    ws: &mut WeaponState,
    input: &WeaponInput,
    eye: Vec3,
    yaw: f32,
    pitch: f32,
    speed_frac: f32,
    on_ground: bool,
    ducked: bool,
    seed: u32,
    dt: f32,
) -> WeaponEvents {
    let mut ev = WeaponEvents::default();
    ws.cooldown = (ws.cooldown - dt).max(0.0);
    ws.deploy = (ws.deploy - dt).max(0.0);
    ws.since_shot += dt;
    if ws.since_shot > ws.current.def().fire_interval + 0.05 {
        ws.recoil_index = (ws.recoil_index - dt * 12.0).max(0.0);
    }

    if let Some(kind) = input.select.filter(|k| ws.owns(*k)) {
        if kind != ws.current {
            ws.current = kind;
            ws.deploy = kind.def().deploy_time;
            ws.reload = 0.0;
            ws.zoom = 0;
            ws.recoil_index = 0.0;
            ev.switched = true;
        }
    }
    let def = ws.current.def();
    let i = ws.current.index();

    if ws.reload > 0.0 {
        ws.reload -= dt;
        if ws.reload <= 0.0 {
            ws.reload = 0.0;
            let take = (def.mag - ws.mags[i]).min(ws.reserves[i]);
            ws.mags[i] += take;
            ws.reserves[i] -= take;
        }
    }
    let can_reload = def.mag > 0 && ws.mags[i] < def.mag && ws.reserves[i] > 0 && ws.reload == 0.0;
    if input.reload && can_reload {
        ws.reload = def.reload_time;
        ws.zoom = 0;
        ev.reload_started = true;
    }

    // Right-click.
    match def.alt {
        AltMode::Zoom => {
            if input.alt && !ws.alt_held && ws.reload == 0.0 {
                ws.zoom = (ws.zoom + 1) % (def.zoom_fovs.len() as u8 + 1);
                ev.zoom_changed = true;
            }
        }
        AltMode::Projectile(_, interval) => {
            if input.alt && ws.cooldown <= 0.0 && ws.deploy <= 0.0 && ws.mags[i] > 0 {
                ws.mags[i] -= 1;
                ws.cooldown = interval;
                ws.since_shot = 0.0;
                ev.shot = Some(Shot { weapon: ws.current, origin: eye, dir: view_dir(yaw, pitch), scoped: false, alt: true });
            }
        }
        AltMode::Recall => {
            if input.alt && !ws.alt_held {
                ev.shot = Some(Shot { weapon: ws.current, origin: eye, dir: view_dir(yaw, pitch), scoped: false, alt: true });
            }
        }
        AltMode::None => {}
    }
    ws.alt_held = input.alt;

    let trigger = input.attack && (def.automatic || !ws.attack_held);
    if trigger && ev.shot.is_none() && ws.cooldown <= 0.0 && ws.deploy <= 0.0 && ws.reload <= 0.0 {
        if def.mag == 0 {
            // Knife and translocator need no ammo.
            ws.cooldown = def.fire_interval;
            ev.shot = Some(Shot { weapon: ws.current, origin: eye, dir: view_dir(yaw, pitch), scoped: false, alt: false });
        } else if ws.mags[i] > 0 {
            ws.mags[i] -= 1;
            ws.cooldown = def.fire_interval;
            let (rp, ry) = recoil_offset(ws.current, ws.recoil_index);
            let dir = view_dir(yaw + ry, (pitch + rp).min(1.55));
            let spread = current_spread(ws, speed_frac, on_ground, ducked);
            let right = dir.cross(Vec3::Y).normalize_or(Vec3::X);
            let up = right.cross(dir);
            let a = rand01(seed, 1) * std::f32::consts::TAU;
            let r = rand01(seed, 2).sqrt() * spread;
            let dir = (dir + right * (a.cos() * r) + up * (a.sin() * r)).normalize();
            ev.shot = Some(Shot { weapon: ws.current, origin: eye, dir, scoped: ws.zoom > 0, alt: false });
            ws.recoil_index += 1.0;
            ws.since_shot = 0.0;
        } else if !ws.attack_held {
            ev.dry_fire = true;
            if ws.reserves[i] > 0 && ws.reload == 0.0 {
                ws.reload = def.reload_time;
                ws.zoom = 0;
                ev.reload_started = true;
            }
        }
    }
    ws.attack_held = input.attack;
    ev
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fire(ws: &mut WeaponState, attack: bool, seed: u32) -> WeaponEvents {
        step_weapon(ws, &WeaponInput { attack, ..Default::default() }, Vec3::ZERO, 0.0, 0.0, 0.0, true, false, seed, 1.0 / 64.0)
    }

    #[test]
    fn rifle_fires_at_its_rate_and_reloads() {
        let mut ws = WeaponState::default();
        let mut shots = 0;
        for t in 0..64 {
            if fire(&mut ws, true, t).shot.is_some() {
                shots += 1;
            }
        }
        // 600 rpm for one second ≈ 10 shots.
        assert!((10..=11).contains(&shots), "{shots}");
        assert_eq!(ws.mags[WeaponKind::Rifle.index()], 30 - shots as u16);
    }

    #[test]
    fn spray_climbs_and_spread_is_deterministic() {
        let (p1, _) = recoil_offset(WeaponKind::Rifle, 1.0);
        let (p8, _) = recoil_offset(WeaponKind::Rifle, 8.0);
        assert!(p8 > p1 * 5.0);
        let mut a = WeaponState::default();
        let mut b = WeaponState::default();
        let sa = fire(&mut a, true, 42).shot.unwrap();
        let sb = fire(&mut b, true, 42).shot.unwrap();
        assert_eq!(sa.dir, sb.dir);
    }

    #[test]
    fn arena_weapons_fire_without_reloading() {
        let mut ws = WeaponState { current: WeaponKind::Rocket, ..Default::default() };
        let mut shots = 0;
        for t in 0..64 * 30 {
            if fire(&mut ws, true, t).shot.is_some() {
                shots += 1;
            }
        }
        assert_eq!(shots, 20, "rocket launcher holds 20 rockets");
        assert_eq!(ws.reload, 0.0);
    }

    #[test]
    fn shock_alt_fire_and_translocator_recall() {
        let mut ws = WeaponState { current: WeaponKind::Shock, ..Default::default() };
        let ev = step_weapon(&mut ws, &WeaponInput { alt: true, ..Default::default() }, Vec3::ZERO, 0.0, 0.0, 0.0, true, false, 1, 1.0 / 64.0);
        assert!(ev.shot.is_some_and(|s| s.alt));
        let mut ws = WeaponState { current: WeaponKind::Translocator, ..Default::default() };
        let throw = fire(&mut ws, true, 1).shot.unwrap();
        assert!(!throw.alt);
        let recall = step_weapon(&mut ws, &WeaponInput { alt: true, ..Default::default() }, Vec3::ZERO, 0.0, 0.0, 0.0, true, false, 2, 1.0 / 64.0);
        assert!(recall.shot.is_some_and(|s| s.alt));
    }

    #[test]
    fn empty_mag_auto_reloads() {
        let mut ws = WeaponState { current: WeaponKind::Pistol, ..Default::default() };
        ws.mags[1] = 0;
        let ev = fire(&mut ws, true, 0);
        assert!(ev.dry_fire && ev.reload_started);
        for t in 0..200 {
            fire(&mut ws, false, t);
        }
        assert_eq!(ws.mags[1], 7);
        assert_eq!(ws.reserves[1], 28);
    }
}
