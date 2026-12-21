//! Secrets. If you're reading this, you found the biggest one.
//!
//! Everything here is client-side and cosmetic: nothing changes gameplay or
//! what the server sees, so eggs work the same on every server, official or not.

use rust_engine::input::{Input, KeyCode};
use rust_engine::renderer::PostSettings;

/// ↑ ↑ ↓ ↓ ← → ← → B A
const KONAMI: [KeyCode; 10] = [
    KeyCode::ArrowUp,
    KeyCode::ArrowUp,
    KeyCode::ArrowDown,
    KeyCode::ArrowDown,
    KeyCode::ArrowLeft,
    KeyCode::ArrowRight,
    KeyCode::ArrowLeft,
    KeyCode::ArrowRight,
    KeyCode::KeyB,
    KeyCode::KeyA,
];

/// Keys that can be part of the code (anything else resets it).
const WATCHED: [KeyCode; 6] = [KeyCode::ArrowUp, KeyCode::ArrowDown, KeyCode::ArrowLeft, KeyCode::ArrowRight, KeyCode::KeyB, KeyCode::KeyA];

/// Follows key presses and fires when the Konami code has been typed.
#[derive(Default)]
pub struct Konami {
    progress: usize,
}

impl Konami {
    /// Feed one key press; true when it completes the code.
    pub fn press(&mut self, key: KeyCode) -> bool {
        if key == KONAMI[self.progress] {
            self.progress += 1;
        } else {
            // "↑ ↑ ↑" still leaves you two ups in.
            self.progress = if key == KONAMI[0] { if self.progress >= 2 { 2 } else { 1 } } else { 0 };
        }
        if self.progress == KONAMI.len() {
            self.progress = 0;
            return true;
        }
        false
    }

    pub fn feed(&mut self, input: &Input) -> bool {
        let mut done = false;
        for k in WATCHED {
            if input.key_pressed(k) {
                done |= self.press(k);
            }
        }
        done
    }
}

/// A calendar date (UTC), without pulling in a date library.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

impl Date {
    pub fn today() -> Self {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        Self::from_days((secs / 86_400) as i64)
    }

    /// Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    pub fn from_days(days: i64) -> Self {
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
        Self { year, month, day }
    }

    /// 0 = Sunday .. 6 = Saturday (Sakamoto's method).
    pub fn weekday(self) -> u32 {
        const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
        let y = if self.month < 3 { self.year - 1 } else { self.year };
        (y + y / 4 - y / 100 + y / 400 + T[self.month as usize - 1] + self.day as i32).rem_euclid(7) as u32
    }
}

/// What the main menu looks like on special days.
pub struct Season {
    pub title: &'static str,
    pub tagline: Option<&'static str>,
    pub snow: bool,
}

pub fn season(d: Date) -> Season {
    let normal = Season { title: "STRAFE", tagline: None, snow: false };
    if d.day == 13 && d.weekday() == 5 {
        return Season { tagline: Some("friday the 13th. the bots are feeling lucky."), snow: matches!(d.month, 12 | 1), ..normal };
    }
    match (d.month, d.day) {
        (2, 29) => Season { tagline: Some("a bonus day. spend it on bonus hops."), ..normal },
        (3, 14) => Season { tagline: Some("happy pi day. 3.14159 jumps per second."), ..normal },
        (5, 4) => Season { tagline: Some("may the strafe be with you"), ..normal },
        (12, 21) => Season { tagline: Some("shortest day of the year. make it a fast one."), snow: true, ..normal },
        (4, 1) => Season { title: "STARFE", tagline: Some("now with 40% more typos"), snow: false },
        (10, 31) => Season { title: "STRAFE", tagline: Some("the bots are wearing costumes. you can't tell."), snow: false },
        (12, 24..=26) => Season { title: "STRAFE", tagline: Some("happy holidays! rockets are on the house"), snow: true },
        (12, 31) | (1, 1) => Season { title: "STRAFE", tagline: Some(if d.month == 12 { "one more round before midnight" } else { "new year, same bhop" }), snow: true },
        (12, _) | (1, _) => Season { snow: true, ..normal },
        _ => normal,
    }
}

