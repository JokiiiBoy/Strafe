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
}

/// What the main menu looks like on special days.
pub struct Season {
    pub title: &'static str,
    pub tagline: Option<&'static str>,
    pub snow: bool,
}

pub fn season(d: Date) -> Season {
    let normal = Season { title: "STRAFE", tagline: None, snow: false };
    match (d.month, d.day) {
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
    flakes: Vec<Flake>,
    pub time: f32,
    rng: u32,
}

impl MenuEggs {
    pub fn new() -> Self {
        let season = season(Date::today());
        let mut eggs = Self { konami: Konami::default(), crt: false, title_clicks: 0, season, flakes: Vec::new(), time: 0.0, rng: crate::shared::random_u32() | 1 };
        if eggs.season.snow {
            for _ in 0..140 {
                let f = eggs.flake(true);
                eggs.flakes.push(f);
            }
        }
        eggs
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
            f.y += f.speed * dt;
            f.x += (self.time * 0.8 + f.phase).sin() * 0.01 * dt;
            if f.y > 1.02 {
                self.flakes[i] = self.flake(false);
            }
        }
    }

    pub fn draw_snow(&self, ui: &mut rust_engine::ui::Ui, s: f32) {
        let size = ui.size();
        for f in &self.flakes {
            let d = f.size * s;
            ui.rect(f.x * size.x, f.y * size.y, d, d, [0.9, 0.93, 1.0, 0.55]);
        }
    }

    /// Title color: normal, or a rainbow once you've poked it enough.
    pub fn title_color(&self, normal: [f32; 4]) -> [f32; 4] {
        if self.title_clicks < 10 && !self.crt {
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
