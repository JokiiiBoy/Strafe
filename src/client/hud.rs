//! Heads-up display.

use super::visuals::player_color;
use crate::shared::protocol::{tricks, NetPlayer, RoundInfo};
use crate::shared::rules::{GameMode, RoundPhase, Team};
use crate::shared::weapons::WeaponKind;
use rust_engine::glam::Vec3;
use rust_engine::ui::{Color, Ui};

pub struct KillFeedEntry {
    pub killer: String,
    pub killer_id: u8,
    pub victim: String,
    pub victim_id: u8,
    pub killer_color: [f32; 3],
    pub victim_color: [f32; 3],
    pub weapon: WeaponKind,
    pub tricks: u16,
    pub info: Option<String>,
    pub age: f32,
}

#[derive(Default)]
pub struct HudState {
    pub feed: Vec<KillFeedEntry>,
    pub hitmarker: f32,
    pub hitmarker_head: bool,
    pub damage_flash: f32,
    /// Blue-white flash after translocating (1 -> 0).
    pub teleport_flash: f32,
    /// Where recent damage came from (attacker position, fade 1..0).
    pub damage_from: Vec<(Vec3, f32)>,
    pub popup: Option<(String, String, f32)>,
    pub banner: Option<(String, f32)>,
    pub killed_by: Option<String>,
    pub speed_color: f32,
}

impl HudState {
    pub fn update(&mut self, dt: f32) {
        for e in &mut self.feed {
            e.age += dt;
        }
        self.feed.retain(|e| e.age < 6.0);
        if self.feed.len() > 6 {
            self.feed.remove(0);
        }
        self.hitmarker = (self.hitmarker - dt).max(0.0);
        self.damage_flash = (self.damage_flash - dt * 1.5).max(0.0);
        self.teleport_flash = (self.teleport_flash - dt * 4.0).max(0.0);
        for d in &mut self.damage_from {
            d.1 -= dt * 0.7;
        }
        self.damage_from.retain(|d| d.1 > 0.0);
        if self.damage_from.len() > 6 {
            self.damage_from.remove(0);
        }
        if let Some(p) = &mut self.popup {
            p.2 -= dt;
            if p.2 <= 0.0 {
                self.popup = None;
            }
        }
        if let Some(b) = &mut self.banner {
            b.1 -= dt;
            if b.1 <= 0.0 {
                self.banner = None;
            }
        }
    }
}

/// Everything the HUD needs to know this frame.
pub struct HudView<'a> {
    pub my_id: u8,
    /// Camera position and yaw (for the damage direction markers).
    pub eye: Vec3,
    pub yaw: f32,
    /// Built-in parts hidden by HUD mods.
    pub hidden: &'a [String],
    pub alive: bool,
    pub health: i32,
    pub armor: i32,
    pub weapon: WeaponKind,
    pub mag: u16,
    pub reserve: u16,
    pub reloading: bool,
    /// Every weapon's state, for the inventory row and the hammer meter.
    pub inventory: &'a crate::shared::weapons::WeaponState,
    pub zoom: u8,
    pub spread_px: f32,
    pub speed_ups: f32,
    pub respawn_in: f32,
    pub players: &'a [NetPlayer],
    pub show_scores: bool,
    pub fps: f32,
    pub ping: f32,
    pub time_left: f32,
    pub status: Option<String>,
    pub paused: bool,
    pub mode: GameMode,
    pub round: RoundInfo,
    pub team_scores: [i32; 2],
    pub frag_limit: u16,
    pub my_team: Team,
    pub spectating: Option<String>,
    pub server_name: String,
}

/// Color for a player: team color in team modes, personal color otherwise.
pub fn color_for(mode: GameMode, team: Team, id: u8) -> [f32; 3] {
    if mode.is_team() && team != Team::None {
        team.color()
    } else {
        player_color(id)
    }
}

const CROSSHAIR: Color = [0.95, 0.88, 0.7, 0.9];
/// Gold status-bar numbers.
const AMBER: Color = [1.0, 0.74, 0.28, 0.95];
const LOW: Color = [1.0, 0.25, 0.15, 0.95];

fn with_alpha(c: [f32; 3], a: f32) -> Color {
    [c[0], c[1], c[2], a]
}