/// Replies to cheat codes typed into chat. They are answered locally and
/// never sent, so nobody else sees you trying.
pub fn cheat_reply(text: &str) -> Option<&'static str> {
    let t = text.trim().to_ascii_lowercase();
    let t = t.trim_start_matches(['/', '!']);
    Some(match t {
        "iddqd" => "Degreelessness mode... denied. Try dodging.",
        "idkfa" => "Very happy ammo added. (It isn't.)",
        "idclip" | "noclip" => "You bump into the wall of reality.",
        "sv_cheats 1" => "sv_cheats is locked. The server saw that. (It didn't.)",
        "god" => "There are no gods here. Only strafes.",
        "impulse 101" => "The crowbar is in another castle.",
        "thereisnospoon" | "there is no spoon" => "There is no spoon. There is a railgun.",
        "rosebud" | "motherlode" => "Frags are earned, not bought.",
        "xyzzy" => "Nothing happens.",
        "hello there" => "General Kenobi!",
        "do a barrel roll" => "Press Q twice.",
        "42" => "Yes, but what was the question?",
        "hesoyam" => "Health, armor and $250k. Wrong game, friend.",
        "sudo rm -rf /" | "rm -rf /" => "Nice try. The map is still here.",
        "sudo make me a sandwich" => "Okay.",
        "make me a sandwich" => "What? Make it yourself.",
        "konami" | "up up down down left right left right b a" => "Wrong screen. Try it on the main menu.",
        "the cake is a lie" => "The railgun, however, is very real.",
        "aimbot on" | "wallhack on" => "Cheats enabled: none. Skill enabled: pending.",
        "bhop" => "Hold space. Strafe. Never stop.",
        _ => return None,
    })
}

/// Horizontal speeds (units/second) that earn a shout. The last one is the
/// movement code's hard cap (3500 u/s, like Source's sv_maxvelocity).
const SPEED_TIERS: [(f32, &str); 3] = [(2000.0, "LUDICROUS SPEED!"), (2800.0, "THEY'VE GONE TO PLAID"), (3450.0, "SPEED LIMIT REACHED. PLEASE PULL OVER.")];

/// Announces very high speeds once each, until you slow down again.
#[derive(Default)]
pub struct SpeedEggs {
    reached: usize,
}

impl SpeedEggs {
    pub fn update(&mut self, speed_ups: f32, alive: bool) -> Option<&'static str> {
        if !alive || speed_ups < 900.0 {
            self.reached = 0;
            return None;
        }
        let tier = SPEED_TIERS.iter().take_while(|(s, _)| speed_ups >= *s).count();
        if tier > self.reached {
            self.reached = tier;
            return Some(SPEED_TIERS[tier - 1].1);
        }
        None
    }
}

/// Tricks in the air: long airtime and spinning before you land.
#[derive(Default)]
pub struct AirEggs {
    air_time: f32,
    spin: f32,
    last_yaw: Option<f32>,
    flew: bool,
}

/// Seconds in the air (without touching the ground) that earn a shout.
const AIRTIME: f32 = 6.0;

impl AirEggs {
    /// Call once per movement tick. Returns a shout to show, if any.
    pub fn tick(&mut self, yaw: f32, on_ground: bool, alive: bool, dt: f32) -> Option<&'static str> {
        if !alive {
            *self = Self::default();
            return None;
        }
        let d = self.last_yaw.map_or(0.0, |l| (yaw - l + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI);
        self.last_yaw = Some(yaw);
        if on_ground {
            let turns = self.spin.abs() / std::f32::consts::TAU;
            let landed_in_air = self.air_time > 0.3;
            self.air_time = 0.0;
            self.spin = 0.0;
            self.flew = false;
            if landed_in_air {
                if turns >= 4.9 {
                    return Some("1800! ARE YOU DIZZY YET?");
                } else if turns >= 2.9 {
                    return Some("1080! SICK!");
                }
            }
            return None;
        }
        self.air_time += dt;
        // Big jumps (teleports, respawns) aren't spins.
        if d.abs() < 1.5 {
            self.spin += d;
        }
        if self.air_time >= AIRTIME && !self.flew {
            self.flew = true;
            return Some("FREQUENT FLYER MILES EARNED");
        }
        None
    }

    /// Teleports snap the view: don't count that as spin.
    pub fn snap(&mut self, yaw: f32) {
        self.last_yaw = Some(yaw);
    }
}

/// Snarky lines for bad streaks, and the odd great shot.
#[derive(Default)]
pub struct DeathEggs {
    deaths: u32,
    rocket: u32,
    void: u32,
}

