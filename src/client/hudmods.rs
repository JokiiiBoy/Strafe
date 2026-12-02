//! Client-side HUD mods: Lua scripts in `~/.config/strafe/hud/` that can
//! hide parts of the built-in HUD and draw their own. They only see your own
//! player's information (no positions of others), so they can't be used to
//! cheat, and they run sandboxed (no files, no OS). See MODDING.md.
//!
//! ```lua
//! hud.hide("crosshair")
//! hud.on("draw", function(v, ui)
//!     ui.rect(ui.width() / 2 - 2, ui.height() / 2 - 2, 4, 4, 0.2, 1, 0.4, 1)
//!     ui.text(20, 20, 14, v.health .. " HP", 1, 1, 1, 1)
//! end)
//! ```

use mlua::{Function, HookTriggers, Lua, LuaOptions, StdLib, Table, Value};
use rust_engine::ui::Ui;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// Built-in HUD parts a mod can hide.
pub const ELEMENTS: &[&str] = &["crosshair", "status", "inventory", "speedometer", "timer", "feed", "hitmarker", "damage"];

/// Lua instructions a HUD mod may run per frame before it's stopped.
const BUDGET: u32 = 200_000;

/// Lua arguments of `ui.text(x, y, size, text, r, g, b, a)` (color optional).
type TextArgs = (f32, f32, f32, String, Option<f32>, Option<f32>, Option<f32>, Option<f32>);

enum Cmd {
    Rect([f32; 4], [f32; 4]),
    Text(f32, f32, f32, String, [f32; 4]),
}

/// What HUD mods are told about you each frame.
pub struct HudInfo<'a> {
    pub health: i32,
    pub armor: i32,
    pub ammo: u16,
    pub weapon: &'a str,
    pub slot: u8,
    pub speed: f32,
    pub alive: bool,
    pub kills: u16,
    pub deaths: u16,
    pub score: i32,
    pub time_left: f32,
    pub zoom: u8,
    pub fps: f32,
    pub ping: f32,
    pub mode: &'a str,
}

pub struct HudMods {
    lua: Lua,
    cmds: Arc<Mutex<Vec<Cmd>>>,
    hidden: Arc<Mutex<Vec<String>>>,
    steps: Arc<AtomicU32>,
    pub loaded: Vec<String>,
    /// Draw callbacks that failed (disabled until the next reload).
    failed: bool,
}

pub fn hud_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("strafe").join("hud"))
}

impl HudMods {
    pub fn new() -> mlua::Result<Self> {
        let lua = Lua::new_with(StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8, LuaOptions::new())?;
        let cmds: Arc<Mutex<Vec<Cmd>>> = Arc::default();
        let hidden: Arc<Mutex<Vec<String>>> = Arc::default();
        let steps = Arc::new(AtomicU32::new(0));
        {
            let s = steps.clone();
            lua.set_hook(HookTriggers::new().every_nth_instruction(1000), move |_, _| {
                if s.fetch_add(1000, Ordering::Relaxed) > BUDGET {
                    return Err(mlua::Error::RuntimeError("HUD mod took too long (infinite loop?)".into()));
                }
                Ok(())
            });
        }
        let g = lua.globals();
        g.set("dofile", Value::Nil)?;
        g.set("loadfile", Value::Nil)?;
        g.set("load", Value::Nil)?;
        g.set("print", lua.create_function(|_, msg: mlua::MultiValue| {
            let parts: Vec<String> = msg.iter().map(|v| v.to_string().unwrap_or_default()).collect();
            log::info!("[hud] {}", parts.join(" "));
            Ok(())
        })?)?;
        let hud = lua.create_table()?;
        let h = hidden.clone();
        hud.set("hide", lua.create_function(move |_, name: String| {
            if !ELEMENTS.contains(&name.as_str()) {
                return Err(mlua::Error::RuntimeError(format!("unknown HUD element `{name}` (one of: {})", ELEMENTS.join(", "))));
            }
            h.lock().unwrap().push(name);
            Ok(())
        })?)?;
        hud.set("handlers", lua.create_table()?)?;
        g.set("hud", hud)?;
        lua.load(
            r#"function hud.on(event, fn)
                   assert(event == "draw", "HUD mods only have the draw event")
                   table.insert(hud.handlers, fn)
               end"#,
        )
        .set_name("hud")
        .exec()?;
        let ui = lua.create_table()?;
        let c = cmds.clone();
        ui.set("rect", lua.create_function(move |_, (x, y, w, h, r, gg, b, a): (f32, f32, f32, f32, f32, f32, f32, Option<f32>)| {
            let mut c = c.lock().unwrap();
            if c.len() < 2000 {
                c.push(Cmd::Rect([x, y, w, h], [r, gg, b, a.unwrap_or(1.0)]));
            }
            Ok(())
        })?)?;
        let c = cmds.clone();
        ui.set("text", lua.create_function(move |_, (x, y, size, text, r, gg, b, a): TextArgs| {
            let mut c = c.lock().unwrap();
            if c.len() < 2000 {
                let text: String = text.chars().take(200).collect();
                c.push(Cmd::Text(x, y, size.clamp(4.0, 96.0), text, [r.unwrap_or(1.0), gg.unwrap_or(1.0), b.unwrap_or(1.0), a.unwrap_or(1.0)]));
            }
            Ok(())
        })?)?;
        g.set("ui", ui)?;
        drop(g);
        Ok(Self { lua, cmds, hidden, steps, loaded: Vec::new(), failed: false })
    }