/// Verb phrase for a kill message, varied per weapon.
fn obituary(e: &KillFeedEntry) -> &'static str {
    let pick = (e.killer.len() + e.victim.len() + e.tricks as usize) % 2;
    match (e.weapon.look(), pick) {
        (WeaponKind::Hammer, 0) => "was pulped by",
        (WeaponKind::Hammer, _) => "got hammered by",
        (WeaponKind::Machinegun, 0) => "was perforated by",
        (WeaponKind::Machinegun, _) => "was riddled by",
        (WeaponKind::Shotgun, 0) => "ate both barrels of",
        (WeaponKind::Shotgun, _) => "was turned to mince by",
        (WeaponKind::Flak, 0) => "was shredded by",
        (WeaponKind::Flak, _) => "caught hot flak from",
        (WeaponKind::Railgun, 0) => "was railed by",
        (WeaponKind::Railgun, _) => "was skewered by",
        (WeaponKind::Rocket, 0) => "was blown up by",
        (WeaponKind::Rocket, _) => "ate a rocket from",
        (WeaponKind::Grenade, 0) => "tripped on a grenade from",
        (WeaponKind::Grenade, _) => "rode a grenade from",
        (WeaponKind::Shock, 0) => "was shocked by",
        (WeaponKind::Shock, _) => "got zapped by",
        (WeaponKind::Lightning, 0) => "was electrocuted by",
        (WeaponKind::Lightning, _) => "was fried by",
        (WeaponKind::Translocator, _) => "was telefragged by",
    }
}

/// An 8x8 pixel-art face that gets bloodier as health drops.
fn draw_face(ui: &mut Ui, x: f32, y: f32, px: f32, health: i32) {
    const FACE: [&str; 8] = ["..hhhh..", ".hssssh.", "hssssssh", "seesseess", "ssssnsss", "ssmmmmss", ".ssssss.", "..ssss.."];
    let blood = if health > 66 { 0 } else if health > 33 { 1 } else { 2 };
    for (row, line) in FACE.iter().enumerate() {
        for (col, ch) in line.chars().take(8).enumerate() {
            let mut c = match ch {
                'h' => [0.28, 0.2, 0.12, 1.0],
                's' => [0.86, 0.66, 0.5, 1.0],
                'e' => if health > 33 { [0.1, 0.1, 0.1, 1.0] } else { [0.5, 0.1, 0.1, 1.0] },
                'n' => [0.7, 0.5, 0.38, 1.0],
                'm' => if health > 66 { [0.5, 0.25, 0.2, 1.0] } else { [0.25, 0.08, 0.06, 1.0] },
                _ => continue,
            };
            let stain = ((row * 7 + col * 13) % 5) as i32;
            if ch == 's' && stain < blood {
                c = [0.55, 0.06, 0.04, 1.0];
            }
            ui.rect(x + col as f32 * px, y + row as f32 * px, px, px, c);
        }
    }
    ui.rect_outline(x - px * 0.5, y - px * 0.5, px * 9.0, px * 9.0, px * 0.4, [0.45, 0.33, 0.2, 1.0]);
}

/// Diagonal line made of small squares (for the hitmarker).
#[allow(clippy::too_many_arguments)]
fn diag(ui: &mut Ui, x: f32, y: f32, dx: f32, dy: f32, len: f32, t: f32, color: Color) {
    let steps = (len / (t * 0.6)).max(1.0) as i32;
    for i in 0..steps {
        let f = i as f32 / steps as f32 * len;
        ui.rect(x + dx * f - t * 0.5, y + dy * f - t * 0.5, t, t, color);
    }
}

