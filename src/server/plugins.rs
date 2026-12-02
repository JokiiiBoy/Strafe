//! Lua plugins for servers.
//!
//! Every `*.lua` file in the plugins folder (default `plugins/`) is loaded at
//! startup. Plugins register hooks and call into the server through the
//! global `strafe` table:
//!
//! ```lua
//! strafe.on("join", function(p) strafe.say("Welcome, " .. p.name .. "!") end)
//! strafe.on("chat", function(p, text)
//!     if text == "!heal" then strafe.set_health(p.id, 100) return false end
//! end)
//! ```
//!
//! Plugins are sandboxed: no file, OS or network access. See
//! `plugins/README.md` for the full API.

use crate::shared::rules::Team;
use crate::shared::weapons::WeaponKind;
use mlua::{Function, Lua, LuaOptions, MultiValue, RegistryKey, StdLib, Table, Value};
use rust_engine::glam::Vec3;
use std::sync::{Arc, Mutex};

/// Something a plugin asked the server to do. Applied after each hook call.
#[derive(Debug, Clone)]
pub enum Action {
    Say(String),
    Tell(u8, String),
    Banner(String),
    SetHealth(u8, i32),
    SetArmor(u8, i32),
    AddScore(u8, i32),
    Kill(u8),
    Teleport(u8, Vec3),
    SetVelocity(u8, Vec3),
    Kick(u8, String),
    Command(String),
    GiveWeapon(u8, WeaponKind, Option<u16>),
    SetWeapon(u8, WeaponKind),
    StripWeapons(u8),
}

/// Read-only view of the game that plugin functions can query.
#[derive(Debug, Clone, Default)]
pub struct View {
    pub players: Vec<PlayerView>,
    pub map: String,
    pub mode: String,
    pub time: f64,
}

#[derive(Debug, Clone)]
pub struct PlayerView {
    pub id: u8,
    pub name: String,
    pub team: Team,
    pub score: i32,
    pub kills: u16,
    pub deaths: u16,
    pub health: i32,
    pub armor: i32,
    pub alive: bool,
    pub bot: bool,
    pub pos: Vec3,
    pub vel: Vec3,
    pub weapon: WeaponKind,
}

pub fn weapon_by_name(name: &str) -> Option<WeaponKind> {
    let n = name.to_ascii_lowercase();
    WeaponKind::ALL.into_iter().find(|w| {
        let d = w.def();
        d.name.to_ascii_lowercase() == n || d.short.to_ascii_lowercase() == n || format!("{w:?}").to_ascii_lowercase() == n
    })
}

pub struct Plugins {
    lua: Lua,
    actions: Arc<Mutex<Vec<Action>>>,
    view: Arc<Mutex<View>>,
    timers: Arc<Mutex<Vec<(f64, RegistryKey)>>>,
    pub loaded: Vec<String>,
    dir: Option<String>,
    /// Instructions run in the current call (a runaway plugin is stopped).
    steps: Arc<std::sync::atomic::AtomicU32>,
}

/// Lua instructions one plugin call may run before it's stopped, so a buggy
/// plugin (say, an infinite loop) can't freeze the server.
const PLUGIN_BUDGET: u32 = 20_000_000;

const PRELUDE: &str = r#"
strafe = strafe or {}
strafe._hooks = {}
function strafe.on(event, fn)
    local list = strafe._hooks[event]
    if not list then list = {}; strafe._hooks[event] = list end
    table.insert(list, fn)
end
"#;

fn vec_table(lua: &Lua, v: Vec3) -> mlua::Result<Table<'_>> {
    let t = lua.create_table()?;
    t.set("x", v.x)?;
    t.set("y", v.y)?;
    t.set("z", v.z)?;
    Ok(t)
}

pub fn player_table<'lua>(lua: &'lua Lua, p: &PlayerView) -> mlua::Result<Table<'lua>> {
    let t = lua.create_table()?;
    t.set("id", p.id)?;
    t.set("name", p.name.clone())?;
    t.set("team", p.team.name().to_ascii_lowercase())?;
    t.set("score", p.score)?;
    t.set("kills", p.kills)?;
    t.set("deaths", p.deaths)?;
    t.set("health", p.health)?;
    t.set("armor", p.armor)?;
    t.set("alive", p.alive)?;
    t.set("bot", p.bot)?;
    t.set("pos", vec_table(lua, p.pos)?)?;
    t.set("vel", vec_table(lua, p.vel)?)?;
    t.set("weapon", p.weapon.def().name)?;
    Ok(t)
}