    /// Load every `*.lua` in the HUD folder.
    pub fn load_dir(&mut self, dir: &std::path::Path) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut files: Vec<PathBuf> = entries.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "lua")).collect();
        files.sort();
        for path in files {
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            match std::fs::read_to_string(&path).map_err(mlua::Error::external).and_then(|code| self.load_source(&name, &code)) {
                Ok(()) => log::info!("loaded HUD mod {name}"),
                Err(e) => log::warn!("HUD mod {name}: {e}"),
            }
        }
    }

    pub fn load_source(&mut self, name: &str, code: &str) -> mlua::Result<()> {
        self.steps.store(0, Ordering::Relaxed);
        self.lua.load(code).set_name(name).exec()?;
        self.loaded.push(name.to_string());
        Ok(())
    }

    #[cfg(test)]
    pub fn hidden(&self, element: &str) -> bool {
        self.hidden.lock().unwrap().iter().any(|h| h == element)
    }

    /// Every hidden built-in element.
    pub fn hidden_list(&self) -> Vec<String> {
        self.hidden.lock().unwrap().clone()
    }

    /// Run the draw handlers and draw what they asked for.
    pub fn draw(&mut self, ui: &mut Ui, info: &HudInfo) {
        if self.failed || self.loaded.is_empty() {
            return;
        }
        let size = ui.size();
        let result = (|| -> mlua::Result<()> {
            let g = self.lua.globals();
            let ui_t: Table = g.get("ui")?;
            let (w, h) = (size.x, size.y);
            ui_t.set("width", self.lua.create_function(move |_, ()| Ok(w))?)?;
            ui_t.set("height", self.lua.create_function(move |_, ()| Ok(h))?)?;
            let v = self.lua.create_table()?;
            v.set("health", info.health)?;
            v.set("armor", info.armor)?;
            v.set("ammo", info.ammo)?;
            v.set("weapon", info.weapon)?;
            v.set("slot", info.slot)?;
            v.set("speed", info.speed)?;
            v.set("alive", info.alive)?;
            v.set("kills", info.kills)?;
            v.set("deaths", info.deaths)?;
            v.set("score", info.score)?;
            v.set("time_left", info.time_left)?;
            v.set("zoom", info.zoom)?;
            v.set("fps", info.fps)?;
            v.set("ping", info.ping)?;
            v.set("mode", info.mode)?;
            let hud: Table = g.get("hud")?;
            let handlers: Table = hud.get("handlers")?;
            self.steps.store(0, Ordering::Relaxed);
            for f in handlers.sequence_values::<Function>() {
                f?.call::<_, ()>((v.clone(), ui_t.clone()))?;
            }
            Ok(())
        })();
        if let Err(e) = result {
            log::warn!("HUD mod error (HUD mods disabled until restart): {e}");
            self.failed = true;
        }
        for cmd in self.cmds.lock().unwrap().drain(..) {
            match cmd {
                Cmd::Rect([x, y, w, h], c) => ui.rect(x, y, w, h, c),
                Cmd::Text(x, y, size, text, c) => {
                    ui.text_shadow(x, y, size, c, &text);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_mods_hide_and_stay_sandboxed() {
        let mut m = HudMods::new().unwrap();
        m.load_source("t.lua", r#"hud.hide("crosshair") hud.on("draw", function(v, ui) ui.text(1, 2, 12, "hp " .. v.health) end)"#).unwrap();
        assert!(m.hidden("crosshair") && !m.hidden("feed"));
        assert!(m.load_source("bad.lua", r#"hud.hide("wallhack")"#).is_err());
        assert!(m.load_source("io.lua", "io.open('/etc/passwd')").is_err(), "no io library");
        assert!(m.load_source("os.lua", "os.execute('ls')").is_err(), "no os library");
        assert!(m.load_source("loop.lua", "while true do end").is_err(), "infinite loops are stopped");
    }
}