impl DeathEggs {
    /// You died. `cause` is the server's cause for a death without a killer
    /// (None when someone killed you).
    pub fn died(&mut self, cause: Option<&str>) -> Option<&'static str> {
        self.deaths += 1;
        match cause {
            Some(c) if c.contains("own rocket") => self.rocket += 1,
            Some("void") => self.void += 1,
            _ => {}
        }
        if cause.is_some_and(|c| c.contains("own rocket")) && self.rocket == 3 {
            return Some("the rocket launcher is not a pogo stick. (okay, it is.)");
        }
        if cause == Some("void") && self.void == 3 {
            return Some("the void says hi. again.");
        }
        match self.deaths {
            5 => Some("tip: the pointy end goes toward the enemy."),
            10 => Some("respawn speedrun any%: new personal best."),
            _ => None,
        }
    }

    /// You got a kill: the streak of shame is over.
    pub fn killed(&mut self) {
        *self = Self::default();
    }
}

/// Kills that deserve a comment of their own.
pub fn kill_reply(weapon: crate::shared::weapons::WeaponKind, dist: f32) -> Option<&'static str> {
    use crate::shared::weapons::WeaponKind;
    match weapon {
        WeaponKind::Railgun if dist > 90.0 => Some("hello from the other side."),
        WeaponKind::Hammer if dist > 4.0 => Some("how long are your arms?"),
        _ => None,
    }
}

/// Words typed on the main menu (no text field focused).
pub struct Words {
    buf: String,
}

/// The words the menu reacts to.
pub const MENU_WORDS: [&str; 3] = ["snow", "gravity", "disco"];

impl Words {
    pub fn new() -> Self {
        Self { buf: String::new() }
    }

    /// Feed typed characters; returns a word when one was just completed.
    pub fn feed(&mut self, typed: &str) -> Option<&'static str> {
        let mut hit = None;
        for c in typed.chars() {
            if !c.is_ascii_alphabetic() {
                self.buf.clear();
                continue;
            }
            self.buf.push(c.to_ascii_lowercase());
            if self.buf.len() > 16 {
                self.buf.remove(0);
            }
            if let Some(w) = MENU_WORDS.iter().find(|w| self.buf.ends_with(*w)) {
                hit = Some(*w);
                self.buf.clear();
            }
        }
        hit
    }
}

/// A snowflake on the menu (normalized screen coordinates).
struct Flake {
    x: f32,
    y: f32,
    speed: f32,
    size: f32,
    phase: f32,
}

/// Menu secrets: the Konami code, poking the title, seasonal snow.
pub struct MenuEggs {
    pub konami: Konami,
    /// CRT mode (from the Konami code; not saved).
    pub crt: bool,
    pub title_clicks: u32,
    pub season: Season,
    pub words: Words,
    /// Snow falls up ("gravity").
    pub upside_down: bool,
    /// Colorful snow and title ("disco").
    pub disco: bool,
    flakes: Vec<Flake>,
    pub time: f32,
    rng: u32,
}

impl MenuEggs {
    pub fn new() -> Self {
        let season = season(Date::today());
        let mut eggs = Self {
            konami: Konami::default(),
            crt: false,
            title_clicks: 0,
            season,
            words: Words::new(),
            upside_down: false,
            disco: false,
            flakes: Vec::new(),
            time: 0.0,
            rng: crate::shared::random_u32() | 1,
        };
        if eggs.season.snow {
            eggs.set_snow(true);
        }
        eggs
    }

    pub fn snowing(&self) -> bool {
        !self.flakes.is_empty()
    }

    pub fn set_snow(&mut self, on: bool) {
        self.flakes.clear();
        if on {
            for _ in 0..140 {
                let f = self.flake(true);
                self.flakes.push(f);
            }
        }
    }