pub fn draw(ui: &mut Ui, hud: &HudState, v: &HudView) {
    // HUD mods can hide built-in parts.
    let hide = |e: &str| v.hidden.iter().any(|h| h == e);
    let size = ui.size();
    let (w, h) = (size.x, size.y);
    let s = (h / 720.0).max(0.6);
    let (cx, cy) = (w * 0.5, h * 0.5);

    if let Some(status) = &v.status {
        ui.rect(0.0, 0.0, w, h, [0.05, 0.06, 0.09, 0.85]);
        ui.text_centered(cx, cy - 60.0 * s, 48.0 * s, [1.0, 0.55, 0.2, 1.0], "STRAFE");
        ui.text_centered(cx, cy + 10.0 * s, 16.0 * s, [0.9, 0.9, 0.9, 1.0], status);
        return;
    }

    // ---- scope or crosshair ----
    if v.alive && v.zoom > 0 && !v.weapon.def().zoom_fovs.is_empty() {
        let r = h * 0.46;
        let black = [0.0, 0.0, 0.0, 1.0];
        ui.rect(0.0, 0.0, w, cy - r, black);
        ui.rect(0.0, cy + r, w, h - (cy + r), black);
        let step = 2.0;
        let mut y = cy - r;
        while y < cy + r {
            let dy = (y + step * 0.5 - cy) / r;
            let half = r * (1.0 - dy * dy).max(0.0).sqrt();
            ui.rect(0.0, y, cx - half, step, black);
            ui.rect(cx + half, y, w - (cx + half), step, black);
            y += step;
        }
        ui.rect(cx - r, cy - 0.5 * s, 2.0 * r, 1.0 * s.max(1.0), black);
        ui.rect(cx - 0.5 * s, cy - r, 1.0 * s.max(1.0), 2.0 * r, black);
    } else if v.alive && !hide("crosshair") {
        let gap = 4.0 * s + v.spread_px;
        let len = 7.0 * s;
        let t = (2.0 * s).round().max(1.0);
        let outline = [0.0, 0.0, 0.0, 0.6];
        for (x, y, ww, hh) in [
            (cx - gap - len, cy - t * 0.5, len, t),
            (cx + gap, cy - t * 0.5, len, t),
            (cx - t * 0.5, cy - gap - len, t, len),
            (cx - t * 0.5, cy + gap, t, len),
        ] {
            ui.rect(x - 1.0, y - 1.0, ww + 2.0, hh + 2.0, outline);
            ui.rect(x, y, ww, hh, CROSSHAIR);
        }
    }

    // ---- damage direction: red arcs around the crosshair pointing at attackers ----
    if v.alive && !hide("damage") {
        let fwd = Vec3::new(v.yaw.sin(), 0.0, -v.yaw.cos());
        let right = Vec3::new(v.yaw.cos(), 0.0, v.yaw.sin());
        let radius = 110.0 * s;
        for &(from, a) in &hud.damage_from {
            let rel = from - v.eye;
            let angle = rel.dot(right).atan2(rel.dot(fwd));
            for k in -3i32..=3 {
                let t = angle + k as f32 * 0.07;
                let fade = a.min(1.0) * (1.0 - k.abs() as f32 * 0.18);
                let (px, py) = (cx + t.sin() * radius, cy - t.cos() * radius);
                let sz = 7.0 * s;
                ui.rect(px - sz * 0.5, py - sz * 0.5, sz, sz, [1.0, 0.15, 0.1, 0.85 * fade]);
            }
        }
    }

    // ---- hitmarker ----
    if hud.hitmarker > 0.0 && !hide("hitmarker") {
        let a = (hud.hitmarker / 0.25).min(1.0);
        let c = if hud.hitmarker_head { [1.0, 0.25, 0.2, a] } else { [1.0, 1.0, 1.0, a] };
        let (o, l, t) = (6.0 * s, 9.0 * s, 2.0 * s);
        diag(ui, cx - o, cy - o, -0.707, -0.707, l, t, c);
        diag(ui, cx + o, cy - o, 0.707, -0.707, l, t, c);
        diag(ui, cx - o, cy + o, -0.707, 0.707, l, t, c);
        diag(ui, cx + o, cy + o, 0.707, 0.707, l, t, c);
    }

    // ---- translocation flash ----
    if hud.teleport_flash > 0.0 {
        let a = hud.teleport_flash * hud.teleport_flash * 0.4;
        ui.rect(0.0, 0.0, w, h, [0.6, 0.85, 1.0, a]);
    }

    // ---- damage flash ----
    if hud.damage_flash > 0.0 && !hide("damage") {
        let a = hud.damage_flash.min(1.0) * 0.45;
        let b = 40.0 * s;
        for i in 0..4 {
            let f = 1.0 - i as f32 / 4.0;
            let c = [0.8, 0.0, 0.0, a * f * 0.5];
            let o = i as f32 * b * 0.5;
            ui.rect(0.0, o, w, b * 0.5, c);
            ui.rect(0.0, h - o - b * 0.5, w, b * 0.5, c);
            ui.rect(o, 0.0, b * 0.5, h, c);
            ui.rect(w - o - b * 0.5, 0.0, b * 0.5, h, c);
        }
    }

    let panel = [0.0, 0.0, 0.0, 0.45];
    // ---- status bar: brown stone bar with face, health and ammo ----
    let bar_h = 58.0 * s;
    let by = h - bar_h;
    if !hide("status") {
        ui.rect(0.0, by, w, bar_h, [0.17, 0.12, 0.08, 0.96]);
        ui.rect(0.0, by, w, 3.0 * s, [0.45, 0.33, 0.2, 1.0]);
        ui.rect(0.0, by + 3.0 * s, w, 2.0 * s, [0.08, 0.05, 0.03, 1.0]);
        for i in 0..((w / (64.0 * s)) as i32 + 1) {
            // Riveted panel seams.
            let x = i as f32 * 64.0 * s;
            ui.rect(x, by + 5.0 * s, 2.0 * s, bar_h, [0.1, 0.07, 0.05, 0.8]);
            ui.rect(x + 6.0 * s, by + 10.0 * s, 3.0 * s, 3.0 * s, [0.5, 0.4, 0.28, 0.9]);
        }
        if v.alive {
            let fx = cx - 150.0 * s;
            draw_face(ui, fx, by + 9.0 * s, 5.0 * s, v.health);
            if v.armor > 0 {
                // Armor: a little shield and the number, left of the face.
                let ax0 = fx - 120.0 * s;
                let col = if v.armor > 100 { [1.0, 0.45, 0.25, 0.95] } else { [0.95, 0.8, 0.35, 0.95] };
                ui.rect(ax0, by + 17.0 * s, 16.0 * s, 18.0 * s, col);
                ui.rect(ax0 + 3.0 * s, by + 35.0 * s, 10.0 * s, 4.0 * s, col);
                ui.rect(ax0 + 4.0 * s, by + 21.0 * s, 8.0 * s, 10.0 * s, [0.17, 0.12, 0.08, 1.0]);
                ui.text_shadow(ax0 + 22.0 * s, by + 18.0 * s, 24.0 * s, col, &format!("{}", v.armor));
            }
            let hc = if v.health > 25 { AMBER } else { LOW };
            ui.text_shadow(fx + 52.0 * s, by + 14.0 * s, 32.0 * s, hc, &format!("{:>3}", v.health.max(0)));

            let def = v.weapon.def();
            let ax = cx + 70.0 * s;
            ui.text_shadow(ax, by + 10.0 * s, 10.0 * s, [0.75, 0.6, 0.4, 1.0], def.short);
            if def.mag > 0 {
                let ammo_color = if v.mag == 0 { LOW } else { AMBER };
                let mag = if v.reloading { " --".to_string() } else { format!("{:>3}", v.mag) };
                ui.text_shadow(ax, by + 22.0 * s, 28.0 * s, ammo_color, &mag);
                if def.reserve > 0 {
                    ui.text_shadow(ax + 100.0 * s, by + 30.0 * s, 16.0 * s, [0.75, 0.6, 0.4, 1.0], &format!("/{}", v.reserve));
                }
            }
            if !hide("inventory") {
                // Quake-style inventory: a box per weapon, lit if owned.
                let inv = v.inventory;
                let slot_w = 22.0 * s;
                let ix = cx + 190.0 * s;
                for (k, wk) in crate::shared::weapons::WeaponKind::ALL.iter().enumerate() {
                    let x = ix + k as f32 * (slot_w + 3.0 * s);
                    let owned = inv.owns(*wk);
                    let empty = wk.def().mag > 0 && inv.mags[wk.index()] == 0;
                    let current = *wk == v.weapon;
                    let bg = if current { [0.55, 0.38, 0.16, 1.0] } else { [0.1, 0.07, 0.05, 0.9] };
                    ui.rect(x, by + 14.0 * s, slot_w, 26.0 * s, bg);
                    ui.rect_outline(x, by + 14.0 * s, slot_w, 26.0 * s, 1.0 * s, [0.45, 0.33, 0.2, 1.0]);
                    let col = if !owned { [0.3, 0.24, 0.18, 0.8] } else if empty { LOW } else { AMBER };
                    let label = if *wk == crate::shared::weapons::WeaponKind::Translocator { "0".to_string() } else { wk.slot().to_string() };
                    ui.text_centered(x + slot_w * 0.5, by + 19.0 * s, 10.0 * s, col, &label);
                    if owned && wk.def().mag > 0 {
                        let frac = inv.mags[wk.index()] as f32 / wk.def().mag as f32;
                        ui.rect(x + 2.0 * s, by + 34.0 * s, (slot_w - 4.0 * s) * frac.min(1.0), 3.0 * s, col);
                    }
                }
            }
            // Impact hammer charge meter under the crosshair.
            if v.weapon.def().fire == crate::shared::weapons::FireMode::Melee && v.inventory.charge > 0.0 {
                let frac = v.inventory.charge / crate::shared::weapons::HAMMER_CHARGE;
                let (mw, mh) = (80.0 * s, 6.0 * s);
                ui.rect(cx - mw * 0.5, cy + 30.0 * s, mw, mh, [0.0, 0.0, 0.0, 0.6]);
                let col = if frac >= 1.0 { [1.0, 0.3, 0.15, 0.95] } else { AMBER };
                ui.rect(cx - mw * 0.5, cy + 30.0 * s, mw * frac, mh, col);
            }
            if v.mode.is_team() && v.my_team != Team::None {
                let c = v.my_team.color();
                ui.rect(16.0 * s, by + 18.0 * s, 24.0 * s, 24.0 * s, [c[0] * 0.7, c[1] * 0.7, c[2] * 0.7, 1.0]);
                ui.rect_outline(16.0 * s, by + 18.0 * s, 24.0 * s, 24.0 * s, 2.0 * s, [0.45, 0.33, 0.2, 1.0]);
            }
            if v.reloading {
                ui.text_centered(cx, cy + 40.0 * s, 14.0 * s, AMBER, "RELOADING");
            }
        }

    }
    // ---- speedometer (bottom center) ----
    if !hide("speedometer") {
        let sc = hud.speed_color;
        let speed_col = if sc > 0.0 { [0.4, 1.0, 0.5, 0.95] } else if sc < 0.0 { [1.0, 0.45, 0.4, 0.95] } else { AMBER };
        ui.text_centered(cx, h - bar_h - 34.0 * s, 18.0 * s, speed_col, &format!("{:.0}", v.speed_ups));
        ui.text_centered(cx, h - bar_h - 14.0 * s, 8.0 * s, [AMBER[0], AMBER[1], AMBER[2], 0.7], "UPS");

    }
    // ---- top center: timer and team scores ----
    let mins = (v.time_left.max(0.0) / 60.0) as u32;
    let secs = v.time_left.max(0.0) as u32 % 60;
    let clock = format!("{mins}:{secs:02}");
    if !hide("timer") {
        ui.text_centered(cx, 15.0 * s, 18.0 * s, AMBER, &clock);
    }
    if v.mode.is_team() {
        let (left, right, sub) = match v.mode {
            GameMode::Rounds => (
                v.round.wins[0].to_string(),
                v.round.wins[1].to_string(),
                format!("{} ALIVE {}", v.round.alive[0], v.round.alive[1]),
            ),
            _ => (v.team_scores[0].to_string(), v.team_scores[1].to_string(), format!("FIRST TO {}", v.frag_limit)),
        };
        let red = Team::Red.color();
        let blue = Team::Blue.color();
        ui.rect(cx - 120.0 * s, 8.0 * s, 70.0 * s, 30.0 * s, [red[0] * 0.5, red[1] * 0.5, red[2] * 0.5, 0.8]);
        ui.rect(cx + 50.0 * s, 8.0 * s, 70.0 * s, 30.0 * s, [blue[0] * 0.5, blue[1] * 0.5, blue[2] * 0.5, 0.8]);
        ui.text_centered(cx - 85.0 * s, 14.0 * s, 18.0 * s, [1.0; 4], &left);
        ui.text_centered(cx + 85.0 * s, 14.0 * s, 18.0 * s, [1.0; 4], &right);
        ui.text_centered(cx, 44.0 * s, 10.0 * s, [0.85, 0.85, 0.85, 0.9], &sub);
    }
    if v.mode == GameMode::Rounds {
        match v.round.phase {
            RoundPhase::Warmup => ui.text_centered(cx, 62.0 * s, 12.0 * s, [1.0, 0.85, 0.4, 1.0], "WARMUP - waiting for players on both teams"),
            RoundPhase::Freeze => {
                ui.text_centered(cx, h * 0.3, 16.0 * s, [1.0; 4], &format!("ROUND {}", v.round.round));
                ui.text_centered(cx, h * 0.3 + 26.0 * s, 34.0 * s, [1.0, 0.75, 0.2, 1.0], &format!("{:.0}", v.time_left.ceil()));
            }
            _ => {}
        }
    }
    if v.mode.is_team() && v.my_team != Team::None && v.alive {
        let c = v.my_team.color();
        ui.rect(16.0 * s, h - 72.0 * s, 170.0 * s, 4.0 * s, [c[0], c[1], c[2], 1.0]);
    }
    ui.text_shadow(10.0 * s, 10.0 * s, 10.0 * s, [0.8, 0.8, 0.8, 0.8], &format!("{:.0} FPS  {:.0} MS", v.fps, v.ping));

    // ---- obituaries (top left, old-school console style) ----
    let fs = 11.0 * s;
    let mut y = 30.0 * s;
    let tan = [0.85, 0.72, 0.5];
    for e in hud.feed.iter().filter(|_| !hide("feed")) {
        let fade = (6.0 - e.age).clamp(0.0, 1.0);
        let mut x = 10.0 * s;
        if e.info.is_none() && (e.killer_id == v.my_id || e.victim_id == v.my_id) {
            ui.text_shadow(2.0 * s, y, fs, [1.0, 0.35, 0.2, fade], ">");
        }
        match &e.info {
            Some(text) if e.victim.is_empty() => {
                ui.text_shadow(x, y, fs, with_alpha(tan, fade), text);
            }
            Some(text) => {
                x += ui.text_shadow(x, y, fs, with_alpha(e.victim_color, fade), &e.victim);
                ui.text_shadow(x, y, fs, with_alpha(tan, fade), &format!(" {text}"));
            }
            None => {
                x += ui.text_shadow(x, y, fs, with_alpha(e.victim_color, fade), &e.victim);
                x += ui.text_shadow(x, y, fs, with_alpha(tan, fade), &format!(" {} ", obituary(e)));
                x += ui.text_shadow(x, y, fs, with_alpha(e.killer_color, fade), &e.killer);
                let tr = tricks::names(e.tricks);
                if !tr.is_empty() {
                    ui.text_shadow(x, y, fs, [1.0, 0.8, 0.25, fade], &format!("  {}", tr.join(" ")));
                }
            }
        }
        y += fs + 6.0 * s;
    }

    // ---- trick popup ----
    if let Some((title, sub, t)) = &hud.popup {
        let a = (*t).min(1.0);
        ui.text_centered(cx, h * 0.28, 30.0 * s, [1.0, 0.75, 0.15, a], title);
        ui.text_centered(cx, h * 0.28 + 40.0 * s, 18.0 * s, [1.0, 1.0, 1.0, a], sub);
    }
    if let Some((text, t)) = &hud.banner {
        let a = t.min(1.0);
        ui.rect(0.0, h * 0.18, w, 50.0 * s, [0.0, 0.0, 0.0, 0.5 * a]);
        ui.text_centered(cx, h * 0.18 + 15.0 * s, 20.0 * s, [1.0, 0.9, 0.4, a], text);
    }

    // ---- death screen / spectating ----
    if !v.alive && !v.paused {
        if let Some(name) = &v.spectating {
            ui.rect(cx - 160.0 * s, h - 120.0 * s, 320.0 * s, 44.0 * s, panel);
            ui.text_centered(cx, h - 114.0 * s, 14.0 * s, [1.0; 4], &format!("SPECTATING {name}"));
            ui.text_centered(cx, h - 94.0 * s, 10.0 * s, [0.8, 0.8, 0.8, 1.0], "click for next player - you play next round");
        } else {
            let msg = hud.killed_by.clone().unwrap_or_else(|| "You died".to_string());
            ui.text_centered(cx, cy - 20.0 * s, 20.0 * s, [1.0, 0.4, 0.35, 1.0], &msg);
            let sub = if v.respawn_in < 0.0 { "You'll play next round".to_string() } else { format!("Respawning in {:.1}", v.respawn_in) };
            ui.text_centered(cx, cy + 14.0 * s, 14.0 * s, [0.9, 0.9, 0.9, 1.0], &sub);
        }
    }

    // ---- scoreboard ----
    if v.show_scores {
        let mut rows: Vec<&NetPlayer> = v.players.iter().collect();
        rows.sort_by(|a, b| a.team.index().cmp(&b.team.index()).then(b.score.cmp(&a.score)).then(b.kills.cmp(&a.kills)));
        let row_h = 24.0 * s;
        let bw = 640.0 * s;
        let headers = if v.mode.is_team() { 2.0 } else { 0.0 };
        let bh = row_h * (rows.len() as f32 + 2.5 + headers) + 10.0 * s;
        let (x0, y0) = (cx - bw * 0.5, cy - bh * 0.5);
        ui.rect(x0, y0, bw, bh, [0.03, 0.04, 0.06, 0.88]);
        let fs = 12.0 * s;
        ui.text(x0 + 20.0 * s, y0 + 10.0 * s, fs, [1.0, 0.6, 0.25, 1.0], &format!("{}  -  {}", v.server_name, v.mode.title()));
        let hdr = [0.6, 0.6, 0.65, 1.0];
        let cols = [x0 + 20.0 * s, x0 + 320.0 * s, x0 + 420.0 * s, x0 + 490.0 * s, x0 + 560.0 * s];
        let mut ry = y0 + row_h * 1.3;
        for (x, t) in cols.iter().zip(["PLAYER", "SCORE", "K", "D", "PING"]) {
            ui.text(*x, ry, fs, hdr, t);
        }
        ry += row_h;
        let mut last_team = None;
        for p in rows {
            if v.mode.is_team() && last_team != Some(p.team) {
                last_team = Some(p.team);
                let c = p.team.color();
                let total = if v.mode == GameMode::Rounds { v.round.wins[p.team.index()] as i32 } else { v.team_scores[p.team.index()] };
                ui.rect(x0 + 6.0 * s, ry - 4.0 * s, bw - 12.0 * s, row_h - 2.0 * s, [c[0] * 0.35, c[1] * 0.35, c[2] * 0.35, 0.9]);
                ui.text(cols[0], ry, fs, [c[0], c[1], c[2], 1.0], &format!("{} TEAM", p.team.name()));
                ui.text(cols[1], ry, fs, [1.0; 4], &total.to_string());
                ry += row_h;
            }
            if p.id == v.my_id {
                ui.rect(x0 + 6.0 * s, ry - 5.0 * s, bw - 12.0 * s, row_h, [1.0, 1.0, 1.0, 0.08]);
            }
            let c = color_for(v.mode, p.team, p.id);
            let name = if p.bot { format!("{} (BOT)", p.name) } else { p.name.clone() };
            let alive_a = if p.alive { 1.0 } else { 0.45 };
            ui.rect(cols[0] - 12.0 * s, ry, 6.0 * s, fs, with_alpha(c, 1.0));
            ui.text(cols[0], ry, fs, [1.0, 1.0, 1.0, alive_a], &name);
            ui.text(cols[1], ry, fs, [1.0, 0.85, 0.3, 1.0], &format!("{}", p.score));
            ui.text(cols[2], ry, fs, [1.0; 4], &format!("{}", p.kills));
            ui.text(cols[3], ry, fs, [1.0; 4], &format!("{}", p.deaths));
            let ping = if p.bot { "BOT".to_string() } else { format!("{}", p.ping) };
            ui.text(cols[4], ry, fs, [0.8, 0.8, 0.8, 1.0], &ping);
            ry += row_h;
        }
    }
}
