//! Authoritative game server: simulates every player from their commands,
//! runs the game mode (deathmatch, team deathmatch, team rounds), does
//! lag-compensated hit detection with wall penetration, scoring and
//! trickshot detection, and broadcasts snapshots.

pub mod anticheat;
pub mod bots;
pub mod config;
pub mod master;
pub mod mods;
pub mod plugins;

use crate::shared::ballistics::trace_bullet;
use crate::shared::map::Map;
use crate::shared::movement::MoveState;
use crate::shared::player::{freeze_cmd, ray_player, simulate, PlayerState, UserCmd};
use crate::shared::protocol::{
    tricks, ClientMsg, GameEvent, NetPlayer, OwnState, RoundInfo, ServerInfo, ServerMsg, Snapshot,
};
use crate::shared::rules::{GameMode, RoundPhase, Team};
use crate::shared::projectile::{advance, Detonation, ProjState};
use crate::shared::protocol::{Announcement, NetProjectile};
use crate::shared::official::{Certificate, OfficialProof};
use crate::shared::demo::{DemoPlayer, DemoRecord, DemoWriter, DEMO_VERSION};
use mods::ModSet;
use crate::shared::weapons::{
    spread_dirs, AltMode, Explosion, FireMode, ProjectileKind, Shot, WeaponKind, WeaponState, HAMMER_DAMAGE, HAMMER_PUSH, SHOCK_COMBO,
};
use crate::shared::{MAX_PLAYERS, PROTOCOL_ID, PROTOCOL_VERSION, TICK_DT, TICK_RATE};
use bots::Bot;
pub use config::{Loadout, ServerConfig};
use mlua::{Lua, MultiValue, Value};
use plugins::{player_table, Action, PlayerView, Plugins, View};
use crate::shared::map::ItemKind;
use rust_engine::glam::{Vec2, Vec3};
use rust_engine::net::NetSocket;
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// (id, feet position, ducked, alive) recorded each tick for lag compensation.
type HistoryEntry = (u8, Vec3, bool, bool);

const RESPAWN_TIME: f32 = 2.0;
const SPAWN_PROTECTION: f32 = 1.5;
const ROUND_END_TIME: f32 = 4.0;
const TIMEOUT_TICKS: u32 = TICK_RATE * 10;
const MAX_LAG_COMP: f32 = 0.25;
const HISTORY_TICKS: usize = TICK_RATE as usize;

struct Player {
    id: u8,
    name: String,
    addr: Option<SocketAddr>,
    bot: Option<Bot>,
    team: Team,
    state: PlayerState,
    pending: VecDeque<UserCmd>,
    last_cmd: u32,
    last_heard: u32,
    ack_event: u32,
    client_time: f64,
    ping: u16,
    kills: u16,
    deaths: u16,
    score: i32,
    respawn: f32,
    /// (cmd seq, yaw delta) for 360 detection.
    yaw_history: VecDeque<(u32, f32)>,
    last_yaw: f32,
    scoped_time: f32,
    /// Seconds of spawn protection left (ends early when shooting).
    protected: f32,
    /// Fractional lava damage not yet applied.
    burn: f32,
    /// Seconds until this player may chat again.
    chat_wait: f32,
    /// Fractional decay of health above 100 (mega health).
    overheal: f32,
    /// Kills in quick succession (multi-kills) and when the last one was (server tick).
    multi: u8,
    last_kill: u32,
    /// Kills since this player last died.
    spree: u16,
    /// Who last hurt or knocked us, with what, and when (tick): falling into
    /// the void or lava soon after counts as their kill.
    last_hit: Option<(u8, WeaponKind, u32)>,
    /// Mod content chunks this player may still request this tick.
    download_budget: u16,
    /// Commands this player may still run (one per tick: no speedhacks).
    cmd_credit: f32,
    aim: anticheat::AimStats,
    /// Last tick each enemy was visible to this player (wallhack culling).
    seen: Vec<(u8, u32)>,
}

/// A rocket, grenade, shock ball or translocator disc in flight.
struct Projectile {
    id: u16,
    owner: u8,
    team: Team,
    s: ProjState,
}

struct Round {
    phase: RoundPhase,
    timer: f32,
    number: u16,
    wins: [u16; 2],
}

pub struct Server {
    socket: Option<NetSocket>,
    pub map: Map,
    pub cfg: ServerConfig,
    tick: u32,
    players: Vec<Player>,
    events: VecDeque<(u32, u32, GameEvent)>,
    next_event: u32,
    history: VecDeque<(u32, Vec<HistoryEntry>)>,
    rng: u32,
    time_left: f32,
    round: Round,
    team_scores: [i32; 2],
    /// Whether anyone has scored a kill yet this match.
    first_blood: bool,
    quit: bool,
    projectiles: Vec<Projectile>,
    next_projectile: u16,
    /// Respawn countdown per map item (0 = available).
    items: Vec<f32>,
    plugins: Option<Plugins>,
    /// Enabled mods (maps, scripts, weapons, client content).
    pub mods: ModSet,
    bans: anticheat::BanList,
    /// Demo of the current match being recorded.
    demo: Option<DemoWriter>,
    /// Certificate and server key when this is an official server.
    official: Option<(Certificate, ed25519_dalek::SigningKey)>,
    /// Movement settings clients were last told about.
    sent_cfg: crate::shared::movement::MoveConfig,
    clock: f64,
    second: f32,
}

/// A plugin hook's return value.
#[derive(Debug, Clone, PartialEq)]
pub enum Ret {
    Nil,
    Bool(bool),
    Num(f64),
    Str(String),
}

/// Ray vs sphere: distance along the (normalized) ray, if it hits.
fn ray_sphere(origin: Vec3, dir: Vec3, center: Vec3, radius: f32) -> Option<f32> {
    let oc = origin - center;
    let b = oc.dot(dir);
    let c = oc.length_squared() - radius * radius;
    let disc = b * b - c;
    if disc < 0.0 {
        return None;
    }
    let t = -b - disc.sqrt();
    (t >= 0.0).then_some(t)
}

