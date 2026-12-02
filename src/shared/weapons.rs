//! Weapon definitions and the deterministic weapon state machine.

use rust_engine::glam::Vec3;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WeaponKind {
    Hammer = 0,
    Machinegun = 1,
    Shotgun = 2,
    Flak = 3,
    Rocket = 4,
    Grenade = 5,
    Shock = 6,
    Lightning = 7,
    Railgun = 8,
    Translocator = 9,
}

pub const WEAPON_COUNT: usize = 10;

impl WeaponKind {
    pub const ALL: [WeaponKind; WEAPON_COUNT] = [
        WeaponKind::Hammer,
        WeaponKind::Machinegun,
        WeaponKind::Shotgun,
        WeaponKind::Flak,
        WeaponKind::Rocket,
        WeaponKind::Grenade,
        WeaponKind::Shock,
        WeaponKind::Lightning,
        WeaponKind::Railgun,
        WeaponKind::Translocator,
    ];
    pub fn index(self) -> usize {
        self as usize
    }
    /// Number keys 1-9 follow the arena order; 0 (or T) is the translocator.
    pub fn from_slot(slot: u8) -> Option<Self> {
        match slot {
            1..=9 => Some(Self::ALL[slot as usize - 1]),
            10 => Some(WeaponKind::Translocator),
            _ => None,
        }
    }
    pub fn slot(self) -> u8 {
        self.index() as u8 + 1
    }
    /// The definition in effect on this thread (vanilla, or a mod's table:
    /// see [`set_weapon_table`]).
    pub fn def(self) -> &'static WeaponDef {
        TABLE.with(|t| &t.get()[self.index()])
    }
    /// The built-in weapon whose model, sounds and effects this slot uses.
    pub fn look(self) -> WeaponKind {
        self.def().look.unwrap_or(self)
    }
    pub fn parse(name: &str) -> Option<Self> {
        let n = name.trim().to_ascii_lowercase();
        if let Ok(slot) = n.parse::<u8>() {
            return Self::from_slot(slot);
        }
        let alias = match n.as_str() {
            "rail" => "railgun",
            "mg" => "machinegun",
            "rocket" | "rockets" | "rocketlauncher" => "rocket",
            "grenade" | "grenades" => "grenade",
            "transloc" => "translocator",
            other => other,
        };
        Self::ALL.into_iter().find(|w| format!("{w:?}").to_ascii_lowercase() == alias)
    }
}

/// How a hitscan shot is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Beam {
    None,
    Tracer,
    Shock,
    Lightning,
    Rail,
}

thread_local! {
    /// Weapon table for this thread. The server thread and the client thread
    /// each set the table of the server they run or joined.
    static TABLE: std::cell::Cell<&'static [WeaponDef; WEAPON_COUNT]> = const { std::cell::Cell::new(&WEAPONS) };
}

/// Use a modded weapon table on this thread (`None` or empty = vanilla).
/// The text is a `weapons.cfg` (see [`parse_weapon_table`]).
pub fn set_weapon_table(cfg: Option<&str>) -> anyhow::Result<()> {
    let table: &'static [WeaponDef; WEAPON_COUNT] = match cfg.filter(|c| !c.trim().is_empty()) {
        None => &WEAPONS,
        Some(text) => Box::leak(Box::new(parse_weapon_table(text)?)),
    };
    TABLE.with(|t| t.set(table));
    Ok(())
}

/// Whether this thread uses the vanilla weapons.
pub fn vanilla_weapons() -> bool {
    TABLE.with(|t| std::ptr::eq(t.get(), &WEAPONS))
}

/// Kinds of projectile a weapon can launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProjectileKind {
    Rocket,
    Grenade,
    ShockBall,
    TransDisc,
    /// Glowing, bouncing flak chunk: damages on touch, no splash.
    FlakChunk,
    /// Lobbed flak shell that explodes on impact.
    FlakShell,
}