impl Plugins {
    pub fn new() -> mlua::Result<Self> {
        let libs = StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8 | StdLib::COROUTINE;
        let lua = Lua::new_with(libs, LuaOptions::new())?;
        let steps = Arc::new(std::sync::atomic::AtomicU32::new(0));
        {
            let s = steps.clone();
            lua.set_hook(mlua::HookTriggers::new().every_nth_instruction(10_000), move |_, _| {
                if s.fetch_add(10_000, std::sync::atomic::Ordering::Relaxed) > PLUGIN_BUDGET {
                    return Err(mlua::Error::RuntimeError("plugin ran too long (infinite loop?)".into()));
                }
                Ok(())
            });
        }
        let actions: Arc<Mutex<Vec<Action>>> = Arc::default();
        let view: Arc<Mutex<View>> = Arc::default();
        let timers: Arc<Mutex<Vec<(f64, RegistryKey)>>> = Arc::default();
        {
            let g = lua.globals();
            // No filesystem access from the base library.
            g.set("dofile", Value::Nil)?;
            g.set("loadfile", Value::Nil)?;
            g.set("print", lua.create_function(|_, msg: MultiValue| {
                let parts: Vec<String> = msg.iter().map(|v| v.to_string().unwrap_or_default()).collect();
                log::info!("[plugin] {}", parts.join(" "));
                Ok(())
            })?)?;
            lua.load(PRELUDE).set_name("prelude").exec()?;
            let s: Table = g.get("strafe")?;

            macro_rules! action {
                ($name:literal, $args:ty, $make:expr) => {{
                    let a = actions.clone();
                    let make = $make;
                    s.set($name, lua.create_function(move |_, args: $args| {
                        a.lock().unwrap().push(make(args));
                        Ok(())
                    })?)?;
                }};
            }
            action!("say", String, Action::Say);
            action!("tell", (u8, String), |(id, t)| Action::Tell(id, t));
            action!("banner", String, Action::Banner);
            action!("set_health", (u8, i32), |(id, h)| Action::SetHealth(id, h));
            action!("set_armor", (u8, i32), |(id, a)| Action::SetArmor(id, a));
            action!("add_score", (u8, i32), |(id, n)| Action::AddScore(id, n));
            action!("kill", u8, Action::Kill);
            action!("teleport", (u8, f32, f32, f32), |(id, x, y, z)| Action::Teleport(id, Vec3::new(x, y, z)));
            action!("set_velocity", (u8, f32, f32, f32), |(id, x, y, z)| Action::SetVelocity(id, Vec3::new(x, y, z)));
            action!("kick", (u8, Option<String>), |(id, r): (u8, Option<String>)| Action::Kick(id, r.unwrap_or_else(|| "kicked".into())));
            action!("command", String, Action::Command);
            action!("set", (String, String), |(k, v)| Action::Command(format!("set {k} {v}")));
            action!("strip_weapons", u8, Action::StripWeapons);
            {
                let a = actions.clone();
                s.set("give_weapon", lua.create_function(move |_, (id, name, ammo): (u8, String, Option<u16>)| {
                    let w = weapon_by_name(&name).ok_or_else(|| mlua::Error::RuntimeError(format!("unknown weapon `{name}`")))?;
                    a.lock().unwrap().push(Action::GiveWeapon(id, w, ammo));
                    Ok(())
                })?)?;
                let a = actions.clone();
                s.set("set_weapon", lua.create_function(move |_, (id, name): (u8, String)| {
                    let w = weapon_by_name(&name).ok_or_else(|| mlua::Error::RuntimeError(format!("unknown weapon `{name}`")))?;
                    a.lock().unwrap().push(Action::SetWeapon(id, w));
                    Ok(())
                })?)?;
            }
            {
                let v = view.clone();
                s.set("players", lua.create_function(move |lua, ()| {
                    let view = v.lock().unwrap();
                    let list = lua.create_table()?;
                    for (i, p) in view.players.iter().enumerate() {
                        list.set(i + 1, player_table(lua, p)?)?;
                    }
                    Ok(list)
                })?)?;
                let v = view.clone();
                s.set("player", lua.create_function(move |lua, id: u8| {
                    let view = v.lock().unwrap();
                    match view.players.iter().find(|p| p.id == id) {
                        Some(p) => Ok(Value::Table(player_table(lua, p)?)),
                        None => Ok(Value::Nil),
                    }
                })?)?;
                let v = view.clone();
                s.set("map", lua.create_function(move |_, ()| Ok(v.lock().unwrap().map.clone()))?)?;
                let v = view.clone();
                s.set("mode", lua.create_function(move |_, ()| Ok(v.lock().unwrap().mode.clone()))?)?;
                let v = view.clone();
                s.set("time", lua.create_function(move |_, ()| Ok(v.lock().unwrap().time))?)?;
                let (v, t) = (view.clone(), timers.clone());
                s.set("after", lua.create_function(move |lua, (secs, f): (f64, Function)| {
                    let due = v.lock().unwrap().time + secs.max(0.0);
                    t.lock().unwrap().push((due, lua.create_registry_value(f)?));
                    Ok(())
                })?)?;
            }
            s.set("log", lua.create_function(|_, msg: String| {
                log::info!("[plugin] {msg}");
                Ok(())
            })?)?;
        }
        Ok(Self { lua, actions, view, timers, loaded: Vec::new(), dir: None, steps })
    }