fn wrap_angle(a: f32) -> f32 {
    (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

impl Server {
    /// Create a server. With `bind = false` no socket is opened (for tests).
    pub fn new(mut cfg: ServerConfig, bind: bool) -> anyhow::Result<Self> {
        let official = load_official(&mut cfg)?;
        let mods = ModSet::load(&cfg.mods_dir, &cfg.mods)?;
        if !mods.is_empty() {
            log::info!("mods: {}", mods.loaded.join(", "));
        }
        // This thread (the server's) uses the mods' weapons.
        crate::shared::weapons::set_weapon_table(Some(&mods.weapons))?;
        if let Some(name) = cfg.map_name.clone() {
            cfg.map_source = match mods.map(&name) {
                Some(src) => src.to_string(),
                None => crate::shared::map::map_source(&name)?,
            };
        }
        for m in &cfg.rotation {
            anyhow::ensure!(mods.map(m).is_some() || crate::shared::map::map_source(m).is_ok(), "rotation: unknown map `{m}`");
        }
        let map = Map::parse(&cfg.map_source)?;
        let socket = if bind { Some(NetSocket::bind(("0.0.0.0", cfg.port), PROTOCOL_ID)?) } else { None };
        let mut server = Self {
            socket,
            map,
            time_left: cfg.match_time,
            cfg,
            tick: 0,
            players: Vec::new(),
            events: VecDeque::new(),
            next_event: 1,
            history: VecDeque::new(),
            rng: 0x1234_5678,
            round: Round { phase: RoundPhase::Warmup, timer: 0.0, number: 0, wins: [0; 2] },
            team_scores: [0; 2],
            first_blood: false,
            quit: false,
            projectiles: Vec::new(),
            next_projectile: 1,
            items: Vec::new(),
            plugins: None,
            sent_cfg: crate::shared::movement::MoveConfig::default(),
            clock: 0.0,
            second: 0.0,
            bans: anticheat::BanList::default(),
            mods,
            official,
            demo: None,
        };
        server.start_demo();
        server.bans = anticheat::BanList::load(&server.cfg.bans);
        server.items = vec![0.0; server.map.items.len()];
        server.sent_cfg = server.cfg.move_cfg;
        server.load_plugins();
        server.set_bot_count(server.cfg.bots);
        Ok(server)
    }

    #[allow(dead_code)]
    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.socket.as_ref().and_then(|s| s.local_addr().ok())
    }

    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        self.rng as f32 / u32::MAX as f32
    }

    fn free_id(&self) -> Option<u8> {
        (1..=MAX_PLAYERS as u8).find(|id| !self.players.iter().any(|p| p.id == *id))
    }

    fn humans(&self) -> usize {
        self.players.iter().filter(|p| p.bot.is_none()).count()
    }

    fn team_count(&self, team: Team) -> usize {
        self.players.iter().filter(|p| p.team == team).count()
    }

    fn smaller_team(&self) -> Team {
        let (r, b) = (self.team_count(Team::Red), self.team_count(Team::Blue));
        if r < b || (r == b && self.rng.is_multiple_of(2)) {
            Team::Red
        } else {
            Team::Blue
        }
    }

    fn push_event(&mut self, e: GameEvent) {
        if let Some(d) = &mut self.demo {
            d.write(&DemoRecord::Event { tick: self.tick, event: e.clone() });
        }
        self.events.push_back((self.next_event, self.tick, e));
        self.next_event += 1;
    }

    /// Start recording a new demo (one per match) if demos are on.
    fn start_demo(&mut self) {
        self.demo = None;
        if self.cfg.demos.is_empty() {
            return;
        }
        let started = anticheat::now_unix();
        let map: String = self.map.name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
        let path = format!("{}/{started}_{map}.dem", self.cfg.demos);
        match DemoWriter::create(&path) {
            Ok(mut w) => {
                w.write(&DemoRecord::Header { version: DEMO_VERSION, server: self.cfg.name.clone(), map: self.cfg.map_source.clone(), mode: self.cfg.mode, started });
                log::info!("recording demo {path}");
                self.demo = Some(w);
            }
            Err(e) => log::warn!("can't record demo {path}: {e}"),
        }
    }

    fn record_demo_frame(&mut self) {
        let Some(d) = &mut self.demo else { return };
        d.names(self.players.iter().map(|p| (p.id, p.name.clone(), p.team, p.bot.is_some())).collect());
        let players = self
            .players
            .iter()
            .map(|p| DemoPlayer {
                id: p.id,
                pos: p.state.mv.pos,
                vel: p.state.mv.vel,
                yaw: p.state.yaw,
                pitch: p.state.pitch,
                ducked: p.state.mv.ducked,
                on_ground: p.state.mv.on_ground,
                alive: p.state.alive,
                weapon: p.state.weapon.current,
                health: p.state.health.clamp(-999, 999) as i16,
            })
            .collect();
        d.write(&DemoRecord::Frame { tick: self.tick, players });
    }

    fn info(&mut self, text: String) {
        log::info!("{text}");
        self.push_event(GameEvent::Info { text });
    }

    #[allow(dead_code)]
    pub fn player_count(&self) -> usize {
        self.players.len()
    }

    #[allow(dead_code)]
    pub fn total_kills(&self) -> u32 {
        self.players.iter().map(|p| p.kills as u32).sum()
    }

    // ------------------------------------------------------------ plugins

    fn load_plugins(&mut self) {
        self.plugins = None;
        if self.cfg.plugins.is_empty() && self.mods.script_dirs.is_empty() {
            return;
        }
        match Plugins::new() {
            Ok(mut p) => {
                if !self.cfg.plugins.is_empty() {
                    p.load_dir(&self.cfg.plugins);
                }
                // Mod scripts (game modes) use the plugin API too.
                for dir in &self.mods.script_dirs {
                    p.load_dir(dir);
                }
                if !p.loaded.is_empty() {
                    log::info!("plugins: {}", p.loaded.join(", "));
                }
                self.plugins = Some(p);
            }
            Err(e) => log::warn!("plugin system failed to start: {e}"),
        }
    }

    fn player_view(&self, i: usize) -> PlayerView {
        let p = &self.players[i];
        PlayerView {
            id: p.id,
            name: p.name.clone(),
            team: p.team,
            score: p.score,
            kills: p.kills,
            deaths: p.deaths,
            health: p.state.health,
            armor: p.state.armor,
            alive: p.state.alive,
            bot: p.bot.is_some(),
            pos: p.state.mv.pos,
            vel: p.state.mv.vel,
            weapon: p.state.weapon.current,
        }
    }

    fn view(&self) -> View {
        View {
            players: (0..self.players.len()).map(|i| self.player_view(i)).collect(),
            map: self.map.name.clone(),
            mode: self.cfg.mode.short().into(),
            time: self.clock,
        }
    }

    /// Run a plugin hook, apply what the plugins asked for, return their results.
    fn hook(&mut self, event: &str, args: impl Fn(&Lua) -> mlua::Result<MultiValue<'_>>) -> Vec<Ret> {
        let Some(plugins) = self.plugins.as_ref() else { return Vec::new() };
        if !plugins.has_hook(event) {
            return Vec::new();
        }
        plugins.set_view(self.view());
        let rets = plugins
            .emit(event, args)
            .into_iter()
            .map(|v| match v {
                Value::Boolean(b) => Ret::Bool(b),
                Value::Integer(n) => Ret::Num(n as f64),
                Value::Number(n) => Ret::Num(n),
                Value::String(s) => Ret::Str(s.to_str().unwrap_or("").to_string()),
                _ => Ret::Nil,
            })
            .collect();
        self.apply_plugin_actions();
        rets
    }

    /// Hook called with one player table.
    fn hook_player(&mut self, event: &str, i: usize) {
        let pv = self.player_view(i);
        self.hook(event, |lua| Ok(MultiValue::from_vec(vec![Value::Table(player_table(lua, &pv)?)])));
    }

    fn apply_plugin_actions(&mut self) {
        let Some(plugins) = self.plugins.as_ref() else { return };
        for action in plugins.take_actions() {
            let find = |s: &Self, id: u8| s.players.iter().position(|p| p.id == id);
            match action {
                Action::Say(text) => self.push_event(GameEvent::Message { to: None, text }),
                Action::Tell(id, text) => self.push_event(GameEvent::Message { to: Some(id), text }),
                Action::Banner(text) => self.push_event(GameEvent::Banner { text }),
                Action::SetArmor(id, a) => {
                    if let Some(i) = find(self, id) {
                        self.players[i].state.armor = a.clamp(0, 999);
                    }
                }
                Action::SetHealth(id, hp) => {
                    if let Some(i) = find(self, id) {
                        if self.players[i].state.alive {
                            self.players[i].state.health = hp.max(1);
                        }
                    }
                }
                Action::AddScore(id, n) => {
                    if let Some(i) = find(self, id) {
                        self.players[i].score += n;
                    }
                }
                Action::Kill(id) => {
                    if let Some(i) = find(self, id) {
                        if self.players[i].state.alive {
                            self.world_death(i, "will of the server");
                        }
                    }
                }
                Action::Teleport(id, pos) => {
                    if let Some(i) = find(self, id) {
                        let from = self.players[i].state.mv.pos;
                        self.players[i].state.mv.pos = pos;
                        self.push_event(GameEvent::Teleport { player: id, from, to: pos });
                    }
                }
                Action::SetVelocity(id, vel) => {
                    if let Some(i) = find(self, id) {
                        self.players[i].state.mv.vel = vel;
                        self.players[i].state.mv.on_ground = false;
                    }
                }
                Action::Kick(id, reason) => {
                    if let Some(i) = find(self, id) {
                        if let (Some(addr), Some(sock)) = (self.players[i].addr, self.socket.as_mut()) {
                            let _ = sock.send(addr, &ServerMsg::Reject { reason: reason.clone() });
                        }
                        self.remove_player(i, &format!("was kicked ({reason})"));
                    }
                }
                Action::Command(line) => {
                    let reply = self.command(&line);
                    if !reply.is_empty() {
                        log::info!("[plugin command] {reply}");
                    }
                }
                Action::GiveWeapon(id, w, ammo) => {
                    if let Some(i) = find(self, id) {
                        let ws = &mut self.players[i].state.weapon;
                        ws.give(w);
                        if let Some(n) = ammo {
                            ws.mags[w.index()] = n;
                        }
                    }
                }
                Action::SetWeapon(id, w) => {
                    if let Some(i) = find(self, id) {
                        let ws = &mut self.players[i].state.weapon;
                        ws.give(w);
                        ws.current = w;
                        ws.zoom = 0;
                        ws.reload = 0.0;
                    }
                }
                Action::StripWeapons(id) => {
                    if let Some(i) = find(self, id) {
                        let ws = &mut self.players[i].state.weapon;
                        ws.owned = 1 << WeaponKind::Hammer.index();
                        ws.current = WeaponKind::Hammer;
                        ws.zoom = 0;
                        ws.reload = 0.0;
                    }
                }
            }
        }
    }

    /// Remove a player (after telling plugins).
    fn remove_player(&mut self, i: usize, how: &str) {
        self.hook_player("leave", i);
        if i < self.players.len() {
            let p = self.players.remove(i);
            self.projectiles.retain(|q| q.owner != p.id || q.s.kind != ProjectileKind::TransDisc);
            self.info(format!("{} {how}", p.name));
        }
    }

    /// Kill a player without a killer (lava, own rocket, plugins).
    fn world_death(&mut self, j: usize, cause: &str) {
        // Knocked in by someone in the last 4 seconds: that's their kill.
        if matches!(cause, "void" | "lava") {
            if let Some((by, weapon, at)) = self.players[j].last_hit.take() {
                let recent = self.tick.saturating_sub(at) <= TICK_RATE * 4;
                if let Some(k) = self.players.iter().position(|p| p.id == by).filter(|&k| recent && k != j) {
                    let dist = self.players[k].state.mv.pos.distance(self.players[j].state.mv.pos);
                    self.kill(k, j, weapon, false, false, dist, tricks::SENT_FLYING);
                    return;
                }
            }
        }
        let rounds = self.cfg.mode == GameMode::Rounds && self.round.phase != RoundPhase::Warmup;
        let p = &mut self.players[j];
        p.state.alive = false;
        p.state.health = 0;
        p.deaths += 1;
        p.score -= 50;
        p.spree = 0;
        p.respawn = if rounds { f32::INFINITY } else { RESPAWN_TIME };
        let id = p.id;
        log::info!("{} died ({cause})", p.name);
        self.push_event(GameEvent::Died { victim: id, cause: cause.into() });
        let pv = self.player_view(j);
        let cause = cause.to_string();
        self.hook("death", |lua| {
            Ok(MultiValue::from_vec(vec![Value::Table(player_table(lua, &pv)?), Value::String(lua.create_string(&cause)?)]))
        });
    }

    /// Let plugins change damage. Returns the (possibly modified) amount.
    fn plugin_damage(&mut self, attacker: u8, victim: u8, damage: i32, weapon: WeaponKind) -> i32 {
        let rets = self.hook("damage", |lua| {
            Ok(MultiValue::from_vec(vec![
                Value::Integer(attacker as i64),
                Value::Integer(victim as i64),
                Value::Integer(damage as i64),
                Value::String(lua.create_string(weapon.def().name)?),
            ]))
        });
        rets.iter().rev().find_map(|r| if let Ret::Num(n) = r { Some(n.round() as i32) } else { None }).unwrap_or(damage)
    }

    // ------------------------------------------------------------ items

    fn item_active(&self, k: usize) -> bool {
        !(self.cfg.loadout == Loadout::All && matches!(self.map.items[k].kind, ItemKind::Weapon(_)))
    }

    fn update_items(&mut self) {
        for k in 0..self.map.items.len() {
            self.items[k] = (self.items[k] - TICK_DT).max(0.0);
            if self.items[k] > 0.0 || !self.item_active(k) {
                continue;
            }
            let item = self.map.items[k];
            let taker = (0..self.players.len()).find(|&i| {
                let p = &self.players[i].state;
                let d = p.mv.pos - item.pos;
                p.alive && Vec2::new(d.x, d.z).length() < 1.0 && d.y.abs() < 1.3 && {
                    match item.kind {
                        ItemKind::Weapon(w) => !p.weapon.owns(w) || p.weapon.mags[w.index()] < w.def().mag,
                        ItemKind::Health => p.health < 100,
                        ItemKind::Mega => p.health < 200,
                        ItemKind::Armor => p.armor < 150,
                        ItemKind::HeavyArmor => p.armor < 200,
                    }
                }
            });
            let Some(i) = taker else { continue };
            let st = &mut self.players[i].state;
            match item.kind {
                ItemKind::Weapon(w) => {
                    let new = !st.weapon.owns(w);
                    st.weapon.give(w);
                    if new {
                        st.weapon.current = w;
                        st.weapon.deploy = w.def().deploy_time;
                        st.weapon.zoom = 0;
                        st.weapon.reload = 0.0;
                    }
                }
                ItemKind::Health => st.health = (st.health + 25).min(100),
                ItemKind::Mega => st.health = (st.health + 100).min(200),
                ItemKind::Armor => st.armor = (st.armor + 50).min(150),
                ItemKind::HeavyArmor => st.armor = (st.armor + 100).min(200),
            }
            self.items[k] = item.kind.respawn_time();
            let id = self.players[i].id;
            self.push_event(GameEvent::Pickup { player: id, item: k as u16 });
            let pv = self.player_view(i);
            self.hook("pickup", |lua| {
                Ok(MultiValue::from_vec(vec![Value::Table(player_table(lua, &pv)?), Value::String(lua.create_string(item.kind.name())?)]))
            });
        }
        // Health above 100 wears off at 1 per second.
        for p in self.players.iter_mut().filter(|p| p.state.alive && p.state.health > 100) {
            p.overheal += TICK_DT;
            if p.overheal >= 1.0 {
                p.overheal -= 1.0;
                p.state.health -= 1;
            }
        }
    }

    fn add_player(&mut self, id: u8, name: String, addr: Option<SocketAddr>, bot: Option<Bot>) {
        let team = if self.cfg.mode.is_team() { self.smaller_team() } else { Team::None };
        self.info(format!("{name} joined{}", if team == Team::None { String::new() } else { format!(" {}", team.name()) }));
        self.players.push(Player {
            id,
            name,
            addr,
            bot,
            team,
            state: PlayerState::default(),
            pending: VecDeque::new(),
            last_cmd: 0,
            last_heard: self.tick,
            ack_event: self.next_event - 1,
            client_time: 0.0,
            ping: 0,
            kills: 0,
            deaths: 0,
            score: 0,
            respawn: 0.0,
            yaw_history: VecDeque::new(),
            last_yaw: 0.0,
            scoped_time: 0.0,
            protected: 0.0,
            burn: 0.0,
            chat_wait: 0.0,
            overheal: 0.0,
            multi: 0,
            last_kill: 0,
            spree: 0,
            last_hit: None,
            download_budget: 0,
            cmd_credit: anticheat::MAX_CREDIT,
            aim: anticheat::AimStats::default(),
            seen: Vec::new(),
        });
        let i = self.players.len() - 1;
        if self.cfg.mode == GameMode::Rounds && matches!(self.round.phase, RoundPhase::Live | RoundPhase::Ended) {
            self.players[i].respawn = f32::INFINITY; // joins next round
        } else {
            self.respawn(i);
        }
        self.hook_player("join", i);
    }

    /// Add or remove bots to reach `n`.
    pub fn set_bot_count(&mut self, n: usize) {
        let n = n.min(MAX_PLAYERS);
        while self.players.iter().filter(|p| p.bot.is_some()).count() > n {
            let i = self.players.iter().rposition(|p| p.bot.is_some()).unwrap();
            self.remove_player(i, "left");
        }
        while self.players.iter().filter(|p| p.bot.is_some()).count() < n && self.players.len() < MAX_PLAYERS {
            let Some(id) = self.free_id() else { break };
            let used: Vec<String> = self.players.iter().map(|p| p.name.clone()).collect();
            let name = bots::BOT_NAMES.iter().find(|n| !used.contains(&n.to_string())).map_or(format!("Bot{id}"), |n| n.to_string());
            let skill = self.cfg.bot_skill;
            self.add_player(id, name, None, Some(Bot::new(id as u32 * 7919 + 1, skill)));
        }
        self.cfg.bots = n;
    }

    fn respawn(&mut self, i: usize) {
        let team = self.players[i].team;
        let spawns = self.map.spawns_for(if self.cfg.mode.is_team() { team } else { Team::None });
        // Farthest from living players (enemies matter most), with some randomness.
        let others: Vec<(Vec3, bool)> = self
            .players
            .iter()
            .enumerate()
            .filter(|(j, p)| *j != i && p.state.alive)
            .map(|(_, p)| (p.state.mv.pos, team == Team::None || p.team != team))
            .collect();
        let mut best = (f32::MIN, 0);
        for (s, spawn) in spawns.iter().enumerate() {
            // Spawns an enemy can see count as much closer: no spawn kills.
            let eye = spawn.pos + Vec3::Y * 1.6;
            let d = others
                .iter()
                .map(|(o, enemy)| {
                    let seen = *enemy && !self.map.world.trace_ray(*o + Vec3::Y * 1.6, eye).hit();
                    o.distance(spawn.pos) * if *enemy { 1.0 } else { 4.0 } * if seen { 0.4 } else { 1.0 }
                })
                .fold(100.0, f32::min)
                + self.rand() * 4.0;
            if d > best.0 {
                best = (d, s);
            }
        }
        let spawn = spawns[best.1];
        let rounds = self.cfg.mode == GameMode::Rounds && self.round.phase != RoundPhase::Warmup;
        let arena = self.cfg.loadout == Loadout::Arena;
        let p = &mut self.players[i];
        let mut weapon = if arena { WeaponState::arena_loadout() } else { WeaponState::default() };
        if let Some(bot) = &mut p.bot {
            let want = bot.pick_weapon();
            if weapon.owns(want) {
                weapon.current = want;
            }
        }
        p.state = PlayerState { mv: MoveState { pos: spawn.pos, ..Default::default() }, weapon, yaw: spawn.yaw, pitch: 0.0, health: 100, armor: 0, alive: true, disc: None };
        p.last_yaw = spawn.yaw;
        p.yaw_history.clear();
        p.last_hit = None;
        p.respawn = 0.0;
        p.protected = if rounds { 0.0 } else { SPAWN_PROTECTION };
        self.hook_player("spawn", i);
    }

    // ------------------------------------------------------------ main loop

    /// Run in real time until `stop` is set or the `quit` command is given.
    /// Lines from `console` are executed as admin commands.
    pub fn run(mut self, stop: Arc<AtomicBool>, console: Option<Receiver<String>>) {
        // The weapon table is per thread: this may be a fresh thread (hosting).
        if let Err(e) = crate::shared::weapons::set_weapon_table(Some(&self.mods.weapons)) {
            log::error!("weapons.cfg: {e}");
        }
        let dt = Duration::from_secs_f64(1.0 / TICK_RATE as f64);
        let mut next = Instant::now();
        while !stop.load(Ordering::Relaxed) && !self.quit {
            if let Some(rx) = &console {
                while let Ok(line) = rx.try_recv() {
                    let reply = self.command(&line);
                    if !reply.is_empty() {
                        println!("{reply}");
                    }
                }
            }
            self.tick();
            next += dt;
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else if now - next > Duration::from_millis(250) {
                next = now;
            }
        }
    }

    pub fn tick(&mut self) {
        self.tick += 1;
        for p in &mut self.players {
            p.download_budget = 32; // chunks per tick: 32 KB * 64 = 2 MB/s
        }
        self.receive();

        for i in 0..self.players.len() {
            if self.players[i].pending.len() > 32 {
                let excess = self.players[i].pending.len() - 32;
                self.players[i].pending.drain(..excess);
                self.players[i].aim.overflow += excess as u32;
            }
            // One command per tick (plus a little banked for jitter): sending
            // commands faster than real time doesn't make you faster.
            let p = &mut self.players[i];
            p.cmd_credit = (p.cmd_credit + 1.0).min(anticheat::MAX_CREDIT);
            while self.players[i].cmd_credit >= 1.0 {
                let Some(cmd) = self.players[i].pending.pop_front() else { break };
                self.players[i].cmd_credit -= 1.0;
                self.process_cmd(i, cmd);
            }
        }
        if self.cfg.anticheat {
            self.check_cheaters();
        }
        if self.tick.is_multiple_of(crate::shared::demo::FRAME_TICKS) {
            self.record_demo_frame();
        }
        // Tell master servers we're here, once a minute.
        if self.tick % (TICK_RATE * 60) == 1 {
            self.heartbeat();
        }

        let seen: Vec<bots::Seen> = self
            .players
            .iter()
            .map(|p| bots::Seen {
                id: p.id,
                pos: p.state.mv.pos,
                vel: p.state.mv.vel,
                health: p.state.health + p.state.armor / 2,
                ducked: p.state.mv.ducked,
                alive: p.state.alive,
                team: p.team,
            })
            .collect();
        let items_up: Vec<bool> = (0..self.map.items.len()).map(|k| self.items[k] <= 0.0 && self.item_active(k)).collect();
        for i in 0..self.players.len() {
            let Some(mut bot) = self.players[i].bot.take() else { continue };
            let p = &self.players[i];
            let mut cmd = bot.think(p.id, p.team, &p.state, &seen, &self.map, &self.cfg.move_cfg, &items_up);
            cmd.view_tick = self.tick as f32;
            self.players[i].bot = Some(bot);
            self.process_cmd(i, cmd);
        }

        self.step_projectiles();
        self.update_items();
        self.apply_lava();
        self.update_mode();
        self.clock += TICK_DT as f64;
        for p in &mut self.players {
            p.chat_wait = (p.chat_wait - TICK_DT).max(0.0);
        }
        if let Some(p) = self.plugins.as_ref() {
            p.set_view(self.view());
            p.run_timers(self.clock);
            self.apply_plugin_actions();
        }
        self.second += TICK_DT;
        if self.second >= 1.0 {
            self.second -= 1.0;
            self.hook("second", |_| Ok(MultiValue::new()));
        }
        if self.cfg.move_cfg != self.sent_cfg {
            self.sent_cfg = self.cfg.move_cfg;
            self.broadcast(&ServerMsg::MoveConfig(self.cfg.move_cfg));
        }

        let frame = self.players.iter().map(|p| (p.id, p.state.mv.pos, p.state.mv.ducked, p.state.alive)).collect();
        self.history.push_back((self.tick, frame));
        while self.history.len() > HISTORY_TICKS {
            self.history.pop_front();
        }

        let tick = self.tick;
        let gone: Vec<usize> = (0..self.players.len())
            .filter(|&i| self.players[i].addr.is_some() && tick - self.players[i].last_heard > TIMEOUT_TICKS)
            .collect();
        for i in gone.into_iter().rev() {
            self.remove_player(i, "timed out");
        }
        while self.events.front().is_some_and(|(_, t, _)| tick - t > TICK_RATE * 3) {
            self.events.pop_front();
        }
        self.send_snapshots();
    }

    /// Lava burns players standing in it (40 damage per second).
    fn apply_lava(&mut self) {
        const LAVA_DPS: f32 = 40.0;
        for i in 0..self.players.len() {
            let p = &mut self.players[i];
            if p.state.alive && self.map.in_void(p.state.mv.pos) {
                self.world_death(i, "void");
                continue;
            }
            let p = &mut self.players[i];
            if !p.state.alive || !self.map.in_lava(p.state.mv.pos) {
                p.burn = 0.0;
                continue;
            }
            p.burn += LAVA_DPS * TICK_DT;
            let whole = p.burn.floor();
            p.burn -= whole;
            p.state.health -= whole as i32;
            if p.state.health <= 0 {
                self.world_death(i, "lava");
            }
        }
    }

    // ------------------------------------------------------------ game modes

    fn respawn_dead(&mut self) {
        for i in 0..self.players.len() {
            if !self.players[i].state.alive {
                self.players[i].respawn -= TICK_DT;
                if self.players[i].respawn <= 0.0 {
                    self.respawn(i);
                }
            }
        }
    }

    fn update_mode(&mut self) {
        match self.cfg.mode {
            GameMode::Deathmatch | GameMode::TeamDeathmatch => {
                self.respawn_dead();
                self.time_left -= TICK_DT;
                let team_won = self.cfg.mode == GameMode::TeamDeathmatch
                    && self.cfg.frag_limit > 0
                    && self.team_scores.iter().any(|s| *s >= self.cfg.frag_limit as i32);
                if self.time_left <= 0.0 || team_won {
                    let team = if self.cfg.mode == GameMode::TeamDeathmatch {
                        match self.team_scores[0].cmp(&self.team_scores[1]) {
                            std::cmp::Ordering::Greater => Team::Red,
                            std::cmp::Ordering::Less => Team::Blue,
                            std::cmp::Ordering::Equal => Team::None,
                        }
                    } else {
                        Team::None
                    };
                    self.end_match(team);
                }
            }
            GameMode::Rounds => self.update_rounds(),
        }
    }

    fn alive_count(&self, team: Team) -> usize {
        self.players.iter().filter(|p| p.team == team && p.state.alive).count()
    }

    fn update_rounds(&mut self) {
        let both_teams = self.team_count(Team::Red) > 0 && self.team_count(Team::Blue) > 0;
        self.round.timer -= TICK_DT;
        match self.round.phase {
            RoundPhase::Warmup => {
                self.respawn_dead();
                if both_teams {
                    self.round.wins = [0; 2];
                    self.round.number = 0;
                    self.start_round();
                }
            }
            RoundPhase::Freeze => {
                if self.round.timer <= 0.0 {
                    self.round.phase = RoundPhase::Live;
                    self.round.timer = self.cfg.round_time;
                }
            }
            RoundPhase::Live => {
                if !both_teams {
                    self.round.phase = RoundPhase::Warmup;
                    self.info("Waiting for players on both teams".into());
                    return;
                }
                let (red, blue) = (self.alive_count(Team::Red), self.alive_count(Team::Blue));
                if red == 0 || blue == 0 {
                    let winner = if red == 0 && blue == 0 { Team::None } else if red == 0 { Team::Blue } else { Team::Red };
                    self.end_round(winner);
                } else if self.round.timer <= 0.0 {
                    let winner = match red.cmp(&blue) {
                        std::cmp::Ordering::Greater => Team::Red,
                        std::cmp::Ordering::Less => Team::Blue,
                        std::cmp::Ordering::Equal => Team::None,
                    };
                    self.end_round(winner);
                }
            }
            RoundPhase::Ended => {
                if self.round.timer <= 0.0 {
                    let target = self.cfg.rounds_to_win;
                    if let Some(t) = [Team::Red, Team::Blue].into_iter().find(|t| self.round.wins[t.index()] >= target) {
                        self.end_match(t);
                    } else {
                        self.start_round();
                    }
                }
            }
        }
    }

    fn start_round(&mut self) {
        self.round.number += 1;
        self.round.phase = RoundPhase::Freeze;
        self.round.timer = self.cfg.freeze_time;
        for i in 0..self.players.len() {
            self.players[i].state.alive = false;
        }
        for i in 0..self.players.len() {
            self.respawn(i);
        }
        let round = self.round.number;
        self.push_event(GameEvent::RoundStart { round });
        self.hook("round_start", |_| Ok(MultiValue::from_vec(vec![Value::Integer(round as i64)])));
    }

    fn end_round(&mut self, winner: Team) {
        if winner != Team::None {
            self.round.wins[winner.index()] += 1;
            // Round-win bonus for the winning team.
            for p in self.players.iter_mut().filter(|p| p.team == winner) {
                p.score += 50;
            }
        }
        self.round.phase = RoundPhase::Ended;
        self.round.timer = ROUND_END_TIME;
        log::info!("round {} won by {} ({}-{})", self.round.number, winner.name(), self.round.wins[0], self.round.wins[1]);
        self.push_event(GameEvent::RoundEnd { winner });
        self.hook("round_end", |lua| Ok(MultiValue::from_vec(vec![Value::String(lua.create_string(winner.name())?)])));
    }

    fn end_match(&mut self, team: Team) {
        let winner = self.players.iter().max_by_key(|p| p.score).map(|p| p.id).unwrap_or(0);
        if let Some(w) = self.players.iter().find(|p| p.id == winner) {
            log::info!("match over: team {} / top player {} ({} pts)", team.name(), w.name, w.score);
        }
        self.push_event(GameEvent::MatchOver { winner, team });
        let name = self.players.iter().find(|p| p.id == winner).map(|p| p.name.clone()).unwrap_or_default();
        self.hook("match_end", |lua| {
            Ok(MultiValue::from_vec(vec![Value::String(lua.create_string(&name)?), Value::String(lua.create_string(team.name())?)]))
        });
        // Next map in the rotation, if there is one.
        if let Some(next) = self.next_rotation_map() {
            match self.lookup_map(&next).and_then(|s| self.load_map(&s)) {
                Ok(()) => {
                    log::info!("next map: {}", self.map.name);
                    return;
                }
                Err(e) => log::warn!("rotation: {e}"),
            }
        }
        self.restart();
    }

    /// The map after the current one in the rotation.
    fn next_rotation_map(&self) -> Option<String> {
        let list = &self.cfg.rotation;
        if list.is_empty() {
            return None;
        }
        let here = list.iter().position(|m| self.lookup_map(m).is_ok_and(|s| s == self.cfg.map_source));
        Some(list[here.map_or(0, |i| (i + 1) % list.len())].clone())
    }

    /// Reset scores and start a fresh match.
    pub fn restart(&mut self) {
        for p in &mut self.players {
            p.kills = 0;
            p.deaths = 0;
            p.score = 0;
        }
        self.team_scores = [0; 2];
        self.time_left = self.cfg.match_time;
        self.first_blood = false;
        for p in &mut self.players {
            p.spree = 0;
            p.multi = 0;
        }
        self.round = Round { phase: RoundPhase::Warmup, timer: 0.0, number: 0, wins: [0; 2] };
        for i in 0..self.players.len() {
            self.respawn(i);
        }
        self.start_demo();
    }

    /// Switch game mode and restart (teams are reassigned).
    pub fn set_mode(&mut self, mode: GameMode) {
        self.cfg.mode = mode;
        let mut order: Vec<usize> = (0..self.players.len()).collect();
        order.sort_by_key(|&i| self.players[i].bot.is_some()); // spread humans first
        for (n, i) in order.into_iter().enumerate() {
            self.players[i].team = if mode.is_team() { if n % 2 == 0 { Team::Red } else { Team::Blue } } else { Team::None };
        }
        self.restart();
        self.broadcast_map();
    }

    /// Load a new map from source text and restart.
    pub fn load_map(&mut self, source: &str) -> anyhow::Result<()> {
        self.map = Map::parse(source)?;
        self.items = vec![0.0; self.map.items.len()];
        self.cfg.map_source = source.to_string();
        self.history.clear();
        self.restart();
        self.broadcast_map();
        Ok(())
    }

    /// Send a message to every connected player (3 copies for reliability).
    fn broadcast(&mut self, msg: &ServerMsg) {
        let Some(mut socket) = self.socket.take() else { return };
        for p in &self.players {
            if let Some(addr) = p.addr {
                for _ in 0..3 {
                    let _ = socket.send(addr, msg);
                }
            }
        }
        self.socket = Some(socket);
    }

    fn broadcast_map(&mut self) {
        let Some(mut socket) = self.socket.take() else { return };
        let msg = ServerMsg::ChangeMap { map: self.cfg.map_source.clone(), mode: self.cfg.mode };
        for p in &self.players {
            if let Some(addr) = p.addr {
                for _ in 0..3 {
                    let _ = socket.send(addr, &msg);
                }
            }
        }
        self.socket = Some(socket);
    }

    fn change_team(&mut self, i: usize, team: Team) {
        if !self.cfg.mode.is_team() || team == Team::None || self.players[i].team == team {
            return;
        }
        let old = self.players[i].team;
        if self.team_count(team) > self.team_count(old) {
            return; // would unbalance teams
        }
        self.players[i].team = team;
        let name = self.players[i].name.clone();
        self.info(format!("{name} joined {}", team.name()));
        let p = &mut self.players[i];
        p.state.alive = false;
        p.respawn = RESPAWN_TIME;
        if self.cfg.mode == GameMode::Rounds {
            match self.round.phase {
                RoundPhase::Warmup | RoundPhase::Freeze => self.respawn(i),
                _ => self.players[i].respawn = f32::INFINITY,
            }
        }
    }

    // ------------------------------------------------------------ admin

    /// Execute an admin console command and return the reply.
    pub fn command(&mut self, line: &str) -> String {
        let line = line.trim();
        let (cmd, arg) = line.split_once(char::is_whitespace).map_or((line, ""), |(c, a)| (c, a.trim()));
        match cmd {
            "" => String::new(),
            "help" => "commands: status, say <msg>, kick <name|id>, bots <n>, mode <ffa|tdm|rounds>, map <file|default>, \
                       restart, timelimit <s>, password [pw], hostname <name>, set <key> <value>, plugins [reload], quit"
                .into(),
            "status" => {
                let mut out = format!(
                    "{} | {} | map {} | {}/{} players | tick {}\n",
                    self.cfg.name,
                    self.cfg.mode.title(),
                    self.map.name,
                    self.players.len(),
                    self.cfg.max_players,
                    self.tick
                );
                for p in &self.players {
                    let addr = p.addr.map_or("BOT".to_string(), |a| a.to_string());
                    out += &format!(
                        "  #{:<3} {:<16} {:<5} {:>4} pts {:>3}/{:<3} {:>4}ms  {}\n",
                        p.id,
                        p.name,
                        p.team.name(),
                        p.score,
                        p.kills,
                        p.deaths,
                        p.ping,
                        addr
                    );
                }
                out
            }
            "say" => {
                self.push_event(GameEvent::Info { text: format!("[SERVER] {arg}") });
                format!("said: {arg}")
            }
            "kick" => {
                let idx = self.players.iter().position(|p| p.name.eq_ignore_ascii_case(arg) || p.id.to_string() == arg);
                match idx {
                    Some(i) => {
                        let name = self.players[i].name.clone();
                        if let (Some(addr), Some(sock)) = (self.players[i].addr, self.socket.as_mut()) {
                            let _ = sock.send(addr, &ServerMsg::Reject { reason: "kicked by admin".into() });
                        }
                        self.remove_player(i, "was kicked");
                        format!("kicked {name}")
                    }
                    None => format!("no player `{arg}`"),
                }
            }
            "ban" => {
                // ban <name|#id> [minutes] [reason]
                let mut parts = arg.splitn(3, ' ');
                let who = parts.next().unwrap_or("").trim_start_matches('#');
                let minutes: u64 = parts.next().and_then(|m| m.parse().ok()).unwrap_or(0);
                let reason = parts.next().unwrap_or("banned by admin").to_string();
                match self.players.iter().position(|p| p.name.eq_ignore_ascii_case(who) || p.id.to_string() == who) {
                    Some(i) => match self.players[i].addr {
                        Some(addr) => {
                            let name = self.players[i].name.clone();
                            self.bans.add(addr.ip(), minutes, &name, &reason);
                            if let Some(sock) = self.socket.as_mut() {
                                let _ = sock.send(addr, &ServerMsg::Reject { reason: format!("banned: {reason}") });
                            }
                            self.remove_player(i, "was banned");
                            format!("banned {name} ({}) {}", addr.ip(), if minutes == 0 { "permanently".into() } else { format!("for {minutes} minutes") })
                        }
                        None => "can't ban a bot".into(),
                    },
                    None => match who.parse::<std::net::IpAddr>() {
                        Ok(ip) => {
                            self.bans.add(ip, minutes, "", &reason);
                            format!("banned {ip}")
                        }
                        Err(_) => "usage: ban <name | #id | ip> [minutes, 0 = forever] [reason]".into(),
                    },
                }
            }
            "unban" => match arg.parse::<std::net::IpAddr>() {
                Ok(ip) if self.bans.remove(ip) => format!("unbanned {ip}"),
                Ok(ip) => format!("{ip} isn't banned"),
                Err(_) => "usage: unban <ip>".into(),
            },
            "bans" => {
                if self.bans.bans.is_empty() {
                    "no bans".into()
                } else {
                    self.bans.bans.iter().map(|b| format!("{} {} ({}) until {}", b.ip, b.name, b.reason, if b.until == 0 { "forever".into() } else { b.until.to_string() })).collect::<Vec<_>>().join("\n")
                }
            }
            "demo" => match &self.demo {
                Some(d) => format!("recording {} ({:.1} MB)", d.path, d.bytes as f64 / 1e6),
                None => "not recording (set `demos <folder>` to record every match)".into(),
            },
            "flags" => {
                let lines: Vec<String> = self.players.iter().filter_map(|p| p.aim.flagged.as_ref().map(|f| format!("{}: {f}", p.name))).collect();
                if lines.is_empty() { "nobody flagged".into() } else { lines.join("\n") }
            }
            "bots" => match arg.parse() {
                Ok(n) => {
                    self.set_bot_count(n);
                    format!("bots: {n}")
                }
                Err(_) => "usage: bots <n>".into(),
            },
            "mode" => match GameMode::parse(arg) {
                Some(m) => {
                    self.set_mode(m);
                    format!("mode: {}", m.title())
                }
                None => "usage: mode <ffa|tdm|rounds>".into(),
            },
            "map" => {
                match self.lookup_map(arg).and_then(|s| self.load_map(&s)) {
                    Ok(()) => format!("map: {}", self.map.name),
                    Err(e) => format!("map failed: {e}"),
                }
            }
            "restart" => {
                self.restart();
                "match restarted".into()
            }
            "password" => {
                self.cfg.password = arg.to_string();
                if arg.is_empty() { "password cleared".into() } else { "password set".into() }
            }
            "set" | "timelimit" | "hostname" => {
                let (key, value) = if cmd == "set" { arg.split_once(char::is_whitespace).unwrap_or((arg, "")) } else { (cmd, arg) };
                // Official servers keep vanilla rules: only match settings may change.
                const OFFICIAL_OK: &[&str] = &["timelimit", "password", "bots", "bot_skill", "botskill", "maxplayers", "fraglimit", "rounds", "roundtime", "freezetime", "maps", "rotation"];
                if self.official.is_some() && !OFFICIAL_OK.contains(&key.to_ascii_lowercase().as_str()) {
                    return format!("`{key}` is locked on official servers");
                }
                match self.cfg.set(key, value.trim()) {
                    Ok(()) => format!("{key} = {}", value.trim()),
                    Err(e) => e,
                }
            }
            "plugins" => {
                if arg == "reload" {
                    self.load_plugins();
                }
                match &self.plugins {
                    Some(p) if !p.loaded.is_empty() => format!("plugins ({}): {}", p.dir().unwrap_or(""), p.loaded.join(", ")),
                    _ => format!("no plugins loaded (folder: `{}`)", self.cfg.plugins),
                }
            }
            "quit" | "exit" => {
                self.quit = true;
                "shutting down".into()
            }
            other => {
                let line = line.to_string();
                let rets = self.hook("command", |lua| Ok(MultiValue::from_vec(vec![Value::String(lua.create_string(&line)?)])));
                rets.into_iter()
                    .find_map(|r| if let Ret::Str(s) = r { Some(s) } else { None })
                    .unwrap_or_else(|| format!("unknown command `{other}` (try help)"))
            }
        }
    }

    // ------------------------------------------------------------ network

    fn server_info(&self, nonce: u32) -> ServerInfo {
        ServerInfo {
            nonce,
            version: PROTOCOL_VERSION,
            name: self.cfg.name.clone(),
            map: self.map.name.clone(),
            mode: self.cfg.mode,
            players: self.humans() as u8,
            bots: (self.players.len() - self.humans()) as u8,
            max_players: self.cfg.max_players as u8,
            password: !self.cfg.password.is_empty(),
            mods: self.mods.loaded.clone(),
            official: self.official.as_ref().map(|(cert, key)| OfficialProof::new(cert, key, nonce)),
        }
    }

    /// Map source by name: mod maps first, then built-in maps and files.
    pub fn lookup_map(&self, name: &str) -> anyhow::Result<String> {
        match self.mods.map(name) {
            Some(src) => Ok(src.to_string()),
            None => crate::shared::map::map_source(name),
        }
    }

    fn receive(&mut self) {
        let Some(mut socket) = self.socket.take() else { return };
        while let Some((addr, msg)) = socket.recv::<ClientMsg>() {
            let idx = self.players.iter().position(|p| p.addr == Some(addr));
            match msg {
                ClientMsg::Query { nonce } => {
                    let _ = socket.send(addr, &ServerMsg::Info(self.server_info(nonce)));
                }
                ClientMsg::Connect { version, name, password, nonce } => {
                    let reject = |socket: &mut NetSocket, reason: &str| {
                        let _ = socket.send(addr, &ServerMsg::Reject { reason: reason.into() });
                    };
                    if version != PROTOCOL_VERSION {
                        reject(&mut socket, &format!("version mismatch (server {PROTOCOL_VERSION}, you {version})"));
                        continue;
                    }
                    if let Some(ban) = self.bans.check(addr.ip()) {
                        let until = if ban.until == 0 { "permanently".to_string() } else { format!("for {} more minutes", ban.until.saturating_sub(anticheat::now_unix()) / 60 + 1) };
                        reject(&mut socket, &format!("banned {until}: {}", ban.reason));
                        continue;
                    }
                    let id = match idx {
                        Some(i) => self.players[i].id,
                        None => {
                            if !self.cfg.password.is_empty() && password != self.cfg.password {
                                reject(&mut socket, "wrong password");
                                continue;
                            }
                            // Bots make room for humans.
                            if self.players.len() >= self.cfg.max_players.min(MAX_PLAYERS) {
                                if let Some(b) = self.players.iter().rposition(|p| p.bot.is_some()) {
                                    self.players.remove(b);
                                }
                            }
                            if self.players.len() >= self.cfg.max_players.min(MAX_PLAYERS) {
                                reject(&mut socket, "server full");
                                continue;
                            }
                            let Some(id) = self.free_id() else {
                                reject(&mut socket, "server full");
                                continue;
                            };
                            let mut name: String = name.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(16).collect();
                            if name.trim().is_empty() {
                                name = format!("player{id}");
                            }
                            self.add_player(id, name, Some(addr), None);
                            id
                        }
                    };
                    let welcome = ServerMsg::Welcome {
                        id,
                        tick_rate: TICK_RATE,
                        map: self.map.source.clone(),
                        cfg: self.cfg.move_cfg,
                        server_name: self.cfg.name.clone(),
                        mode: self.cfg.mode,
                        weapons: self.mods.weapons.clone(),
                        content: self.mods.manifest(),
                        official: self.official.as_ref().map(|(cert, key)| OfficialProof::new(cert, key, nonce)),
                    };
                    let _ = socket.send(addr, &welcome);
                }
                ClientMsg::Input { cmds, ack_event, client_time, rtt_ms } => {
                    let Some(i) = idx else { continue };
                    let tick = self.tick;
                    let p = &mut self.players[i];
                    p.last_heard = tick;
                    p.ack_event = p.ack_event.max(ack_event);
                    p.client_time = client_time;
                    p.ping = rtt_ms;
                    let newest = p.pending.back().map_or(p.last_cmd, |c| c.seq);
                    let mut fresh: Vec<UserCmd> = cmds.into_iter().filter(|c| c.seq > newest).collect();
                    fresh.sort_by_key(|c| c.seq);
                    p.pending.extend(fresh);
                }
                ClientMsg::Chat { text, team } => {
                    let Some(i) = idx else { continue };
                    if self.players[i].chat_wait > 0.0 {
                        continue;
                    }
                    self.players[i].chat_wait = 0.5;
                    let text: String = text.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(120).collect();
                    let text = text.trim().to_string();
                    if text.is_empty() {
                        continue;
                    }
                    self.socket = Some(socket);
                    let pv = self.player_view(i);
                    let t = text.clone();
                    let rets = self.hook("chat", |lua| {
                        Ok(MultiValue::from_vec(vec![
                            Value::Table(player_table(lua, &pv)?),
                            Value::String(lua.create_string(&t)?),
                            Value::Boolean(team),
                        ]))
                    });
                    socket = self.socket.take().unwrap();
                    if rets.contains(&Ret::Bool(false)) {
                        continue; // a plugin handled or blocked it
                    }
                    if let Some(p) = self.players.iter().find(|p| p.addr == Some(addr)) {
                        log::info!("{}: {}", p.name, text);
                        let (from, team) = (p.id, if team { Some(p.team) } else { None });
                        self.push_event(GameEvent::Chat { from, text, team });
                    }
                }
                ClientMsg::ChangeTeam { team } => {
                    if let Some(i) = idx {
                        self.change_team(i, team);
                    }
                }
                ClientMsg::Heartbeat { .. } | ClientMsg::ListServers { .. } => {}
                ClientMsg::Download { index, chunk } => {
                    // Only players who joined, and only so fast (2 MB/s each).
                    let Some(i) = idx else { continue };
                    if self.players[i].download_budget == 0 {
                        continue;
                    }
                    self.players[i].download_budget -= 1;
                    if let Some(data) = self.mods.chunk(index, chunk) {
                        let _ = socket.send(addr, &ServerMsg::Chunk { index, chunk, data: data.to_vec() });
                    }
                }
                ClientMsg::Disconnect => {
                    if let Some(i) = idx {
                        self.remove_player(i, "left");
                    }
                }
            }
        }
        self.socket = Some(socket);
    }

    /// Movement and shooting are locked during the freeze before a round.
    pub fn frozen(&self) -> bool {
        self.cfg.mode == GameMode::Rounds && self.round.phase == RoundPhase::Freeze
    }

    fn process_cmd(&mut self, i: usize, mut cmd: UserCmd) {
        if !anticheat::sanitize(&mut cmd) {
            self.players[i].aim.invalid += 1;
            self.players[i].last_cmd = self.players[i].last_cmd.max(cmd.seq);
            return;
        }
        if self.frozen() {
            freeze_cmd(&mut cmd);
        }
        if self.players[i].bot.is_none() {
            let dir = crate::shared::weapons::view_dir(cmd.yaw, cmd.pitch);
            self.players[i].aim.record_view(dir);
        }
        let p = &mut self.players[i];
        p.last_cmd = cmd.seq;
        if !p.state.alive {
            return;
        }
        let delta = wrap_angle(cmd.yaw - p.last_yaw);
        p.last_yaw = cmd.yaw;
        p.yaw_history.push_back((cmd.seq, delta));
        while p.yaw_history.front().is_some_and(|(s, _)| cmd.seq.saturating_sub(*s) > 52) {
            p.yaw_history.pop_front();
        }
        p.scoped_time = if p.state.weapon.zoom > 0 { p.scoped_time + TICK_DT } else { 0.0 };
        p.protected = (p.protected - TICK_DT).max(0.0);

        let id = p.id;
        let ev = simulate(id, &mut p.state, &cmd, &self.cfg.move_cfg, &self.map, TICK_DT);
        if ev.pad {
            let pos = self.players[i].state.mv.pos;
            self.push_event(GameEvent::Pad { player: id, pos });
        }
        if let Some((from, to, _)) = ev.teleported {
            self.push_event(GameEvent::Teleport { player: id, from, to });
        }
        if let Some((from, to)) = ev.translocated {
            self.players[i].protected = 0.0;
            self.telefrag(i, from, to);
        }
        if ev.disc_thrown {
            self.push_event(GameEvent::Launch { shooter: id, weapon: WeaponKind::Translocator, alt: false });
        }
        if let Some(shot) = ev.weapon.shot {
            self.players[i].protected = 0.0;
            self.fire(i, shot, cmd.view_tick);
        }
    }

    fn rewind(&self, view_tick: f32) -> Vec<HistoryEntry> {
        let now = self.tick as f32;
        let t = view_tick.clamp(now - MAX_LAG_COMP * TICK_RATE as f32, now);
        let current = || self.players.iter().map(|p| (p.id, p.state.mv.pos, p.state.mv.ducked, p.state.alive)).collect();
        let Some(after) = self.history.iter().position(|(tick, _)| *tick as f32 >= t) else { return current() };
        let (t1, f1) = &self.history[after];
        if after == 0 {
            return f1.clone();
        }
        let (t0, f0) = &self.history[after - 1];
        let a = ((t - *t0 as f32) / (*t1 as f32 - *t0 as f32)).clamp(0.0, 1.0);
        f1.iter()
            .map(|&(id, p1, d1, alive1)| match f0.iter().find(|e| e.0 == id) {
                Some(&(_, p0, d0, alive0)) if p0.distance(p1) < 5.0 => {
                    (id, p0.lerp(p1, a), if a < 0.5 { d0 } else { d1 }, alive0 && alive1)
                }
                _ => (id, p1, d1, alive1),
            })
            .collect()
    }

    fn fire(&mut self, shooter: usize, shot: Shot, view_tick: f32) {
        let def = shot.weapon.def();
        if shot.alt {
            if let AltMode::Projectiles { kind, count, spread, fan, .. } = def.alt {
                self.launch(shooter, &shot, kind, count, spread, fan);
            }
            return;
        }
        match def.fire {
            FireMode::Projectiles { kind, count, spread, fan } => self.launch(shooter, &shot, kind, count, spread, fan),
            FireMode::Translocate => {} // the disc lives in the player simulation
            FireMode::Melee => self.smash(shooter, &shot, view_tick),
            FireMode::Pellets { count, spread } => self.pellets(shooter, &shot, count, spread, view_tick),
            FireMode::Hitscan => self.hitscan(shooter, shot, view_tick),
        }
    }

    /// Enemies (alive, not on the shooter's team) along a ray, nearest first:
    /// (distance, headshot, id).
    fn ray_hits(&self, shooter: usize, origin: Vec3, dir: Vec3, max: f32, positions: &[HistoryEntry]) -> Vec<(f32, bool, u8)> {
        let shooter_id = self.players[shooter].id;
        let team = self.players[shooter].team;
        let friendly = |id: u8| team != Team::None && self.players.iter().any(|p| p.id == id && p.team == team);
        let mut hits: Vec<(f32, bool, u8)> = positions
            .iter()
            .filter(|(id, _, _, alive)| *id != shooter_id && *alive && !friendly(*id))
            .filter_map(|&(id, pos, ducked, _)| ray_player(origin, dir, pos, ducked).filter(|(d, _)| *d < max).map(|(d, hs)| (d, hs, id)))
            .collect();
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        hits
    }

    /// Deal weapon damage (through plugins) and handle the kill. Returns
    /// true if the victim died.
    #[allow(clippy::too_many_arguments)]
    fn damage_player(&mut self, shooter: usize, v: usize, damage: f32, weapon: WeaponKind, headshot: bool, dist: f32, scoped: bool, extra: u16) -> bool {
        if !self.players[v].state.alive || self.players[v].protected > 0.0 {
            return false;
        }
        let (shooter_id, victim_id) = (self.players[shooter].id, self.players[v].id);
        let damage = self.plugin_damage(shooter_id, victim_id, damage.round() as i32, weapon);
        if damage <= 0 {
            return false;
        }
        let damage = self.players[v].state.take_damage(damage);
        self.players[v].last_hit = Some((shooter_id, weapon, self.tick));
        let from = self.players[shooter].state.mv.pos;
        if let Some(bot) = &mut self.players[v].bot {
            bot.on_hurt(shooter_id, from);
        }
        self.push_event(GameEvent::Hit { shooter: shooter_id, victim: victim_id, damage: damage as u16, headshot });
        if self.players[v].state.health <= 0 {
            self.kill(shooter, v, weapon, scoped, headshot, dist, extra);
            return true;
        }
        false
    }

    fn push_player(&mut self, v: usize, vel: Vec3) {
        let mv = &mut self.players[v].state.mv;
        mv.vel += vel;
        if vel.y > 0.5 {
            mv.on_ground = false;
        }
    }

    /// Impact hammer: a short-range smash whose damage and knockback grow
    /// with charge. (Smashing the world is the hammer jump, done in the
    /// shared player simulation.)
    fn smash(&mut self, shooter: usize, shot: &Shot, view_tick: f32) {
        let def = shot.weapon.def();
        let lerp = |r: (f32, f32)| r.0 + (r.1 - r.0) * shot.power;
        let tr = self.map.world.trace_ray(shot.origin, shot.origin + shot.dir * def.range);
        let wall = if tr.hit() { tr.fraction * def.range } else { def.range };
        let positions = self.rewind(view_tick);
        let hit = self.ray_hits(shooter, shot.origin, shot.dir, wall, &positions).first().copied();
        let stop = hit.map_or(wall, |h| h.0);
        let impacts = if hit.is_none() && tr.hit() { vec![(shot.origin + shot.dir * wall, tr.normal)] } else { Vec::new() };
        self.push_event(GameEvent::Shot {
            shooter: self.players[shooter].id,
            weapon: shot.weapon,
            from: shot.origin,
            to: shot.origin + shot.dir * stop,
            impacts,
        });
        let Some((dist, _, victim)) = hit else { return };
        let Some(v) = self.players.iter().position(|p| p.id == victim) else { return };
        self.push_player(v, (shot.dir + Vec3::Y * 0.35).normalize() * lerp(HAMMER_PUSH));
        self.damage_player(shooter, v, lerp(HAMMER_DAMAGE), shot.weapon, false, dist, false, 0);
    }

    /// Shotgun: every pellet is its own hitscan ray; damage adds up per victim.
    fn pellets(&mut self, shooter: usize, shot: &Shot, count: u8, spread: f32, view_tick: f32) {
        let def = shot.weapon.def();
        let positions = self.rewind(view_tick);
        let mut ends = Vec::with_capacity(count as usize);
        let mut impacts = Vec::new();
        // victim -> (damage, pellets, nearest distance)
        let mut tally: Vec<(u8, f32, u32, f32)> = Vec::new();
        for dir in spread_dirs(shot.dir, count, spread, false, shot.seed) {
            let path = trace_bullet(&self.map.world, shot.origin, dir, def);
            let hit = self.ray_hits(shooter, shot.origin, dir, path.stop, &positions).first().copied();
            let stop = hit.map_or(path.stop, |h| h.0);
            ends.push(shot.origin + dir * stop);
            match hit {
                Some((d, _, id)) => {
                    let dmg = def.damage * def.falloff.powf(d / 10.0);
                    match tally.iter_mut().find(|t| t.0 == id) {
                        Some(t) => {
                            t.1 += dmg;
                            t.2 += 1;
                        }
                        None => tally.push((id, dmg, 1, d)),
                    }
                }
                None => impacts.extend(path.impacts.first().copied().filter(|_| path.stop < def.range)),
            }
        }
        self.push_event(GameEvent::Pellets { shooter: self.players[shooter].id, weapon: shot.weapon, from: shot.origin, ends, impacts });
        for (id, damage, n, dist) in tally {
            let Some(v) = self.players.iter().position(|p| p.id == id) else { continue };
            // A point-blank blast shoves people around.
            self.push_player(v, (shot.dir + Vec3::Y * 0.2).normalize() * (0.45 * n as f32));
            self.damage_player(shooter, v, damage, shot.weapon, false, dist, false, 0);
        }
    }

    fn hitscan(&mut self, shooter: usize, shot: Shot, view_tick: f32) {
        let def = shot.weapon.def();
        let shooter_id = self.players[shooter].id;
        let path = trace_bullet(&self.map.world, shot.origin, shot.dir, def);

        // Shock combo: the beam detonates a shock ball it passes through.
        if shot.weapon == WeaponKind::Shock {
            let nearest_player = self
                .rewind(view_tick)
                .iter()
                .filter(|(id, _, _, alive)| *id != shooter_id && *alive)
                .filter_map(|&(_, pos, ducked, _)| ray_player(shot.origin, shot.dir, pos, ducked).map(|(d, _)| d))
                .fold(path.stop, f32::min);
            let ball = self
                .projectiles
                .iter()
                .enumerate()
                .filter(|(_, p)| p.s.kind == ProjectileKind::ShockBall)
                .filter_map(|(i, p)| ray_sphere(shot.origin, shot.dir, p.s.pos, 0.6).map(|t| (i, t)))
                .filter(|(_, t)| *t < nearest_player)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((i, t)) = ball {
                let ball = self.projectiles.remove(i);
                self.push_event(GameEvent::Shot {
                    shooter: shooter_id,
                    weapon: shot.weapon,
                    from: shot.origin,
                    to: shot.origin + shot.dir * t,
                    impacts: Vec::new(),
                });
                self.explode(shooter_id, WeaponKind::Shock, ball.s.pos, SHOCK_COMBO, true, None);
                return;
            }
        }

        let positions = self.rewind(view_tick);
        let mut hits = self.ray_hits(shooter, shot.origin, shot.dir, path.stop, &positions);
        if !def.penetrates_players {
            hits.truncate(1);
        }

        let stop_dist = if def.penetrates_players { path.stop } else { hits.first().map_or(path.stop, |h| h.0) };
        let impacts: Vec<(Vec3, Vec3)> =
            path.impacts.iter().copied().filter(|(p, _)| p.distance(shot.origin) <= stop_dist + 0.01).collect();
        self.push_event(GameEvent::Shot {
            shooter: shooter_id,
            weapon: shot.weapon,
            from: shot.origin,
            to: shot.origin + shot.dir * stop_dist,
            impacts,
        });

        let mut kills_this_shot = 0;
        for (dist, headshot, victim_id) in hits {
            let Some(v) = self.players.iter().position(|p| p.id == victim_id) else { continue };
            let (wall_mult, walls) = path.at(dist);
            let mult = if headshot { def.headshot_mult } else { 1.0 };
            let damage = def.damage * mult * def.falloff.powf(dist / 10.0) * wall_mult;
            let mut extra = 0;
            if kills_this_shot >= 1 {
                extra |= tricks::COLLATERAL;
            }
            if walls > 0 {
                extra |= tricks::WALLBANG;
            }
            if self.damage_player(shooter, v, damage, shot.weapon, headshot, dist, shot.scoped, extra) {
                kills_this_shot += 1;
            }
        }
    }


    // ------------------------------------------------------------ projectiles

    /// Launch one or more projectiles (rocket fans and flak use several).
    fn launch(&mut self, shooter: usize, shot: &Shot, kind: ProjectileKind, count: u8, spread: f32, fan: bool) {
        self.push_event(GameEvent::Launch { shooter: self.players[shooter].id, weapon: shot.weapon, alt: shot.alt });
        for dir in spread_dirs(shot.dir, count, spread, fan, shot.seed) {
            self.spawn_projectile(shooter, shot.origin, dir, kind);
        }
    }

    fn spawn_projectile(&mut self, shooter: usize, origin: Vec3, dir: Vec3, kind: ProjectileKind) {
        let owner = self.players[shooter].id;
        if kind == ProjectileKind::TransDisc {
            self.projectiles.retain(|q| !(q.s.kind == ProjectileKind::TransDisc && q.owner == owner));
        }
        let id = self.next_projectile;
        self.next_projectile = self.next_projectile.wrapping_add(1).max(1);
        let mut p = Projectile { id, owner, team: self.players[shooter].team, s: ProjState::launch(kind, origin, dir) };
        // Fast-forward by half the shooter's round trip so the server copy is
        // where their client (which shows it instantly) already draws it.
        let catch_up = ((self.players[shooter].ping as f32 * 0.5 / 1000.0) / TICK_DT).round().min(8.0) as usize;
        for _ in 0..catch_up {
            if let Some(det) = self.advance(&mut p) {
                self.detonate(p, det);
                return;
            }
        }
        self.projectiles.push(p);
    }

    /// After a translocation: telefrag anyone standing where we arrived.
    fn telefrag(&mut self, i: usize, from: Vec3, feet: Vec3) {
        let owner = self.players[i].id;
        let half = self.players[i].state.mv.half_extents();
        let (lo, hi) = (feet - Vec3::new(half.x, 0.0, half.z), feet + Vec3::new(half.x, half.y * 2.0, half.z));
        let victims: Vec<usize> = (0..self.players.len())
            .filter(|&j| j != i && self.players[j].state.alive)
            .filter(|&j| {
                let mv = &self.players[j].state.mv;
                let h = mv.half_extents();
                let (plo, phi) = (mv.pos - Vec3::new(h.x, 0.0, h.z), mv.pos + Vec3::new(h.x, h.y * 2.0, h.z));
                lo.cmplt(phi).all() && hi.cmpgt(plo).all()
            })
            .collect();
        self.push_event(GameEvent::Teleport { player: owner, from, to: feet });
        for j in victims {
            self.players[j].state.health = 0;
            self.push_event(GameEvent::Hit { shooter: owner, victim: self.players[j].id, damage: 999, headshot: false });
            self.kill(i, j, WeaponKind::Translocator, false, false, 0.0, tricks::TELEFRAG);
        }
    }

    /// One physics step for a projectile, including direct player hits.
    fn advance(&self, p: &mut Projectile) -> Option<Detonation> {
        let (owner, team) = (p.owner, p.team);
        let players = &self.players;
        advance(&mut p.s, &self.map.world, TICK_DT, |pos, dir, max| {
            players
                .iter()
                .filter(|q| q.state.alive && q.id != owner && !(team != Team::None && q.team == team))
                .filter_map(|q| ray_player(pos, dir, q.state.mv.pos, q.state.mv.ducked).filter(|(d, _)| *d <= max).map(|(d, _)| (d, q.id)))
                .min_by(|a, b| a.0.total_cmp(&b.0))
        })
    }

    fn detonate(&mut self, p: Projectile, det: Detonation) {
        let weapon = p.s.kind.weapon();
        let touch = p.s.kind.touch_damage();
        if touch > 0.0 {
            // Flak chunks: damage and a shove on contact, no splash.
            let Some(victim) = det.direct else { return };
            let Some(v) = self.players.iter().position(|q| q.id == victim) else { return };
            self.push_player(v, p.s.vel.normalize_or_zero() * 0.9 + Vec3::Y * 0.3);
            match self.players.iter().position(|q| q.id == p.owner) {
                Some(k) => {
                    let dist = self.players[k].state.mv.pos.distance(det.pos);
                    self.damage_player(k, v, touch, weapon, false, dist, false, 0);
                }
                None => {
                    self.players[v].state.health -= touch as i32;
                    if self.players[v].state.health <= 0 {
                        self.world_death(v, "flak");
                    }
                }
            }
            return;
        }
        if let Some(ex) = p.s.kind.explosion() {
            self.explode(p.owner, weapon, det.pos, ex, false, det.direct);
        }
    }

    fn step_projectiles(&mut self) {
        // Discs vanish when their owner dies or leaves.
        let players = &self.players;
        self.projectiles.retain(|p| p.s.kind != ProjectileKind::TransDisc || players.iter().any(|q| q.id == p.owner && q.state.alive));
        let mut list = std::mem::take(&mut self.projectiles);
        let mut boom = Vec::new();
        list.retain_mut(|p| match self.advance(p) {
            Some(det) => {
                boom.push((Projectile { id: p.id, owner: p.owner, team: p.team, s: p.s }, det));
                false
            }
            None => true,
        });
        self.projectiles = list;
        for (p, det) in boom {
            self.detonate(p, det);
        }
    }

    /// Radial damage and knockback. The owner takes 40% damage (rocket jumps!).
    fn explode(&mut self, owner: u8, weapon: WeaponKind, pos: Vec3, ex: Explosion, combo: bool, direct: Option<u8>) {
        self.push_event(GameEvent::Explosion { pos, radius: ex.radius, combo });
        let owner_idx = self.players.iter().position(|p| p.id == owner);
        let owner_team = owner_idx.map_or(Team::None, |i| self.players[i].team);
        for j in 0..self.players.len() {
            let (id, team, alive, mv) = {
                let p = &self.players[j];
                (p.id, p.team, p.state.alive, p.state.mv)
            };
            if !alive {
                continue;
            }
            let is_owner = id == owner;
            if !is_owner && owner_team != Team::None && team == owner_team {
                continue; // no friendly fire
            }
            let hb = crate::shared::player::hitboxes(mv.pos, mv.ducked);
            let closest = pos.clamp(hb.body_min, hb.head_center + hb.head_half);
            let dist = closest.distance(pos);
            if dist >= ex.radius {
                continue;
            }
            let center = mv.center();
            if self.map.world.trace_ray(pos + (center - pos).normalize_or_zero() * 0.05, center).hit() {
                continue; // behind cover
            }
            let frac = 1.0 - dist / ex.radius;
            let is_direct = direct == Some(id);
            let mut damage = if is_direct { ex.damage } else { ex.damage * frac };
            let mut push = ex.knockback * frac.max(if is_direct { 0.8 } else { 0.0 });
            if is_owner {
                damage *= 0.4;
                push *= 1.35;
            }
            let dir = ((center - pos).normalize_or(Vec3::Y) + Vec3::Y * 0.35).normalize();
            let p = &mut self.players[j];
            p.state.mv.vel += dir * push;
            if dir.y * push > 0.5 {
                p.state.mv.on_ground = false;
            }
            if p.protected > 0.0 {
                continue;
            }
            let damage = self.plugin_damage(owner, id, damage.round() as i32, weapon);
            if damage <= 0 {
                continue;
            }
            let damage = self.players[j].state.take_damage(damage);
            if !is_owner {
                self.players[j].last_hit = Some((owner, weapon, self.tick));
                if let Some(bot) = &mut self.players[j].bot {
                    bot.on_hurt(owner, pos);
                }
            }
            self.push_event(GameEvent::Hit { shooter: owner, victim: id, damage: damage as u16, headshot: false });
            if self.players[j].state.health > 0 {
                continue;
            }
            match owner_idx {
                Some(k) if k != j => {
                    let mut extra = if combo { tricks::COMBO } else { 0 };
                    if is_direct {
                        extra |= tricks::DIRECT;
                    }
                    self.kill(k, j, weapon, false, false, self.players[k].state.mv.pos.distance(pos), extra);
                }
                _ => {
                    // Killed by their own explosion (or a player who left).
                    let cause = if is_owner { "blast of their own rocket" } else { "explosion" };
                    self.world_death(j, cause);
                }
            }
        }
    }

    /// First blood, multi-kills (kills within 3 s of each other) and sprees
    /// (every 5 kills without dying).
    fn announce_streaks(&mut self, k: usize, v: usize) {
        let tick = self.tick;
        let killer_id = self.players[k].id;
        self.players[v].spree = 0;
        let p = &mut self.players[k];
        p.multi = if p.multi > 0 && tick.saturating_sub(p.last_kill) <= TICK_RATE * 3 { p.multi.saturating_add(1) } else { 1 };
        p.last_kill = tick;
        p.spree += 1;
        let (multi, spree) = (p.multi, p.spree);
        if !self.first_blood {
            self.first_blood = true;
            self.push_event(GameEvent::Announce { player: killer_id, what: Announcement::FirstBlood });
        }
        if multi >= 2 {
            self.push_event(GameEvent::Announce { player: killer_id, what: Announcement::Multi(multi) });
        }
        if spree % 5 == 0 {
            self.push_event(GameEvent::Announce { player: killer_id, what: Announcement::Spree(spree) });
        }
    }

    /// Kick (and ban) or just log players the anticheat flags.
    fn check_cheaters(&mut self) {
        let flagged: Vec<(usize, String)> = self
            .players
            .iter()
            .enumerate()
            .filter(|(_, p)| p.bot.is_none() && p.aim.flagged.is_none())
            .filter_map(|(i, p)| p.aim.verdict().map(|v| (i, v)))
            .collect();
        for (i, reason) in flagged.into_iter().rev() {
            let p = &mut self.players[i];
            p.aim.flagged = Some(reason.clone());
            let ip = p.addr.map(|a| a.ip());
            let name = p.name.clone();
            anticheat::log_flag(&self.cfg.anticheat_log, &format!("{name} ({}) flagged: {reason}", ip.map_or("bot".into(), |i| i.to_string())));
            if self.cfg.anticheat_kick {
                if let Some(ip) = ip {
                    self.bans.add(ip, 60, &name, &format!("anticheat: {reason}"));
                }
                if let (Some(addr), Some(sock)) = (self.players[i].addr, self.socket.as_mut()) {
                    let _ = sock.send(addr, &ServerMsg::Reject { reason: format!("removed by anticheat ({reason})") });
                }
                self.remove_player(i, "was removed by the anticheat");
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn kill(&mut self, k: usize, v: usize, weapon: WeaponKind, scoped: bool, headshot: bool, dist: f32, extra: u16) {
        if self.players[k].bot.is_none() && matches!(weapon.def().fire, FireMode::Hitscan | FireMode::Pellets { .. }) {
            self.players[k].aim.record_kill(headshot);
        }
        let cfg = self.cfg.move_cfg;
        let mut flags = extra;
        {
            let killer = &self.players[k];
            let victim = &self.players[v];
            if headshot {
                flags |= tricks::HEADSHOT;
            }
            if weapon == WeaponKind::Railgun {
                if !scoped && dist > 12.0 {
                    flags |= tricks::NOSCOPE;
                } else if killer.scoped_time < 0.4 {
                    flags |= tricks::QUICKSCOPE;
                }
            }
            if !killer.state.mv.on_ground {
                flags |= tricks::AIRBORNE;
            }
            let spin: f32 = killer.yaw_history.iter().map(|(_, d)| d).sum();
            if spin.abs() >= std::f32::consts::TAU * 0.95 {
                flags |= tricks::SPIN360;
            }
            if dist > 35.0 {
                flags |= tricks::LONGSHOT;
            }
            if killer.state.mv.horizontal_speed() > cfg.max_speed * 1.5 {
                flags |= tricks::SPEED;
            }
            if !victim.state.mv.on_ground {
                flags |= tricks::MIDAIR;
            }
            if weapon == WeaponKind::Hammer {
                flags |= tricks::SMASH;
            }
        }
        let score = 100 + tricks::bonus(flags);
        let (killer_id, victim_id) = (self.players[k].id, self.players[v].id);
        let respawn = if self.cfg.mode == GameMode::Rounds && self.round.phase != RoundPhase::Warmup {
            f32::INFINITY
        } else {
            RESPAWN_TIME
        };
        {
            let victim = &mut self.players[v];
            victim.state.alive = false;
            victim.state.health = 0;
            victim.deaths += 1;
            victim.respawn = respawn;
        }
        self.players[k].kills += 1;
        self.players[k].score += score;
        let team = self.players[k].team;
        if team != Team::None {
            self.team_scores[team.index()] += 1;
        }
        log::info!("{} killed {} with {} {:?}", self.players[k].name, self.players[v].name, weapon.def().name, tricks::names(flags));
        self.push_event(GameEvent::Kill { killer: killer_id, victim: victim_id, weapon, tricks: flags, score });
        self.announce_streaks(k, v);
        let (kv, vv) = (self.player_view(k), self.player_view(v));
        let names: Vec<String> = tricks::names(flags).into_iter().map(String::from).collect();
        self.hook("kill", |lua| {
            Ok(MultiValue::from_vec(vec![
                Value::Table(player_table(lua, &kv)?),
                Value::Table(player_table(lua, &vv)?),
                Value::String(lua.create_string(weapon.def().name)?),
                Value::Table(lua.create_sequence_from(names.clone())?),
            ]))
        });
    }

    fn heartbeat(&mut self) {
        let Some(socket) = self.socket.as_mut() else { return };
        for m in &self.cfg.masters {
            match m.to_socket_addrs_v4() {
                Some(addr) => {
                    let _ = socket.send(addr, &ClientMsg::Heartbeat { port: self.cfg.port });
                }
                None => log::warn!("can't resolve master server {m}"),
            }
        }
    }

    /// For each player, which other players to hide from them (anticheat):
    /// alive enemies they can't see and are too far away to hear.
    fn visibility(&mut self) -> Vec<Vec<bool>> {
        let n = self.players.len();
        if !self.cfg.anticheat {
            return Vec::new();
        }
        let tick = self.tick;
        let mut hidden = vec![vec![false; n]; n];
        let mut seen_now: Vec<(usize, u8)> = Vec::new();
        for (r, viewer) in self.players.iter().enumerate() {
            if viewer.addr.is_none() {
                continue;
            }
            // Dead in a team mode: you watch your teammates, so you see what they see.
            let eyes: Vec<(Vec3, Vec3)> = if viewer.state.alive || viewer.team == Team::None {
                vec![(viewer.state.mv.eye(), viewer.state.mv.vel)]
            } else {
                self.players.iter().filter(|q| q.team == viewer.team && q.state.alive).map(|q| (q.state.mv.eye(), q.state.mv.vel)).collect()
            };
            for (t, target) in self.players.iter().enumerate() {
                if t == r || !target.state.alive || (viewer.team != Team::None && target.team == viewer.team) {
                    continue;
                }
                let near = eyes.iter().any(|(e, _)| e.distance(target.state.mv.pos) < anticheat::HEAR_RADIUS);
                let visible = near || eyes.iter().any(|(e, v)| anticheat::can_see(&self.map.world, *e, *v, &target.state.mv));
                let recently = viewer.seen.iter().any(|(id, at)| *id == target.id && tick.saturating_sub(*at) <= anticheat::VISIBLE_HOLD_TICKS);
                hidden[r][t] = !visible && !recently;
                if visible {
                    seen_now.push((r, target.id));
                }
            }
        }
        for (r, id) in seen_now {
            let seen = &mut self.players[r].seen;
            match seen.iter_mut().find(|(i, _)| *i == id) {
                Some(e) => e.1 = tick,
                None => seen.push((id, tick)),
            }
        }
        hidden
    }

    fn send_snapshots(&mut self) {
        let Some(mut socket) = self.socket.take() else { return };
        let players: Vec<NetPlayer> = self
            .players
            .iter()
            .map(|p| NetPlayer {
                id: p.id,
                name: p.name.clone(),
                pos: p.state.mv.pos,
                vel: p.state.mv.vel,
                yaw: p.state.yaw,
                pitch: p.state.pitch,
                ducked: p.state.mv.ducked,
                on_ground: p.state.mv.on_ground,
                alive: p.state.alive,
                health: p.state.health.clamp(0, 255) as u8,
                weapon: p.state.weapon.current,
                scoped: p.state.weapon.zoom > 0,
                kills: p.kills,
                deaths: p.deaths,
                score: p.score,
                ping: p.ping,
                bot: p.bot.is_some(),
                team: p.team,
                reloading: p.state.weapon.reload > 0.0,
                hidden: false,
            })
            .collect();
        let hidden_for = self.visibility();
        let round = RoundInfo {
            phase: self.round.phase,
            round: self.round.number,
            wins: self.round.wins,
            alive: [self.alive_count(Team::Red) as u8, self.alive_count(Team::Blue) as u8],
            rounds_to_win: self.cfg.rounds_to_win,
        };
        let time_left = if self.cfg.mode == GameMode::Rounds { self.round.timer.max(0.0) } else { self.time_left };
        let items: Vec<bool> = (0..self.map.items.len()).map(|k| self.items[k] <= 0.0 && self.item_active(k)).collect();
        let projectiles: Vec<NetProjectile> = self
            .projectiles
            .iter()
            .map(|p| NetProjectile { id: p.id, kind: p.s.kind, owner: p.owner, pos: p.s.pos, vel: if p.s.resting { Vec3::ZERO } else { p.s.vel } })
            .collect();
        // Translocator discs live in player state; others see them as projectiles.
        let discs: Vec<NetProjectile> = self
            .players
            .iter()
            .filter(|p| p.state.alive)
            .filter_map(|p| p.state.disc.map(|d| NetProjectile { id: 0xE000 | p.id as u16, kind: d.kind, owner: p.id, pos: d.pos, vel: if d.resting { Vec3::ZERO } else { d.vel } }))
            .collect();
        for (r, p) in self.players.iter().enumerate() {
            let Some(addr) = p.addr else { continue };
            let mut projectiles = projectiles.clone();
            projectiles.extend(discs.iter().filter(|d| d.owner != p.id).cloned());
            // Enemies this player can't see go out without a position.
            let mut players = players.clone();
            if let Some(hidden) = hidden_for.get(r) {
                for (np, &h) in players.iter_mut().zip(hidden) {
                    if h {
                        *np = NetPlayer { pos: Vec3::ZERO, vel: Vec3::ZERO, yaw: 0.0, pitch: 0.0, health: 0, scoped: false, reloading: false, hidden: true, ..np.clone() };
                    }
                }
            }
            let events: Vec<(u32, GameEvent)> =
                self.events.iter().filter(|(id, _, _)| *id > p.ack_event).take(16).map(|(id, _, e)| (*id, e.clone())).collect();
            let respawn_in = if p.respawn.is_finite() { p.respawn.max(0.0) } else { -1.0 };
            let snap = Snapshot {
                tick: self.tick,
                you: Some(OwnState { last_cmd: p.last_cmd, state: p.state, respawn_in }),
                players,
                events,
                echo_time: p.client_time,
                time_left,
                mode: self.cfg.mode,
                round,
                team_scores: self.team_scores,
                frag_limit: self.cfg.frag_limit,
                projectiles,
                items: items.clone(),
            };
            let _ = socket.send(addr, &ServerMsg::Snapshot(Box::new(snap)));
        }
        self.socket = Some(socket);
    }
}

/// Official servers: load and check the certificate and server key, and
/// lock the configuration to vanilla rules (no mods or plugins, default
/// movement, anticheat on and kicking).
fn load_official(cfg: &mut ServerConfig) -> anyhow::Result<Option<(Certificate, ed25519_dalek::SigningKey)>> {
    if cfg.official_cert.is_empty() && cfg.official_key.is_empty() {
        return Ok(None);
    }
    anyhow::ensure!(!cfg.official_cert.is_empty() && !cfg.official_key.is_empty(), "official servers need both official_cert and official_key");
    let text = std::fs::read_to_string(&cfg.official_cert).map_err(|e| anyhow::anyhow!("can't read {}: {e}", cfg.official_cert))?;
    let cert = Certificate::from_text(&text)?;
    let key = crate::shared::official::load_key(&cfg.official_key)?;
    anyhow::ensure!(cert.server_key == key.verifying_key().to_bytes(), "official_key doesn't match the certificate");
    cert.check_signature()?;
    anyhow::ensure!(cert.expires > anticheat::now_unix(), "the official certificate has expired; issue a new one");
    anyhow::ensure!(cfg.mods.is_empty(), "official servers run without mods");
    anyhow::ensure!(cfg.move_cfg == crate::shared::movement::MoveConfig::default(), "official servers use the default movement settings");
    if !cfg.plugins.is_empty() {
        log::info!("official server: plugins are off");
        cfg.plugins.clear();
    }
    cfg.name = cert.name.clone();
    cfg.anticheat = true;
    cfg.anticheat_kick = true;
    if cfg.demos.is_empty() {
        cfg.demos = "demos".into();
    }
    cfg.loadout = config::Loadout::Arena;
    let days = (cert.expires - anticheat::now_unix()) / 86_400;
    log::info!("official server \"{}\" (certificate valid for {days} more days)", cert.name);
    Ok(Some((cert, key)))
}

#[cfg(test)]
mod tests;

/// Resolve "host:port" (port defaults to the master port) to an IPv4 address.
trait ResolveV4 {
    fn to_socket_addrs_v4(&self) -> Option<SocketAddr>;
}

impl ResolveV4 for String {
    fn to_socket_addrs_v4(&self) -> Option<SocketAddr> {
        use std::net::ToSocketAddrs;
        let with_port = if self.contains(':') { self.clone() } else { format!("{self}:{}", master::DEFAULT_MASTER_PORT) };
        with_port.to_socket_addrs().ok()?.find(|a| a.is_ipv4())
    }
}