impl ProjectileKind {
    pub fn params(self) -> ProjectileParams {
        let p = |speed, lift, gravity, bounce, fuse, radius| ProjectileParams { speed, lift, gravity, bounce, fuse, radius };
        match self {
            ProjectileKind::Rocket => p(26.0, 0.0, 0.0, 0.0, 8.0, 0.1),
            ProjectileKind::Grenade => p(18.0, 2.5, 20.0, 0.55, 2.5, 0.12),
            ProjectileKind::ShockBall => p(14.0, 0.0, 0.0, 0.0, 5.0, 0.25),
            // UT-style disc: flies far and flat, skips along the floor.
            ProjectileKind::TransDisc => p(28.0, 3.5, 16.0, 0.45, f32::INFINITY, 0.15),
            ProjectileKind::FlakChunk => p(40.0, 0.0, 8.0, 0.6, 1.1, 0.05),
            ProjectileKind::FlakShell => p(22.0, 4.0, 18.0, 0.0, 4.0, 0.12),
        }
    }
    /// Explosion (damage at the center, radius, knockback) when it detonates.
    pub fn explosion(self) -> Option<Explosion> {
        match self {
            ProjectileKind::Rocket => Some(Explosion { damage: 100.0, radius: 3.6, knockback: 11.0 }),
            ProjectileKind::Grenade => Some(Explosion { damage: 100.0, radius: 3.6, knockback: 9.0 }),
            ProjectileKind::ShockBall => Some(Explosion { damage: 55.0, radius: 1.8, knockback: 5.0 }),
            ProjectileKind::FlakShell => Some(Explosion { damage: 90.0, radius: 3.2, knockback: 9.0 }),
            ProjectileKind::TransDisc | ProjectileKind::FlakChunk => None,
        }
    }
    /// Damage dealt by touching a player (for projectiles without splash).
    pub fn touch_damage(self) -> f32 {
        match self {
            ProjectileKind::FlakChunk => 14.0,
            _ => 0.0,
        }
    }
    pub fn weapon(self) -> WeaponKind {
        match self {
            ProjectileKind::Rocket => WeaponKind::Rocket,
            ProjectileKind::Grenade => WeaponKind::Grenade,
            ProjectileKind::ShockBall => WeaponKind::Shock,
            ProjectileKind::TransDisc => WeaponKind::Translocator,
            ProjectileKind::FlakChunk | ProjectileKind::FlakShell => WeaponKind::Flak,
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

/// Impact hammer: damage and knockback at zero and full charge.
pub const HAMMER_DAMAGE: (f32, f32) = (35.0, 150.0);
pub const HAMMER_PUSH: (f32, f32) = (5.0, 14.0);
/// Velocity given to yourself when you smash the floor or a wall (hammer jump).
pub const HAMMER_JUMP: (f32, f32) = (5.0, 12.5);
/// Seconds to reach full charge.
pub const HAMMER_CHARGE: f32 = 1.0;

/// What the primary fire does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FireMode {
    Hitscan,
    /// Several hitscan pellets in a cone (shotgun).
    Pellets { count: u8, spread: f32 },
    /// One or more projectiles; `fan` spreads them side by side instead of randomly.
    Projectiles { kind: ProjectileKind, count: u8, spread: f32, fan: bool },
    /// Hold to charge, release to smash (impact hammer).
    Melee,
    /// Throw the disc, or teleport to it if it's already out.
    Translocate,
}

/// What right-click does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AltMode {
    None,
    /// Cycle the scope's zoom levels.
    Zoom,
    /// Launch projectiles (with their own fire interval and ammo cost).
    Projectiles { kind: ProjectileKind, count: u8, spread: f32, fan: bool, interval: f32, ammo: u16 },
    /// Translocator: teleport to the disc (UT style).
    Teleport,
}

#[derive(Clone)]
pub struct WeaponDef {
    pub name: &'static str,
    pub short: &'static str,
    pub damage: f32,
    pub headshot_mult: f32,
    /// Damage multiplier per 10 m traveled.
    pub falloff: f32,
    pub fire_interval: f32,
    pub automatic: bool,
    /// Ammo the weapon holds. 0 = needs no ammo (hammer, translocator).
    pub mag: u16,
    /// Spare ammo. Arena weapons have none and never reload.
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
    /// View kick per shot (radians).
    pub recoil: f32,
    /// Movement speed multiplier while holding this weapon.
    pub speed_scale: f32,
    /// Shots continue through players (collaterals!).
    pub penetrates_players: bool,
    /// Meters of wall a shot can go through (wallbangs).
    pub penetration: f32,
    /// Vertical FOV (degrees) for each zoom level; empty = no scope.
    pub zoom_fovs: &'static [f32],
    pub fire: FireMode,
    pub alt: AltMode,
    /// How hitscan shots are drawn.
    pub beam: Beam,
    /// Built-in weapon to borrow the model, sounds and effects from (None = itself).
    pub look: Option<WeaponKind>,
    /// Mod files replacing the model / fire sound (paths inside the mod content).
    pub model_file: Option<&'static str>,
    pub sound_file: Option<&'static str>,
    /// Muzzle point for a custom model (weapon space).
    pub muzzle: Option<[f32; 3]>,
}

const BASE: WeaponDef = WeaponDef {
    name: "",
    short: "",
    damage: 0.0,
    headshot_mult: 1.0,
    falloff: 1.0,
    fire_interval: 0.5,
    automatic: true,
    mag: 0,
    reserve: 0,
    reload_time: 0.0,
    deploy_time: 0.25,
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
    beam: Beam::Tracer,
    look: None,
    model_file: None,
    sound_file: None,
    muzzle: None,
};

pub static WEAPONS: [WeaponDef; WEAPON_COUNT] = [
    WeaponDef {
        name: "Impact Hammer",
        short: "HAMMER",
        damage: HAMMER_DAMAGE.1,
        fire_interval: 0.35,
        deploy_time: 0.2,
        range: 2.3,
        recoil: 0.05,
        fire: FireMode::Melee,
        beam: Beam::None,
        ..BASE
    },
    WeaponDef {
        name: "Machinegun",
        short: "MG",
        damage: 9.0,
        headshot_mult: 1.5,
        fire_interval: 0.09,
        mag: 150,
        range: 250.0,
        base_spread: 0.012,
        move_spread: 0.012,
        air_spread: 0.012,
        recoil: 0.006,
        ..BASE
    },
    WeaponDef {
        name: "Super Shotgun",
        short: "SHOTGUN",
        damage: 6.0,
        fire_interval: 1.0,
        mag: 24,
        deploy_time: 0.28,
        range: 120.0,
        recoil: 0.06,
        fire: FireMode::Pellets { count: 14, spread: 0.075 },
        ..BASE
    },
    WeaponDef {
        name: "Flak Cannon",
        short: "FLAK",
        damage: 14.0,
        fire_interval: 0.9,
        mag: 30,
        deploy_time: 0.3,
        recoil: 0.05,
        speed_scale: 0.95,
        fire: FireMode::Projectiles { kind: ProjectileKind::FlakChunk, count: 8, spread: 0.09, fan: false },
        alt: AltMode::Projectiles { kind: ProjectileKind::FlakShell, count: 1, spread: 0.0, fan: false, interval: 1.0, ammo: 1 },
        ..BASE
    },
    WeaponDef {
        name: "Rocket Launcher",
        short: "ROCKETS",
        damage: 100.0,
        fire_interval: 0.8,
        mag: 24,
        deploy_time: 0.3,
        recoil: 0.03,
        speed_scale: 0.92,
        fire: FireMode::Projectiles { kind: ProjectileKind::Rocket, count: 1, spread: 0.0, fan: false },
        alt: AltMode::Projectiles { kind: ProjectileKind::Rocket, count: 3, spread: 0.07, fan: true, interval: 1.4, ammo: 3 },
        ..BASE
    },
    WeaponDef {
        name: "Grenade Launcher",
        short: "GRENADES",
        damage: 100.0,
        fire_interval: 0.6,
        mag: 25,
        deploy_time: 0.28,
        recoil: 0.02,
        speed_scale: 0.94,
        fire: FireMode::Projectiles { kind: ProjectileKind::Grenade, count: 1, spread: 0.0, fan: false },
        ..BASE
    },
    WeaponDef {
        name: "Shock Rifle",
        short: "SHOCK",
        damage: 45.0,
        fire_interval: 0.7,
        mag: 40,
        deploy_time: 0.28,
        range: 300.0,
        recoil: 0.02,
        speed_scale: 0.95,
        alt: AltMode::Projectiles { kind: ProjectileKind::ShockBall, count: 1, spread: 0.0, fan: false, interval: 0.55, ammo: 1 },
        beam: Beam::Shock,
        ..BASE
    },
    WeaponDef {
        name: "Lightning Gun",
        short: "LIGHTNING",
        damage: 7.0,
        fire_interval: 0.05,
        mag: 150,
        range: 32.0,
        speed_scale: 0.95,
        beam: Beam::Lightning,
        ..BASE
    },
    WeaponDef {
        name: "Railgun",
        short: "RAIL",
        damage: 85.0,
        headshot_mult: 2.0,
        fire_interval: 1.5,
        mag: 15,
        deploy_time: 0.35,
        range: 400.0,
        recoil: 0.05,
        penetrates_players: true,
        penetration: 1.0,
        zoom_fovs: &[30.0, 12.0],
        alt: AltMode::Zoom,
        beam: Beam::Rail,
        ..BASE
    },
    WeaponDef {
        name: "Translocator",
        short: "TRANSLOC",
        fire_interval: 0.25,
        automatic: false,
        deploy_time: 0.12,
        fire: FireMode::Translocate,
        alt: AltMode::Teleport,
        ..BASE
    },
];

/// Deterministic directions for multi-shot weapons (shotgun pellets, flak
/// chunks, rocket fans). Identical on client and server for the same seed.
pub fn spread_dirs(dir: Vec3, count: u8, spread: f32, fan: bool, seed: u32) -> Vec<Vec3> {
    if count <= 1 {
        return vec![dir];
    }
    let right = dir.cross(Vec3::Y).normalize_or(Vec3::X);
    let up = right.cross(dir);
    (0..count as u32)
        .map(|k| {
            if fan {
                let t = k as f32 / (count - 1) as f32 * 2.0 - 1.0;
                return (dir + right * (t * spread)).normalize();
            }
            // First pellet dead center, the rest spread evenly with jitter.
            if k == 0 {
                return dir;
            }
            let a = (k as f32 + rand01(seed, 10 + k) * 0.8) / (count - 1) as f32 * std::f32::consts::TAU;
            let r = spread * (0.35 + 0.65 * rand01(seed, 40 + k).sqrt());
            (dir + right * (a.cos() * r) + up * (a.sin() * r)).normalize()
        })
        .collect()
}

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
    /// Impact hammer charge in seconds (while the trigger is held).
    pub charge: f32,
}