    /// Load every `*.lua` file in `dir` (sorted by name). Errors are logged.
    pub fn load_dir(&mut self, dir: &str) {
        self.dir = Some(dir.to_string());
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut files: Vec<_> = entries.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "lua")).collect();
        files.sort();
        for path in files {
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            self.steps.store(0, std::sync::atomic::Ordering::Relaxed);
            match std::fs::read_to_string(&path) {
                Ok(code) => match self.lua.load(&code).set_name(&name).exec() {
                    Ok(()) => {
                        log::info!("loaded plugin {name}");
                        self.loaded.push(name);
                    }
                    Err(e) => log::warn!("plugin {name} failed to load: {e}"),
                },
                Err(e) => log::warn!("can't read plugin {name}: {e}"),
            }
        }
    }

    /// Load a plugin from source (for tests and embedding).
    #[allow(dead_code)]
    pub fn load_source(&mut self, name: &str, code: &str) -> mlua::Result<()> {
        self.steps.store(0, std::sync::atomic::Ordering::Relaxed);
        self.lua.load(code).set_name(name).exec()?;
        self.loaded.push(name.to_string());
        Ok(())
    }

    pub fn has_hook(&self, event: &str) -> bool {
        let hooks: mlua::Result<Table> = self.lua.globals().get::<_, Table>("strafe").and_then(|s| s.get("_hooks"));
        hooks.and_then(|h| h.get::<_, Option<Table>>(event)).ok().flatten().is_some_and(|l| l.raw_len() > 0)
    }

    pub fn set_view(&self, view: View) {
        *self.view.lock().unwrap() = view;
    }

    /// Call every handler for `event`. `args` builds the arguments; the
    /// handlers' first return values are collected.
    pub fn emit<'lua>(&'lua self, event: &str, args: impl Fn(&'lua Lua) -> mlua::Result<MultiValue<'lua>>) -> Vec<Value<'lua>> {
        let mut results = Vec::new();
        let Ok(s) = self.lua.globals().get::<_, Table>("strafe") else { return results };
        let Ok(hooks) = s.get::<_, Table>("_hooks") else { return results };
        let Ok(Some(list)) = hooks.get::<_, Option<Table>>(event) else { return results };
        for f in list.sequence_values::<Function>().flatten() {
            let Ok(a) = args(&self.lua) else { continue };
            self.steps.store(0, std::sync::atomic::Ordering::Relaxed);
            match f.call::<_, MultiValue>(a) {
                Ok(r) => results.push(r.into_iter().next().unwrap_or(Value::Nil)),
                Err(e) => log::warn!("plugin hook `{event}` failed: {e}"),
            }
        }
        results
    }

    /// Run timers that are due.
    pub fn run_timers(&self, now: f64) {
        let due: Vec<RegistryKey> = {
            let mut t = self.timers.lock().unwrap();
            let (ready, wait): (Vec<_>, Vec<_>) = t.drain(..).partition(|(at, _)| *at <= now);
            *t = wait;
            ready.into_iter().map(|(_, k)| k).collect()
        };
        for key in due {
            if let Ok(f) = self.lua.registry_value::<Function>(&key) {
                self.steps.store(0, std::sync::atomic::Ordering::Relaxed);
                if let Err(e) = f.call::<_, ()>(()) {
                    log::warn!("plugin timer failed: {e}");
                }
            }
            let _ = self.lua.remove_registry_value(key);
        }
    }

    pub fn take_actions(&self) -> Vec<Action> {
        std::mem::take(&mut *self.actions.lock().unwrap())
    }

    pub fn dir(&self) -> Option<&str> {
        self.dir.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hooks_receive_events_and_queue_actions() {
        let mut p = Plugins::new().unwrap();
        p.load_source(
            "test.lua",
            r#"
            strafe.on("join", function(pl) strafe.say("hi " .. pl.name) end)
            strafe.on("chat", function(pl, text)
                if text == "!heal" then strafe.set_health(pl.id, 100) return false end
            end)
            strafe.on("damage", function(a, v, dmg, weapon) return dmg * 2 end)
            "#,
        )
        .unwrap();
        let pv = PlayerView {
            id: 3,
            name: "bob".into(),
            team: Team::None,
            score: 0,
            kills: 0,
            deaths: 0,
            health: 40,
            armor: 0,
            alive: true,
            bot: false,
            pos: Vec3::ZERO,
            vel: Vec3::ZERO,
            weapon: WeaponKind::Machinegun,
        };
        p.emit("join", |lua| Ok(MultiValue::from_vec(vec![Value::Table(player_table(lua, &pv)?)])));
        let r = p.emit("chat", |lua| {
            Ok(MultiValue::from_vec(vec![Value::Table(player_table(lua, &pv)?), Value::String(lua.create_string("!heal")?)]))
        });
        assert!(matches!(r[0], Value::Boolean(false)));
        let r = p.emit("damage", |_| Ok(MultiValue::from_vec(vec![Value::Integer(1), Value::Integer(3), Value::Number(10.0), Value::Nil])));
        assert!(matches!(r[0], Value::Number(n) if n == 20.0));
        let actions = p.take_actions();
        assert!(matches!(&actions[0], Action::Say(s) if s == "hi bob"));
        assert!(matches!(actions[1], Action::SetHealth(3, 100)));
    }

    #[test]
    fn sandbox_blocks_files_and_os() {
        let mut p = Plugins::new().unwrap();
        assert!(p.load_source("bad.lua", "os.execute('echo hi')").is_err());
        assert!(p.load_source("bad2.lua", "io.open('/etc/passwd')").is_err());
        assert!(p.load_source("bad3.lua", "dofile('/etc/passwd')").is_err());
    }

    #[test]
    fn timers_fire_when_due() {
        let mut p = Plugins::new().unwrap();
        p.load_source("t.lua", "strafe.after(2, function() strafe.say('later') end)").unwrap();
        p.run_timers(1.0);
        assert!(p.take_actions().is_empty());
        p.set_view(View { time: 3.0, ..Default::default() });
        p.run_timers(3.0);
        assert!(matches!(&p.take_actions()[0], Action::Say(s) if s == "later"));
    }

    #[test]
    fn runaway_plugins_are_stopped() {
        let mut p = Plugins::new().unwrap();
        assert!(p.load_source("loop.lua", "while true do end").is_err());
        p.load_source("hook.lua", r#"strafe.on("chat", function() while true do end end)"#).unwrap();
        let started = std::time::Instant::now();
        let r = p.emit("chat", |_| Ok(MultiValue::new()));
        assert!(r.is_empty() && started.elapsed().as_secs() < 5);
    }
}