    /// React to a word typed on the menu; returns the message to show.
    pub fn word(&mut self, w: &str) -> Option<&'static str> {
        Some(match w {
            "snow" => {
                let on = !self.snowing();
                self.set_snow(on);
                if on { "let it snow." } else { "snow cleared. the plows thank you." }
            }
            "gravity" => {
                self.upside_down = !self.upside_down;
                if self.upside_down && !self.snowing() {
                    self.set_snow(true);
                }
                if self.upside_down { "gravity is more of a suggestion anyway." } else { "gravity restored." }
            }
            "disco" => {
                self.disco = !self.disco;
                if self.disco && !self.snowing() {
                    self.set_snow(true);
                }
                if self.disco { "it's 1978 somewhere." } else { "the disco is closed." }
            }
            _ => return None,
        })
    }

    fn rand(&mut self) -> f32 {
        // xorshift32
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng >> 8) as f32 / (1u32 << 24) as f32
    }

    fn flake(&mut self, anywhere: bool) -> Flake {
        Flake { x: self.rand(), y: if anywhere { self.rand() } else { -0.02 }, speed: 0.03 + self.rand() * 0.06, size: 1.0 + self.rand() * 2.5, phase: self.rand() * std::f32::consts::TAU }
    }

    pub fn update(&mut self, dt: f32) {
        self.time += dt;
        for i in 0..self.flakes.len() {
            let f = &mut self.flakes[i];
            f.y += if self.upside_down { -f.speed } else { f.speed } * dt;
            f.x += (self.time * 0.8 + f.phase).sin() * 0.01 * dt;
            if f.y > 1.02 || f.y < -0.03 {
                let mut n = self.flake(false);
                if self.upside_down {
                    n.y = 1.01;
                }
                self.flakes[i] = n;
            }
        }
    }

    pub fn draw_snow(&self, ui: &mut rust_engine::ui::Ui, s: f32) {
        let size = ui.size();
        for f in &self.flakes {
            let d = f.size * s;
            let color = if self.disco {
                let h = self.time * 3.0 + f.phase;
                let c = |o: f32| 0.5 + 0.5 * (h + o).sin();
                [c(0.0), c(2.09), c(4.19), 0.8]
            } else {
                [0.9, 0.93, 1.0, 0.55]
            };
            ui.rect(f.x * size.x, f.y * size.y, d, d, color);
        }
    }

    /// Title color: normal, or a rainbow once you've poked it enough.
    pub fn title_color(&self, normal: [f32; 4]) -> [f32; 4] {
        if self.title_clicks < 10 && !self.crt && !self.disco {
            return normal;
        }
        let h = self.time * 0.6;
        let c = |o: f32| 0.55 + 0.45 * (h + o).sin();
        [c(0.0), c(2.09), c(4.19), 1.0]
    }

    /// What the title says when poked.
    pub fn poke_message(&self) -> Option<&'static str> {
        Some(match self.title_clicks {
            0..=2 => return None,
            3..=5 => "hey.",
            6..=8 => "stop that.",
            9 => "one more and you'll see.",
            10..=14 => "fine. have some colors.",
            15..=29 => "they don't do anything else, you know.",
            30..=49 => "seriously. go play.",
            50..=98 => "...",
            99 => "one more. for real this time.",
            _ => "you clicked the logo 100 times. legend.",
        })
    }

    /// The Konami code's reward: a proper CRT.
    pub fn post(&self, mut p: PostSettings) -> PostSettings {
        if self.crt {
            p.pixel_size = 3;
            p.scanlines = 0.45;
            p.vignette = 0.55;
            p.dither = 0.5;
            p.color_levels = 24;
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn konami_code() {
        let mut k = Konami::default();
        let mut fired = false;
        for key in KONAMI {
            fired = k.press(key);
        }
        assert!(fired);
        // Wrong key in the middle resets.
        for key in &KONAMI[..5] {
            assert!(!k.press(*key));
        }
        assert!(!k.press(KeyCode::KeyB));
        for (i, key) in KONAMI.iter().enumerate() {
            assert_eq!(k.press(*key), i == KONAMI.len() - 1);
        }
        // An extra "up" at the start doesn't break it.
        assert!(!k.press(KeyCode::ArrowUp));
        let mut fired = false;
        for key in KONAMI {
            fired = k.press(key);
        }
        assert!(fired);
    }

    #[test]
    fn dates() {
        assert_eq!(Date::from_days(0), Date { year: 1970, month: 1, day: 1 });
        assert_eq!(Date::from_days(11_016), Date { year: 2000, month: 2, day: 29 });
        assert_eq!(Date::from_days(20_807), Date { year: 2026, month: 12, day: 20 });
        assert_eq!(Date::from_days(20_454), Date { year: 2026, month: 1, day: 1 });
    }

    #[test]
    fn seasons() {
        assert_eq!(season(Date { year: 2027, month: 4, day: 1 }).title, "STARFE");
        assert!(season(Date { year: 2026, month: 12, day: 25 }).snow);
        assert!(season(Date { year: 2026, month: 12, day: 25 }).tagline.is_some());
        let june = season(Date { year: 2026, month: 6, day: 10 });
        assert!(!june.snow && june.tagline.is_none() && june.title == "STRAFE");
    }

    #[test]
    fn weekdays_and_new_days() {
        assert_eq!(Date { year: 2026, month: 12, day: 21 }.weekday(), 1); // Monday
        assert_eq!(Date { year: 1970, month: 1, day: 1 }.weekday(), 4); // Thursday
        assert_eq!(Date { year: 2026, month: 11, day: 13 }.weekday(), 5); // Friday
        assert!(season(Date { year: 2026, month: 11, day: 13 }).tagline.unwrap().contains("13th"));
        assert!(season(Date { year: 2027, month: 5, day: 4 }).tagline.is_some());
        assert!(season(Date { year: 2026, month: 12, day: 21 }).snow);
    }

    #[test]
    fn air_tricks() {
        let dt = 1.0 / 64.0;
        let mut a = AirEggs::default();
        assert_eq!(a.tick(0.0, true, true, dt), None);
        // Three full turns in the air, then land.
        let mut yaw = 0.0f32;
        for _ in 0..64 {
            yaw = (yaw + std::f32::consts::TAU * 3.0 / 64.0).rem_euclid(std::f32::consts::TAU);
            assert_eq!(a.tick(yaw, false, true, dt), None);
        }
        assert_eq!(a.tick(yaw, true, true, dt), Some("1080! SICK!"));
        // A snap (teleport) is not a spin.
        a.tick(0.0, false, true, dt);
        a.snap(3.0);
        for _ in 0..30 {
            a.tick(3.0, false, true, dt);
        }
        assert_eq!(a.tick(3.0, true, true, dt), None);
        // Six seconds of flight, shouted once.
        let shouts = (0..(7.0 / dt) as usize).filter(|_| a.tick(0.0, false, true, dt).is_some()).count();
        assert_eq!(shouts, 1);
    }

    #[test]
    fn death_streaks() {
        let mut d = DeathEggs::default();
        assert_eq!(d.died(Some("blast of their own rocket")), None);
        assert_eq!(d.died(Some("blast of their own rocket")), None);
        assert!(d.died(Some("blast of their own rocket")).unwrap().contains("pogo"));
        assert_eq!(d.died(None), None);
        assert!(d.died(None).unwrap().contains("pointy"));
        d.killed();
        assert_eq!(d.died(Some("void")), None);
    }

    #[test]
    fn menu_words() {
        let mut w = Words::new();
        assert_eq!(w.feed("sn"), None);
        assert_eq!(w.feed("ow"), Some("snow"));
        assert_eq!(w.feed("xxgravity"), Some("gravity"));
        assert_eq!(w.feed("dis co"), None);
        assert_eq!(w.feed("DISCO"), Some("disco"));
        let mut m = MenuEggs::new();
        let had = m.snowing();
        assert!(m.word("snow").is_some());
        assert_eq!(m.snowing(), !had);
    }

    #[test]
    fn cheats_are_answered_locally() {
        assert!(cheat_reply("IDDQD").is_some());
        assert!(cheat_reply("  /noclip ").is_some());
        assert!(cheat_reply("sv_cheats 1").is_some());
        assert!(cheat_reply("gg").is_none());
        assert!(cheat_reply("iddqd please").is_none());
    }

    #[test]
    fn speed_shouts_once_per_run() {
        let mut s = SpeedEggs::default();
        assert_eq!(s.update(1500.0, true), None);
        assert_eq!(s.update(2100.0, true), Some("LUDICROUS SPEED!"));
        assert_eq!(s.update(2200.0, true), None);
        // Jumping straight to the cap shouts only the top tier.
        assert_eq!(s.update(3500.0, true), Some("SPEED LIMIT REACHED. PLEASE PULL OVER."));
        assert_eq!(s.update(3500.0, true), None);
        // Slowing down (or dying) re-arms it.
        assert_eq!(s.update(500.0, true), None);
        assert_eq!(s.update(2900.0, true), Some("THEY'VE GONE TO PLAID"));
        assert_eq!(s.update(3000.0, false), None);
        assert_eq!(s.update(2100.0, true), Some("LUDICROUS SPEED!"));
    }
}