impl Default for WeaponState {
    fn default() -> Self {
        let mut s = Self {
            current: WeaponKind::Machinegun,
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
            charge: 0.0,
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

    /// Arena loadout: impact hammer, machinegun and translocator; everything
    /// else is a pickup.
    pub fn arena_loadout() -> Self {
        let mut s = Self { owned: 0, ..Self::default() };
        for w in [WeaponKind::Hammer, WeaponKind::Machinegun, WeaponKind::Translocator] {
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

/// A shot (or hammer smash) fired this tick.
#[derive(Debug, Clone, Copy)]
pub struct Shot {
    pub weapon: WeaponKind,
    pub origin: Vec3,
    pub dir: Vec3,
    pub scoped: bool,
    /// Right-click fire (shock ball, rocket fan, flak shell, translocate).
    pub alt: bool,
    /// Hammer charge, 0..1 (1 for everything else).
    pub power: f32,
    /// Drives pellet and chunk spread; same on client and server.
    pub seed: u32,
}

impl Shot {
    pub fn new(weapon: WeaponKind, origin: Vec3, dir: Vec3) -> Self {
        Self { weapon, origin, dir, scoped: false, alt: false, power: 1.0, seed: 0 }
    }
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

/// View kick (pitch up, yaw) after `index` quick shots. Arena guns only
/// kick the view a little; there are no spray patterns to learn.
pub fn recoil_offset(kind: WeaponKind, index: f32) -> (f32, f32) {
    (kind.def().recoil * index.min(3.0), 0.0)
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
            ws.charge = 0.0;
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
        AltMode::Projectiles { interval, ammo, .. } => {
            if input.alt && ws.cooldown <= 0.0 && ws.deploy <= 0.0 && ws.mags[i] > 0 {
                ws.mags[i] = ws.mags[i].saturating_sub(ammo);
                ws.cooldown = interval;
                ws.since_shot = 0.0;
                ev.shot = Some(Shot { alt: true, seed, ..Shot::new(ws.current, eye, view_dir(yaw, pitch)) });
            }
        }
        AltMode::Teleport => {
            if input.alt && !ws.alt_held {
                ev.shot = Some(Shot { alt: true, seed, ..Shot::new(ws.current, eye, view_dir(yaw, pitch)) });
            }
        }
        AltMode::None => {}
    }
    ws.alt_held = input.alt;

    if def.fire == FireMode::Melee {
        // Impact hammer: hold to charge, let go to smash.
        let ready = ws.cooldown <= 0.0 && ws.deploy <= 0.0;
        if input.attack && ready {
            ws.charge = (ws.charge + dt).min(HAMMER_CHARGE);
        } else if !input.attack && ws.charge > 0.0 {
            let power = ws.charge / HAMMER_CHARGE;
            ws.charge = 0.0;
            ws.cooldown = def.fire_interval;
            ws.since_shot = 0.0;
            ev.shot = Some(Shot { power, seed, ..Shot::new(ws.current, eye, view_dir(yaw, pitch)) });
        }
        ws.attack_held = input.attack;
        return ev;
    }

    let trigger = input.attack && (def.automatic || !ws.attack_held);
    if trigger && ev.shot.is_none() && ws.cooldown <= 0.0 && ws.deploy <= 0.0 && ws.reload <= 0.0 {
        if def.mag == 0 {
            // The translocator needs no ammo.
            ws.cooldown = def.fire_interval;
            ev.shot = Some(Shot { seed, ..Shot::new(ws.current, eye, view_dir(yaw, pitch)) });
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
            ev.shot = Some(Shot { scoped: ws.zoom > 0, seed, ..Shot::new(ws.current, eye, dir) });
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

impl ProjectileKind {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "rocket" => ProjectileKind::Rocket,
            "grenade" => ProjectileKind::Grenade,
            "shockball" | "ball" => ProjectileKind::ShockBall,
            "disc" | "transdisc" => ProjectileKind::TransDisc,
            "flak" | "flakchunk" | "chunk" => ProjectileKind::FlakChunk,
            "flakshell" | "shell" => ProjectileKind::FlakShell,
            _ => return None,
        })
    }
}

fn leak(s: &str) -> &'static str {
    Box::leak(s.to_string().into_boxed_str())
}

/// Parse a mod's `weapons.cfg`: sections `[slot]` (a built-in weapon name or
/// slot number 1-10) followed by `key = value` lines that change that slot.
/// Anything not mentioned keeps its vanilla value. See MODDING.md.
pub fn parse_weapon_table(text: &str) -> anyhow::Result<[WeaponDef; WEAPON_COUNT]> {
    let mut table: [WeaponDef; WEAPON_COUNT] = WEAPONS.clone();
    let mut current: Option<WeaponKind> = None;
    for (n, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let err = |m: &str| anyhow::anyhow!("weapons.cfg line {}: {m}", n + 1);
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            current = Some(WeaponKind::parse(name).ok_or_else(|| err(&format!("unknown weapon slot `{name}`")))?);
            continue;
        }
        let w = current.ok_or_else(|| err("put settings under a [weapon] section"))?;
        let (key, value) = line.split_once('=').ok_or_else(|| err("expected key = value"))?;
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
        let words: Vec<&str> = value.split_whitespace().collect();
        let num = |s: &str| s.parse::<f32>().map_err(|_| err(&format!("`{s}` is not a number")));
        let one = || words.first().ok_or_else(|| err("missing value")).and_then(|s| num(s));
        let flag = || Ok::<bool, anyhow::Error>(matches!(value.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"));
        let proj = |s: Option<&&str>| s.and_then(|s| ProjectileKind::parse(s)).ok_or_else(|| err("unknown projectile (rocket grenade shockball disc flak flakshell)"));
        let d = &mut table[w.index()];
        match key.as_str() {
            "name" => d.name = leak(&value.chars().take(24).collect::<String>()),
            "short" => d.short = leak(&value.to_ascii_uppercase().chars().take(10).collect::<String>()),
            "damage" => d.damage = one()?.clamp(0.0, 1000.0),
            "headshot" => d.headshot_mult = one()?.clamp(0.0, 10.0),
            "falloff" => d.falloff = one()?.clamp(0.1, 1.0),
            "interval" => d.fire_interval = one()?.clamp(0.02, 10.0),
            "automatic" => d.automatic = flag()?,
            "ammo" => d.mag = one()?.clamp(0.0, 999.0) as u16,
            "deploy" => d.deploy_time = one()?.clamp(0.0, 3.0),
            "range" => d.range = one()?.clamp(1.0, 1000.0),
            "spread" => d.base_spread = one()?.clamp(0.0, 0.5),
            "move_spread" => d.move_spread = one()?.clamp(0.0, 0.5),
            "air_spread" => d.air_spread = one()?.clamp(0.0, 0.5),
            "recoil" => d.recoil = one()?.clamp(0.0, 0.5),
            "speed" => d.speed_scale = one()?.clamp(0.3, 1.5),
            "penetrates_players" => d.penetrates_players = flag()?,
            "penetration" => d.penetration = one()?.clamp(0.0, 5.0),
            "zoom" => {
                let levels: Vec<f32> = if value.eq_ignore_ascii_case("none") {
                    Vec::new()
                } else {
                    words.iter().map(|s| num(s).map(|v| v.clamp(5.0, 90.0))).collect::<Result<_, _>>()?
                };
                d.zoom_fovs = Box::leak(levels.into_boxed_slice());
            }
            "fire" => {
                d.fire = match words.first().map(|s| s.to_ascii_lowercase()).as_deref() {
                    Some("hitscan") => FireMode::Hitscan,
                    Some("melee") => FireMode::Melee,
                    Some("translocate") => FireMode::Translocate,
                    Some("pellets") => FireMode::Pellets {
                        count: num(words.get(1).ok_or_else(|| err("pellets COUNT SPREAD"))?)?.clamp(1.0, 32.0) as u8,
                        spread: num(words.get(2).ok_or_else(|| err("pellets COUNT SPREAD"))?)?.clamp(0.0, 0.5),
                    },
                    Some("projectile") => FireMode::Projectiles {
                        kind: proj(words.get(1))?,
                        count: words.get(2).map_or(Ok(1.0), |s| num(s))?.clamp(1.0, 10.0) as u8,
                        spread: words.get(3).map_or(Ok(0.0), |s| num(s))?.clamp(0.0, 0.5),
                        fan: words.get(4).is_some_and(|s| s.eq_ignore_ascii_case("fan")),
                    },
                    _ => return Err(err("fire = hitscan | pellets N SPREAD | projectile KIND [COUNT SPREAD fan] | melee | translocate")),
                }
            }
            "alt" => {
                d.alt = match words.first().map(|s| s.to_ascii_lowercase()).as_deref() {
                    Some("none") => AltMode::None,
                    Some("zoom") => AltMode::Zoom,
                    Some("teleport") | Some("recall") => AltMode::Teleport,
                    Some("projectile") => AltMode::Projectiles {
                        kind: proj(words.get(1))?,
                        count: words.get(2).map_or(Ok(1.0), |s| num(s))?.clamp(1.0, 10.0) as u8,
                        spread: words.get(3).map_or(Ok(0.0), |s| num(s))?.clamp(0.0, 0.5),
                        interval: words.get(4).map_or(Ok(0.6), |s| num(s))?.clamp(0.02, 10.0),
                        ammo: words.get(5).map_or(Ok(1.0), |s| num(s))?.clamp(0.0, 99.0) as u16,
                        fan: words.get(6).is_some_and(|s| s.eq_ignore_ascii_case("fan")),
                    },
                    _ => return Err(err("alt = none | zoom | teleport | projectile KIND [COUNT SPREAD INTERVAL AMMO fan]")),
                }
            }
            "beam" => {
                d.beam = match value.to_ascii_lowercase().as_str() {
                    "none" => Beam::None,
                    "tracer" => Beam::Tracer,
                    "shock" => Beam::Shock,
                    "lightning" => Beam::Lightning,
                    "rail" => Beam::Rail,
                    _ => return Err(err("beam = none | tracer | shock | lightning | rail")),
                }
            }
            "look" => d.look = Some(WeaponKind::parse(value).ok_or_else(|| err("look = a built-in weapon name"))?),
            "model" => d.model_file = Some(leak(value)),
            "sound" => d.sound_file = Some(leak(value)),
            "muzzle" => {
                let v: Vec<f32> = words.iter().map(|s| num(s)).collect::<Result<_, _>>()?;
                anyhow::ensure!(v.len() == 3, err("muzzle = x y z"));
                d.muzzle = Some([v[0], v[1], v[2]]);
            }
            other => return Err(err(&format!("unknown setting `{other}`"))),
        }
    }
    Ok(table)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fire(ws: &mut WeaponState, attack: bool, seed: u32) -> WeaponEvents {
        step_weapon(ws, &WeaponInput { attack, ..Default::default() }, Vec3::ZERO, 0.0, 0.0, 0.0, true, false, seed, 1.0 / 64.0)
    }

    #[test]
    fn machinegun_fires_at_its_rate() {
        let mut ws = WeaponState::default();
        let mut shots = 0;
        for t in 0..64 {
            if fire(&mut ws, true, t).shot.is_some() {
                shots += 1;
            }
        }
        // One shot every 0.09 s for a second ≈ 11-12 shots.
        assert!((11..=12).contains(&shots), "{shots}");
        assert_eq!(ws.mags[WeaponKind::Machinegun.index()], 150 - shots as u16);
    }

    #[test]
    fn spread_is_deterministic() {
        let mut a = WeaponState::default();
        let mut b = WeaponState::default();
        let sa = fire(&mut a, true, 42).shot.unwrap();
        let sb = fire(&mut b, true, 42).shot.unwrap();
        assert_eq!(sa.dir, sb.dir);
        let p1 = spread_dirs(Vec3::NEG_Z, 14, 0.075, false, 7);
        let p2 = spread_dirs(Vec3::NEG_Z, 14, 0.075, false, 7);
        assert_eq!(p1, p2);
        assert_eq!(p1.len(), 14);
        assert!(p1.iter().all(|d| d.dot(Vec3::NEG_Z) > 0.99));
        assert!(p1.iter().skip(1).all(|d| d.dot(Vec3::NEG_Z) < 0.99999), "pellets spread out");
        let fan = spread_dirs(Vec3::NEG_Z, 3, 0.07, true, 0);
        assert!(fan[0].x < 0.0 && fan[1] == Vec3::NEG_Z && fan[2].x > 0.0);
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
        assert_eq!(shots, 24, "rocket launcher holds 24 rockets");
        assert_eq!(ws.reload, 0.0);
    }

    #[test]
    fn alt_fires_and_translocator_recall() {
        let alt = |ws: &mut WeaponState, seed| {
            step_weapon(ws, &WeaponInput { alt: true, ..Default::default() }, Vec3::ZERO, 0.0, 0.0, 0.0, true, false, seed, 1.0 / 64.0)
        };
        let mut ws = WeaponState { current: WeaponKind::Shock, ..Default::default() };
        assert!(alt(&mut ws, 1).shot.is_some_and(|s| s.alt));
        // The rocket fan costs three rockets.
        let mut ws = WeaponState { current: WeaponKind::Rocket, ..Default::default() };
        assert!(alt(&mut ws, 1).shot.is_some_and(|s| s.alt));
        assert_eq!(ws.mags[WeaponKind::Rocket.index()], 21);
        let mut ws = WeaponState { current: WeaponKind::Translocator, ..Default::default() };
        let throw = fire(&mut ws, true, 1).shot.unwrap();
        assert!(!throw.alt);
        assert!(alt(&mut ws, 2).shot.is_some_and(|s| s.alt));
    }

    #[test]
    fn hammer_charges_while_held() {
        let mut ws = WeaponState { current: WeaponKind::Hammer, ..Default::default() };
        for t in 0..32 {
            assert!(fire(&mut ws, true, t).shot.is_none(), "holding only charges");
        }
        let shot = fire(&mut ws, false, 99).shot.expect("release smashes");
        assert!((shot.power - 0.5).abs() < 0.05, "{}", shot.power);
        for t in 0..200 {
            fire(&mut ws, true, t);
        }
        let shot = fire(&mut ws, false, 99).shot.unwrap();
        assert_eq!(shot.power, 1.0, "charge caps out");
    }

    #[test]
    fn slots_map_to_weapons() {
        for w in WeaponKind::ALL {
            assert_eq!(WeaponKind::from_slot(w.slot()), Some(w));
        }
        assert_eq!(WeaponKind::from_slot(10), Some(WeaponKind::Translocator));
    }

    #[test]
    fn weapons_cfg_redefines_slots() {
        let t = parse_weapon_table(
            "[machinegun]\nname = Pulse Rifle\ndamage = 14 # comment\nbeam = shock\nlook = shock\n\n[6]\nfire = projectile grenade 3 0.09 fan\nzoom = 40 20\n",
        )
        .unwrap();
        let mg = &t[WeaponKind::Machinegun.index()];
        assert_eq!((mg.name, mg.damage, mg.beam, mg.look), ("Pulse Rifle", 14.0, Beam::Shock, Some(WeaponKind::Shock)));
        assert_eq!(t[WeaponKind::Grenade.index()].fire, FireMode::Projectiles { kind: ProjectileKind::Grenade, count: 3, spread: 0.09, fan: true });
        assert_eq!(t[WeaponKind::Grenade.index()].zoom_fovs, &[40.0, 20.0]);
        assert_eq!(t[WeaponKind::Railgun.index()].damage, 85.0, "untouched slots stay vanilla");
        // Silly values are clamped, mistakes are reported with a line number.
        assert_eq!(parse_weapon_table("[rail]\ndamage = 99999").unwrap()[8].damage, 1000.0);
        let err = parse_weapon_table("[rail]\ndamage = lots").err().unwrap().to_string();
        assert!(err.contains("line 2"), "{err}");
        assert!(parse_weapon_table("damage = 5").is_err(), "needs a section");
        assert!(parse_weapon_table("[bfg]\n").is_err(), "unknown slot");
        assert!(parse_weapon_table("[rail]\nwallhack = 1").is_err(), "unknown key");
    }

    #[test]
    fn weapon_table_is_per_thread() {
        std::thread::spawn(|| {
            set_weapon_table(Some("[hammer]\nname = Big Stick")).unwrap();
            assert_eq!(WeaponKind::Hammer.def().name, "Big Stick");
            assert!(!vanilla_weapons());
            set_weapon_table(None).unwrap();
            assert!(vanilla_weapons());
        })
        .join()
        .unwrap();
        assert_eq!(WeaponKind::Hammer.def().name, "Impact Hammer");
    }
}
