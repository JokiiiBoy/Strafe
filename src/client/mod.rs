//! The game client: main menu, input, prediction, interpolation, rendering and HUD.

mod content;
mod demo_view;
mod eastereggs;
mod hud;
mod hudmods;
mod menu;
mod models;
mod settings;
mod palette;
mod sounds;
mod textures;
mod visuals;
pub(crate) mod widgets;

use crate::server::{Server, ServerConfig};
use crate::shared::ballistics::trace_bullet;
use crate::shared::map::{Map, DEFAULT_MAP};
use crate::shared::movement::{MoveConfig, CROUCH_EYE, STAND_EYE};
use crate::shared::player::{buttons, freeze_cmd, hitboxes, ray_player, simulate, PlayerState, SimEvents, UserCmd};
use crate::shared::protocol::{tricks, Announcement, ClientMsg, GameEvent, NetPlayer, RoundInfo, ServerMsg, Snapshot};
use content::{Downloader, ModContent};
use demo_view::DemoView;
use hudmods::{HudInfo, HudMods};
use rust_engine::audio::Loop;
use crate::shared::rules::{GameMode, RoundPhase, Team};
use crate::shared::map::ItemKind;
use crate::shared::projectile::{advance, ProjState};
use crate::shared::protocol::NetProjectile;
use crate::shared::weapons::ProjectileKind;
use crate::shared::weapons::{current_spread, recoil_offset, spread_dirs, AltMode, Beam, FireMode, WeaponKind};
use crate::shared::{DEFAULT_PORT, PROTOCOL_ID, PROTOCOL_VERSION, TICK_DT, UNITS_PER_METER};
use hud::{color_for, HudState, HudView, KillFeedEntry};
use menu::{Menu, MenuAction};
use rust_engine::net::{NetSim, NetSocket};
use rust_engine::prelude::*;
pub use settings::Settings;
use sounds::Sounds;
use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use models::{outfit_from_rgb, Outfit};
use visuals::{player_color, view_rotation, PlayerPose, Visuals, VmAnim};
use widgets::{Gui, ACCENT};

/// How far behind the server remote players are drawn.
const INTERP_DELAY: f64 = 0.1;

/// What to do right after startup.
pub enum Startup {
    Menu,
    /// Model viewer: every outfit in every animation pose.
    Showcase,
    Host(Box<ServerConfig>),
    Connect { addr: SocketAddr, password: String },
    /// Watch a recorded demo.
    Demo(String),
}

enum Phase {
    Menu,
    Showcase { t: f32, orbit: f32, dist: f32, focus: Option<usize> },
    Connecting { addr: SocketAddr, password: String, elapsed: f32, resend: f32 },
    Playing,
    Demo(Box<DemoView>),
}

#[derive(Clone, Copy)]
struct Remote {
    id: u8,
    pos: Vec3,
    vel: Vec3,
    yaw: f32,
    pitch: f32,
    ducked: bool,
    alive: bool,
    on_ground: bool,
    weapon: WeaponKind,
    team: Team,
    reloading: bool,
}

impl Remote {
    fn pose(&self, visible: bool) -> PlayerPose {
        PlayerPose {
            pos: self.pos,
            vel: self.vel,
            yaw: self.yaw,
            pitch: self.pitch,
            ducked: self.ducked,
            on_ground: self.on_ground,
            alive: self.alive,
            weapon: self.weapon,
            reloading: self.reloading,
            visible,
        }
    }
}

pub struct ClientGame {
    settings: Settings,
    socket: NetSocket,
    phase: Phase,
    startup: Option<Startup>,
    menu: Menu,
    server: Option<SocketAddr>,
    hosted: Option<Arc<AtomicBool>>,
    clock: f64,
    my_id: u8,
    move_cfg: MoveConfig,
    map: Option<Map>,
    server_name: String,
    /// Nonce sent with Connect; an official server signs it.
    connect_nonce: u32,
    /// The server proved it's official.
    official: bool,
    /// Client-side HUD mods (~/.config/strafe/hud) and the parts they hide.
    hud_mods: Option<HudMods>,
    hud_hidden: Vec<String>,
    /// Mod content being downloaded from the server, and content in use.
    download: Option<Downloader>,
    content: Option<ModContent>,
    visuals: Option<Visuals>,
    sounds: Sounds,
    /// Background music and ambience loops (wind, lava, torch, heartbeat).
    music: Option<Loop>,
    ambience: [Option<Loop>; 4],
    hud: HudState,

    // input
    yaw: f32,
    pitch: f32,
    paused: bool,
    jump_latch: bool,
    attack_latch: bool,
    alt_latch: bool,
    reload_latch: bool,
    select_latch: u8,
    last_weapon: WeaponKind,
    hammer_charging: bool,

    // prediction
    seq: u32,
    tick_acc: f32,
    pending: VecDeque<UserCmd>,
    pred: PlayerState,
    prev_pred: PlayerState,
    smooth: Vec3,
    duck_offset: f32,
    was_ducked: bool,
    step_dist: f32,
    last_health: i32,
    respawn_in: f32,
    jump_speed: f32,
    speed_eggs: eastereggs::SpeedEggs,
    air_eggs: eastereggs::AirEggs,
    death_eggs: eastereggs::DeathEggs,

    // server state
    server_time: f64,
    latest_tick: u32,
    snapshots: VecDeque<(u32, Vec<NetPlayer>)>,
    /// Projectiles from the newest snapshot and when it arrived.
    projectiles: Vec<NetProjectile>,
    projectiles_at: f64,
    /// Our own projectiles shown instantly until the server's copy arrives.
    fakes: Vec<(u16, ProjState)>,
    next_fake: u16,
    known_projectiles: Vec<u16>,
    /// Brief FOV widening after a translocation (1 -> 0).
    fov_kick: f32,
    /// Map item availability from the newest snapshot.
    items_up: Vec<bool>,
    /// Chat being typed: (text, team only).
    chat: Option<(String, bool)>,
    roster: Vec<NetPlayer>,
    remotes: Vec<Remote>,
    remote_steps: HashMap<u8, f32>,
    ack_event: u32,
    rtt: f32,
    time_left: f32,
    mode: GameMode,
    round: RoundInfo,
    team_scores: [i32; 2],
    frag_limit: u16,
    spectate: Option<u8>,

    // view effects
    anim: VmAnim,
    punch: f32,
    /// Screen-shake "trauma", 0..1; the shake is its square, so small hits are subtle.
    shake: f32,
    menu_orbit: f32,
    slash_t: Option<f32>,
    bolt_t: Option<f32>,
    inspect_t: Option<f32>,
}

impl ClientGame {
    pub fn new(settings: Settings, startup: Startup, sim: NetSim) -> anyhow::Result<Self> {
        let mut socket = NetSocket::bind("0.0.0.0:0", PROTOCOL_ID)?;
        socket.sim = sim;
        // Client-side HUD mods.
        let mut hud_mods = None;
        let mut hud_hidden = Vec::new();
        if let Some(dir) = hudmods::hud_dir().filter(|d| d.is_dir()) {
            match HudMods::new() {
                Ok(mut m) => {
                    m.load_dir(&dir);
                    hud_hidden = m.hidden_list();
                    if !m.loaded.is_empty() {
                        hud_mods = Some(m);
                    }
                }
                Err(e) => log::warn!("HUD mods unavailable: {e}"),
            }
        }
        Ok(Self {
            settings,
            socket,
            phase: Phase::Menu,
            startup: Some(startup),
            menu: Menu::new(),
            server: None,
            hosted: None,
            clock: 0.0,
            my_id: 0,
            move_cfg: MoveConfig::default(),
            map: None,
            server_name: String::new(),
            visuals: None,
            sounds: Sounds::new(),
            download: None,
            content: None,
            hud_mods,
            hud_hidden,
            connect_nonce: 0,
            official: false,
            music: None,
            ambience: [None, None, None, None],
            hud: HudState::default(),
            yaw: 0.0,
            pitch: 0.0,
            paused: false,
            jump_latch: false,
            attack_latch: false,
            alt_latch: false,
            reload_latch: false,
            select_latch: 0,
            last_weapon: WeaponKind::Machinegun,
            hammer_charging: false,
            seq: 0,
            tick_acc: 0.0,
            pending: VecDeque::new(),
            pred: PlayerState::default(),
            prev_pred: PlayerState::default(),
            smooth: Vec3::ZERO,
            duck_offset: 0.0,
            was_ducked: false,
            step_dist: 0.0,
            last_health: 100,
            respawn_in: 0.0,
            jump_speed: 0.0,
            speed_eggs: Default::default(),
            air_eggs: Default::default(),
            death_eggs: Default::default(),
            server_time: 0.0,
            latest_tick: 0,
            snapshots: VecDeque::new(),
            projectiles: Vec::new(),
            projectiles_at: 0.0,
            fakes: Vec::new(),
            next_fake: 0,
            known_projectiles: Vec::new(),
            fov_kick: 0.0,
            items_up: Vec::new(),
            chat: None,
            roster: Vec::new(),
            remotes: Vec::new(),
            remote_steps: HashMap::new(),
            ack_event: 0,
            rtt: 0.0,
            time_left: 0.0,
            mode: GameMode::Deathmatch,
            round: RoundInfo::default(),
            team_scores: [0; 2],
            frag_limit: 0,
            spectate: None,
            anim: VmAnim::default(),
            punch: 0.0,
            shake: 0.0,
            menu_orbit: 0.0,
            slash_t: None,
            bolt_t: None,
            inspect_t: None,
        })
    }

    fn send(&mut self, msg: &ClientMsg) {
        if let Some(addr) = self.server {
            let _ = self.socket.send(addr, msg);
        }
    }

    fn name_of(&self, id: u8) -> String {
        self.roster.iter().find(|p| p.id == id).map_or_else(|| format!("#{id}"), |p| p.name.clone())
    }

    fn team_of(&self, id: u8) -> Team {
        self.roster.iter().find(|p| p.id == id).map_or(Team::None, |p| p.team)
    }

    fn my_team(&self) -> Team {
        self.team_of(self.my_id)
    }

    fn color_of(&self, id: u8) -> [f32; 3] {
        color_for(self.mode, self.team_of(id), id)
    }

    fn outfit_of(&self, id: u8) -> Outfit {
        match (self.mode.is_team(), self.team_of(id)) {
            (true, Team::Red) => Outfit::Red,
            (true, Team::Blue) => Outfit::Blue,
            _ => outfit_from_rgb(player_color(id)),
        }
    }

    fn render_tick(&self) -> f64 {
        ((self.server_time - INTERP_DELAY) / TICK_DT as f64).max(0.0)
    }

    fn frozen(&self) -> bool {
        self.mode == GameMode::Rounds && self.round.phase == RoundPhase::Freeze
    }

    fn zoom_fov(&self) -> Option<f32> {
        let w = &self.pred.weapon;
        let fovs = w.current.def().zoom_fovs;
        (w.zoom > 0 && self.pred.alive).then(|| fovs[(w.zoom - 1) as usize])
    }

    // ------------------------------------------------------------- sessions

    /// Switch to a server's mod content (`None` = vanilla look and sound).
    fn use_content(&mut self, ctx: &mut Context, content: Option<ModContent>, reload_map: bool) {
        if self.sounds.modded {
            self.sounds = Sounds::new();
            self.restart_loops();
        }
        if let Some(c) = &content {
            if self.sounds.apply_content(c) {
                self.restart_loops();
            }
        }
        if let Some(v) = self.visuals.as_mut() {
            v.apply_content(ctx, content.as_ref());
        }
        self.content = content;
        if reload_map {
            if let Some(src) = self.map.as_ref().map(|m| m.source.clone()) {
                let _ = self.load_map(ctx, &src);
            }
        }
    }

    /// Music and ambience restart (picking up replaced sounds).
    fn restart_loops(&mut self) {
        self.music = None;
        self.ambience = [None, None, None, None];
    }

    /// Request mod content chunks; apply the content once it's all here.
    fn update_download(&mut self, ctx: &mut Context) {
        let Some(d) = &mut self.download else { return };
        let requests = d.requests();
        let done = d.done();
        for r in requests {
            self.send(&r);
        }
        if done {
            let d = self.download.take().unwrap();
            match d.finish() {
                Ok(content) => {
                    let n = content.files.len();
                    self.use_content(ctx, Some(content), true);
                    self.push_info(format!("Loaded {n} mod files"), [0.6, 0.9, 1.0]);
                }
                Err(e) => self.push_info(format!("Mod download failed: {e}"), [1.0, 0.4, 0.3]),
            }
        }
    }

    fn reset_session(&mut self, ctx: &mut Context) {
        self.download = None;
        let _ = crate::shared::weapons::set_weapon_table(None);
        if self.content.is_some() || self.sounds.modded || !crate::shared::weapons::vanilla_weapons() {
            self.use_content(ctx, None, false);
        }
        self.pending.clear();
        self.snapshots.clear();
        self.projectiles.clear();
        self.fakes.clear();
        self.items_up.clear();
        self.chat = None;
        self.roster.clear();
        self.remotes.clear();
        self.pred = PlayerState::default();
        self.prev_pred = self.pred;
        self.seq = 0;
        self.ack_event = 0;
        self.latest_tick = 0;
        self.server_time = 0.0;
        self.rtt = 0.0;
        self.hud = HudState::default();
        self.spectate = None;
        self.paused = false;
        if let Some(v) = self.visuals.as_mut() {
            v.clear(ctx);
        }
    }

    fn connect(&mut self, ctx: &mut Context, addr: SocketAddr, password: String) {
        self.reset_session(ctx);
        self.connect_nonce = menu::random_u32();
        self.official = false;
        self.server = Some(addr);
        self.phase = Phase::Connecting { addr, password, elapsed: 0.0, resend: 0.0 };
    }

    fn host(&mut self, ctx: &mut Context, cfg: ServerConfig) {
        let port = cfg.port;
        match Server::new(cfg, true) {
            Ok(server) => {
                let stop = Arc::new(AtomicBool::new(false));
                let flag = stop.clone();
                std::thread::spawn(move || server.run(flag, None));
                self.hosted = Some(stop);
                self.connect(ctx, SocketAddr::from(([127, 0, 0, 1], port)), self.settings.host_password.clone());
            }
            Err(e) => {
                self.menu.message = Some(format!("Can't host on port {port}: {e}"));
                self.phase = Phase::Menu;
            }
        }
    }

    fn host_from_settings(&mut self, ctx: &mut Context) {
        let st = &self.settings;
        let cfg = ServerConfig {
            name: st.host_name.clone(),
            password: st.host_password.clone(),
            mode: st.host_mode,
            bots: st.host_bots,
            bot_skill: st.host_skill,
            port: DEFAULT_PORT,
            ..Default::default()
        };
        let mut cfg = cfg;
        let all: Vec<String> = crate::shared::map::BUILTIN_MAPS.iter().map(|(n, _)| n.to_string()).collect();
        if st.host_mods != "none" && !st.host_mods.is_empty() {
            cfg.mods = vec![st.host_mods.clone()];
        }
        if st.host_map == "rotation" {
            cfg.rotation = all;
        } else {
            // Built-in maps resolve now; mod maps once the server loads its mods.
            let known = crate::shared::map::BUILTIN_MAPS.iter().any(|(n, _)| *n == st.host_map) || menu::mod_maps(&st.host_mods).contains(&st.host_map);
            cfg.map_name = Some(if known { st.host_map.clone() } else { "arena".into() });
        }
        self.host(ctx, cfg);
    }

    /// Leave the game and go back to the main menu.
    fn disconnect(&mut self, ctx: &mut Context, message: Option<String>) {
        for _ in 0..3 {
            self.send(&ClientMsg::Disconnect);
        }
        self.socket.flush();
        if let Some(stop) = self.hosted.take() {
            stop.store(true, Ordering::Relaxed);
        }
        self.server = None;
        self.reset_session(ctx);
        self.phase = Phase::Menu;
        self.menu.message = message;
        ctx.set_cursor_grabbed(false);
    }

    fn load_map(&mut self, ctx: &mut Context, source: &str) -> anyhow::Result<()> {
        let map = Map::parse(source)?;
        if let Some(v) = &mut self.visuals {
            v.load_map(ctx, &map);
        }
        self.map = Some(map);
        Ok(())
    }

    // ------------------------------------------------------------------ net

    fn receive(&mut self, ctx: &mut Context) {
        while let Some((from, msg)) = self.socket.recv::<ServerMsg>() {
            if let ServerMsg::Info(info) = msg {
                self.menu.on_info(from, info, &self.settings);
                continue;
            }
            if let ServerMsg::ServerList { nonce, servers, .. } = msg {
                self.menu.on_server_list(nonce, &servers, &mut self.socket);
                continue;
            }
            if Some(from) != self.server {
                continue;
            }
            match msg {
                ServerMsg::Welcome { id, map, cfg, server_name, mode, weapons, content, official, .. } => {
                    self.official = official.as_ref().is_some_and(|p| {
                        p.verify(&crate::shared::official::trusted_keys(), self.connect_nonce, &server_name, crate::server::anticheat::now_unix())
                    });
                    let Phase::Connecting { addr, .. } = &self.phase else { continue };
                    let addr = *addr;
                    // The server's (possibly modded) weapons, for prediction and visuals.
                    if let Err(e) = crate::shared::weapons::set_weapon_table(Some(&weapons)) {
                        self.disconnect(ctx, Some(format!("Bad weapons from server: {e}")));
                        continue;
                    }
                    self.use_content(ctx, None, false);
                    if !content.is_empty() {
                        self.download = Some(Downloader::new(content));
                    }
                    match self.load_map(ctx, &map) {
                        Ok(()) => {
                            self.my_id = id;
                            self.move_cfg = cfg;
                            self.mode = mode;
                            self.server_name = server_name.clone();
                            self.phase = Phase::Playing;
                            if self.hosted.is_none() {
                                self.settings.add_recent(&addr.to_string());
                                self.settings.save();
                            }
                            let badge = if self.official { "OFFICIAL  -  " } else { "" };
                            self.hud.banner = Some((format!("{badge}{server_name}  -  {}   (ESC for menu)", mode.title()), 5.0));
                        }
                        Err(e) => self.disconnect(ctx, Some(format!("Bad map from server: {e}"))),
                    }
                }
                ServerMsg::Reject { reason } => self.disconnect(ctx, Some(format!("Disconnected: {reason}"))),
                ServerMsg::ChangeMap { map, mode } => {
                    if matches!(self.phase, Phase::Playing) && self.load_map(ctx, &map).is_ok() {
                        self.mode = mode;
                        self.hud.banner = Some((format!("{}  -  {}", self.map.as_ref().unwrap().name, mode.title()), 4.0));
                    }
                }
                ServerMsg::Snapshot(s) => {
                    if matches!(self.phase, Phase::Playing) {
                        self.on_snapshot(ctx, *s);
                    }
                }
                ServerMsg::Info(_) | ServerMsg::ServerList { .. } => {}
                ServerMsg::MoveConfig(cfg) => self.move_cfg = cfg,
                ServerMsg::Chunk { index, chunk, data } => {
                    if let Some(d) = &mut self.download {
                        d.on_chunk(index, chunk, &data);
                    }
                }
            }
        }
    }

    fn on_snapshot(&mut self, ctx: &mut Context, s: Snapshot) {
        if s.echo_time > 0.0 {
            let sample = ((self.clock - s.echo_time) * 1000.0) as f32;
            self.rtt = if self.rtt == 0.0 { sample } else { self.rtt + (sample - self.rtt) * 0.1 };
        }
        if s.tick > self.latest_tick {
            self.latest_tick = s.tick;
            let target = s.tick as f64 * TICK_DT as f64;
            if self.server_time == 0.0 || (target - self.server_time).abs() > 0.5 {
                self.server_time = target;
            } else {
                self.server_time += (target - self.server_time) * 0.1;
            }
            self.time_left = s.time_left;
            self.mode = s.mode;
            self.round = s.round;
            self.team_scores = s.team_scores;
            self.frag_limit = s.frag_limit;
            self.snapshots.push_back((s.tick, s.players.clone()));
            // A new server projectile of ours replaces the oldest matching fake.
            for p in s.projectiles.iter().filter(|p| p.owner == self.my_id && !self.known_projectiles.contains(&p.id)) {
                if let Some(i) = self.fakes.iter().position(|(_, f)| f.kind == p.kind) {
                    self.fakes.remove(i);
                }
            }
            self.known_projectiles = s.projectiles.iter().map(|p| p.id).collect();
            self.projectiles = s.projectiles;
            self.projectiles_at = self.clock;
            self.items_up = s.items;
            while self.snapshots.front().is_some_and(|(t, _)| *t + 128 < s.tick) {
                self.snapshots.pop_front();
            }
            self.roster = s.players;
            if let Some(you) = s.you {
                self.reconcile(ctx, you.state, you.last_cmd);
                self.respawn_in = you.respawn_in;
            }
        }
        for (id, event) in s.events {
            if id > self.ack_event {
                self.ack_event = id;
                self.on_event(ctx, event);
            }
        }
    }

    fn reconcile(&mut self, ctx: &mut Context, server_state: PlayerState, last_cmd: u32) {
        let Some(map) = &self.map else { return };
        let was_alive = self.pred.alive;
        if server_state.alive && server_state.health < self.last_health && was_alive {
            self.hud.damage_flash = 1.0;
            ctx.audio.play(self.sounds.hurt.get(), 0.6);
        }
        self.last_health = server_state.health;

        self.pending.retain(|c| c.seq > last_cmd);
        let mut st = server_state;
        for cmd in &self.pending {
            simulate(self.my_id, &mut st, cmd, &self.move_cfg, map, TICK_DT);
        }
        if !was_alive && st.alive {
            self.yaw = st.yaw;
            self.pitch = 0.0;
            self.prev_pred = st;
            self.smooth = Vec3::ZERO;
            self.hud.killed_by = None;
            self.spectate = None;
        } else {
            let correction = st.mv.pos - self.pred.mv.pos;
            if correction.length() < 2.0 {
                self.prev_pred.mv.pos += correction;
                self.smooth -= correction;
            } else {
                self.prev_pred = st;
                self.smooth = Vec3::ZERO;
            }
        }
        self.pred = st;
    }

    fn remote(&self, id: u8) -> Option<Remote> {
        self.remotes.iter().find(|r| r.id == id).copied()
    }

    fn on_event(&mut self, ctx: &mut Context, event: GameEvent) {
        match event {
            GameEvent::Kill { killer, victim, weapon, tricks: flags, score } => {
                let (kn, vn) = (self.name_of(killer), self.name_of(victim));
                if killer == self.my_id {
                    ctx.audio.play(&self.sounds.kill, 0.5);
                    let names = tricks::names(flags);
                    let title = if names.is_empty() { "ELIMINATED".to_string() } else { format!("{}!", names.join(" + ")) };
                    self.hud.popup = Some((title, format!("{vn}   +{score}"), 2.5));
                    if victim != self.my_id {
                        self.death_eggs.killed();
                        let dist = self.remote(victim).map_or(0.0, |r| r.pos.distance(self.pred.mv.pos));
                        if let Some(line) = eastereggs::kill_reply(weapon, dist) {
                            self.push_info(line.to_string(), [1.0; 3]);
                        }
                    }
                }
                if victim == self.my_id {
                    self.hud.killed_by = Some(format!("Killed by {kn} ({})", weapon.def().name));
                    if let Some(line) = self.death_eggs.died(None) {
                        self.push_info(line.to_string(), [1.0; 3]);
                    }
                }
                let killer_pos = if killer == self.my_id { Some(self.pred.mv.pos) } else { self.remote(killer).map(|r| r.pos) };
                if let (Some(from), Some(v), Some(vis)) = (killer_pos, self.remote(victim), self.visuals.as_mut()) {
                    vis.on_death(victim, from, v.pos);
                }
                let (killer_color, victim_color) = (self.color_of(killer), self.color_of(victim));
                self.hud.feed.push(KillFeedEntry {
                    killer: kn,
                    killer_id: killer,
                    victim: vn,
                    victim_id: victim,
                    killer_color,
                    victim_color,
                    weapon,
                    tricks: flags,
                    info: None,
                    age: 0.0,
                });
            }
            GameEvent::Announce { player, what } => {
                let name = self.name_of(player);
                let title = what.title();
                if player == self.my_id {
                    let snd = match what {
                        Announcement::Multi(n) => &self.sounds.multi[(n as usize).clamp(2, 5) - 2],
                        Announcement::Spree(_) => &self.sounds.spree,
                        Announcement::FirstBlood => &self.sounds.first_blood,
                    };
                    ctx.audio.play(snd, 0.7);
                    self.hud.banner = Some((title, 2.5));
                } else {
                    // Everyone hears big moments, quieter.
                    if !matches!(what, Announcement::Multi(_)) {
                        let snd = if matches!(what, Announcement::FirstBlood) { &self.sounds.first_blood } else { &self.sounds.spree };
                        ctx.audio.play(snd, 0.35);
                    }
                    self.push_info(format!("{name}: {title}"), [1.0, 0.6, 0.25]);
                }
            }
            GameEvent::Hit { shooter, victim, headshot, damage } => {
                if victim == self.my_id && shooter != self.my_id {
                    // Show where it came from, and shake with the size of the hit.
                    if let Some(r) = self.remote(shooter) {
                        self.hud.damage_from.push((r.pos, 1.0));
                    }
                    self.shake = (self.shake + 0.2 + damage as f32 / 120.0).min(1.0);
                }
                if shooter == self.my_id {
                    self.hud.hitmarker = 0.25;
                    self.hud.hitmarker_head = headshot;
                    let s = if headshot { &self.sounds.headshot } else { &self.sounds.hit };
                    ctx.audio.play(s, 0.45);
                }
                if let (Some(r), Some(v)) = (self.remote(victim), self.visuals.as_mut()) {
                    let hb = hitboxes(r.pos, r.ducked);
                    let at = if headshot { hb.head_center } else { (hb.body_min + hb.body_max) * 0.5 + Vec3::Y * 0.3 };
                    v.blood(ctx, at, headshot);
                }
            }
            GameEvent::Shot { shooter, weapon, from, to, impacts } => {
                if shooter == self.my_id {
                    return; // predicted locally
                }
                play_world(ctx, self.map.as_ref(), self.sounds.fire(weapon, false), from, 1.0);
                let remote = self.remote(shooter);
                if let Some(v) = self.visuals.as_mut() {
                    let muzzle = remote.map_or(from, |r| v.remote_muzzle(shooter, &r.pose(true)));
                    if let Some(r) = remote {
                        v.on_remote_shot(ctx, shooter, &r.pose(true));
                    }
                    let melee = weapon.def().fire == FireMode::Melee;
                    match weapon.def().beam {
                        _ if melee => {
                            if !impacts.is_empty() || to.distance(from) < weapon.def().range - 0.01 {
                                v.hammer_blast(ctx, to);
                            }
                        }
                        Beam::Shock | Beam::Lightning | Beam::Rail => v.beam(ctx, muzzle, to, weapon.def().beam),
                        Beam::None => {}
                        Beam::Tracer => {
                            v.tracer(ctx, muzzle, to, Vec3::new(1.0, 0.85, 0.5));
                            v.muzzle_flash(ctx, muzzle, (to - from).normalize_or(Vec3::NEG_Z), weapon);
                        }
                    }
                    if !melee {
                        for (p, n) in impacts {
                            v.impact(ctx, p, n);
                        }
                    }
                }
            }
            GameEvent::Pellets { shooter, weapon, from, ends, impacts } => {
                if shooter == self.my_id {
                    return; // predicted locally
                }
                play_world(ctx, self.map.as_ref(), self.sounds.fire(weapon, false), from, 1.0);
                let remote = self.remote(shooter);
                if let Some(v) = self.visuals.as_mut() {
                    let muzzle = remote.map_or(from, |r| v.remote_muzzle(shooter, &r.pose(true)));
                    if let Some(r) = remote {
                        v.on_remote_shot(ctx, shooter, &r.pose(true));
                    }
                    v.pellets(ctx, muzzle, &ends);
                    for (p, n) in impacts {
                        v.impact(ctx, p, n);
                    }
                }
            }
            GameEvent::Info { text } => self.hud.feed.push(KillFeedEntry {
                killer: String::new(),
                killer_id: 0,
                victim: String::new(),
                victim_id: 0,
                killer_color: [1.0; 3],
                victim_color: [1.0; 3],
                weapon: WeaponKind::Hammer,
                tricks: 0,
                info: Some(text),
                age: 0.0,
            }),
            GameEvent::Pickup { player, item } => {
                let Some(it) = self.map.as_ref().and_then(|m| m.items.get(item as usize)).copied() else { return };
                if let Some(up) = self.items_up.get_mut(item as usize) {
                    *up = false;
                }
                let snd = match it.kind {
                    ItemKind::Weapon(_) => &self.sounds.pickup_weapon,
                    ItemKind::Health => &self.sounds.pickup_health,
                    ItemKind::Mega => &self.sounds.pickup_mega,
                    ItemKind::Armor | ItemKind::HeavyArmor => &self.sounds.pickup_armor,
                };
                play_world(ctx, self.map.as_ref(), snd, it.pos, if player == self.my_id { 0.8 } else { 0.5 });
                if player == self.my_id {
                    self.push_info(format!("You got the {}", it.kind.name()), [1.0, 0.8, 0.3]);
                }
            }
            GameEvent::Chat { from, text, team } => {
                if team.is_some_and(|t| t != self.my_team()) {
                    return;
                }
                let name = self.name_of(from);
                let color = self.color_of(from);
                let prefix = if team.is_some() { " (team):" } else { ":" };
                ctx.audio.play(&self.sounds.hit, 0.2);
                self.hud.feed.push(KillFeedEntry {
                    killer: String::new(),
                    killer_id: 0,
                    victim: name,
                    victim_id: from,
                    killer_color: color,
                    victim_color: color,
                    weapon: WeaponKind::Hammer,
                    tricks: 0,
                    info: Some(format!("{prefix} {text}")),
                    age: -4.0,
                });
            }
            GameEvent::Message { to, text } => {
                if to.is_none() || to == Some(self.my_id) {
                    self.push_info(text, [0.6, 0.9, 1.0]);
                }
            }
            GameEvent::Banner { text } => self.hud.banner = Some((text, 3.5)),
            GameEvent::Died { victim, cause } => {
                let name = self.name_of(victim);
                let phrase = death_phrase(&cause);
                if victim == self.my_id {
                    self.hud.killed_by = Some(format!("You {phrase}"));
                    if let Some(line) = self.death_eggs.died(Some(&cause)) {
                        self.push_info(line.to_string(), [1.0; 3]);
                    }
                }
                let color = self.color_of(victim);
                self.hud.feed.push(KillFeedEntry {
                    killer: String::new(),
                    killer_id: 0,
                    victim: name,
                    victim_id: victim,
                    killer_color: color,
                    victim_color: color,
                    weapon: WeaponKind::Hammer,
                    tricks: 0,
                    info: Some(phrase),
                    age: 0.0,
                });
            }
            GameEvent::Explosion { pos, radius, combo } => {
                let snd = if combo { &self.sounds.combo } else { self.sounds.explosion.get() };
                play_world(ctx, self.map.as_ref(), snd, pos, if combo { 1.6 } else { 1.2 });
                // The nearest surface within reach gets a scorch mark.
                let ground = self.map.as_ref().and_then(|m| {
                    [Vec3::NEG_Y, Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z, Vec3::Y]
                        .iter()
                        .map(|d| m.world.trace_ray(pos, pos + *d * 0.6))
                        .filter(|tr| tr.hit())
                        .min_by(|a, b| a.fraction.total_cmp(&b.fraction))
                        .map(|tr| (tr.end, tr.normal))
                });
                if let Some(v) = self.visuals.as_mut() {
                    v.explosion(ctx, pos, radius, combo, ground);
                }
                // Screen shake and a view kick for nearby blasts.
                let d = pos.distance(ctx.camera.position);
                let reach = radius * 3.5;
                if d < reach {
                    let k = 1.0 - d / reach;
                    self.punch += k * 0.05;
                    self.shake = (self.shake + k * if combo { 0.9 } else { 0.7 }).min(1.0);
                }
            }
            GameEvent::Pad { player, pos } => {
                if player != self.my_id {
                    play_world(ctx, self.map.as_ref(), &self.sounds.jumppad, pos, 1.0);
                }
            }
            GameEvent::Teleport { player, from, to } => {
                if player == self.my_id {
                    return; // predicted locally
                }
                play_world(ctx, self.map.as_ref(), &self.sounds.teleport, from, 0.7);
                play_world(ctx, self.map.as_ref(), &self.sounds.teleport, to, 0.9);
                if let Some(v) = self.visuals.as_mut() {
                    v.teleport_flash(ctx, from);
                    v.teleport_flash(ctx, to);
                }
            }
            GameEvent::Launch { shooter, weapon, alt } => {
                if shooter == self.my_id {
                    return; // already played locally
                }
                let remote = self.remote(shooter);
                let at = remote.map_or(ctx.camera.position, |r| r.pos + Vec3::Y * 1.4);
                play_world(ctx, self.map.as_ref(), self.sounds.fire(weapon, alt), at, 1.0);
                if let (Some(r), Some(v)) = (remote, self.visuals.as_mut()) {
                    let muzzle = v.remote_muzzle(shooter, &r.pose(true));
                    v.on_remote_shot(ctx, shooter, &r.pose(true));
                    if weapon != WeaponKind::Translocator {
                        v.muzzle_flash(ctx, muzzle, crate::shared::weapons::view_dir(r.yaw, r.pitch), weapon);
                    }
                }
            }
            GameEvent::RoundStart { round } => {
                self.hud.banner = Some((format!("ROUND {round}"), 2.5));
            }
            GameEvent::RoundEnd { winner } => {
                let text = match winner {
                    Team::None => "ROUND DRAW".to_string(),
                    t => format!("{} WINS THE ROUND", t.name()),
                };
                if winner != Team::None {
                    ctx.audio.play(if winner == self.my_team() { &self.sounds.kill } else { self.sounds.hurt.get() }, 0.6);
                }
                self.hud.banner = Some((text, 4.0));
            }
            GameEvent::MatchOver { winner, team } => {
                let text = if team != Team::None {
                    format!("MATCH OVER  -  {} TEAM WINS   (MVP {})", team.name(), self.name_of(winner))
                } else {
                    format!("MATCH OVER  -  {} WINS", self.name_of(winner))
                };
                self.hud.banner = Some((text, 7.0));
            }
        }
    }

    fn push_info(&mut self, text: String, _color: [f32; 3]) {
        self.hud.feed.push(KillFeedEntry {
            killer: String::new(),
            killer_id: 0,
            victim: String::new(),
            victim_id: 0,
            killer_color: [1.0; 3],
            victim_color: [1.0; 3],
            weapon: WeaponKind::Hammer,
            tricks: 0,
            info: Some(text),
            age: -2.0,
        });
    }

    // ---------------------------------------------------------------- input

    /// Music and level ambience: loops whose volume follows where you are.
    fn update_audio(&mut self, ctx: &mut Context) {
        if !ctx.audio.is_enabled() {
            return;
        }
        let master = self.settings.volume;
        let playing = matches!(self.phase, Phase::Playing) && !self.paused;
        if self.music.is_none() {
            self.music = ctx.audio.play_loop(&self.sounds.music, 0.0);
            let s = &self.sounds;
            self.ambience = [&s.wind, &s.lava, &s.torch, &s.heartbeat].map(|snd| ctx.audio.play_loop(snd, 0.0));
        }
        let in_game = matches!(self.phase, Phase::Playing);
        if let Some(m) = &self.music {
            m.set_volume(self.settings.music * master * if in_game { 0.55 } else { 1.0 });
        }
        let cam = ctx.camera.position;
        let (mut lava, mut torch) = (0.0f32, 0.0f32);
        if let (true, Some(map)) = (playing, &self.map) {
            for (lo, hi) in &map.lava {
                let d = cam.clamp(*lo, *hi).distance(cam);
                lava = lava.max(1.0 - d / 14.0);
            }
            for (pos, _) in &map.torches {
                torch = torch.max(1.0 - pos.distance(cam) / 7.0);
            }
        }
        let low_health = playing && self.pred.alive && self.pred.health <= 30;
        if playing {
            if let Some(shout) = self.speed_eggs.update(self.pred.mv.horizontal_speed() * UNITS_PER_METER, self.pred.alive) {
                self.hud.banner = Some((shout.to_string(), 2.0));
            }
        }
        let wind = if playing { 0.1 } else { 0.0 };
        let volumes = [wind, lava.max(0.0) * 0.45, torch.max(0.0) * 0.3, if low_health { 0.55 } else { 0.0 }];
        for (l, v) in self.ambience.iter().zip(volumes) {
            if let Some(l) = l {
                l.set_volume(v * master);
            }
        }
    }

    fn handle_input(&mut self, ctx: &mut Context) {
        let input = ctx.input.clone();
        if input.key_pressed(KeyCode::F11) {
            let fs = ctx.is_fullscreen();
            ctx.set_fullscreen(!fs);
        }
        if matches!(self.phase, Phase::Demo(_)) {
            return; // the demo viewer handles its own input
        }
        if !matches!(self.phase, Phase::Playing) {
            ctx.set_cursor_grabbed(false);
            return;
        }
        // Chat: Y = everyone, U = team. While typing, game input is ignored.
        if let Some((text, team)) = &mut self.chat {
            let mut typed = input.typed_text().to_string();
            if text.is_empty() && (typed == "y" || typed == "u" || typed == "Y" || typed == "U") {
                typed.clear(); // the key that opened the chat
            }
            for c in typed.chars() {
                if text.len() < 120 && (c.is_ascii_graphic() || c == ' ') {
                    text.push(c);
                }
            }
            if input.key_pressed(KeyCode::Backspace) {
                text.pop();
            }
            if input.key_pressed(KeyCode::Enter) || input.key_pressed(KeyCode::NumpadEnter) {
                let (text, team) = (text.clone(), *team);
                self.chat = None;
                if let Some(reply) = eastereggs::cheat_reply(&text) {
                    self.push_info(reply.to_string(), [1.0; 3]);
                } else if !text.trim().is_empty() {
                    self.send(&ClientMsg::Chat { text, team });
                }
            } else if input.key_pressed(KeyCode::Escape) {
                self.chat = None;
            }
            return;
        }
        if !self.paused && ctx.is_cursor_grabbed() && (input.key_pressed(KeyCode::KeyY) || input.key_pressed(KeyCode::KeyU)) {
            self.chat = Some((String::new(), input.key_pressed(KeyCode::KeyU)));
            return;
        }
        if input.key_pressed(KeyCode::Escape) {
            self.paused = !self.paused;
        }
        if !ctx.is_cursor_grabbed() && !self.paused && input.mouse_pressed(MouseButton::Left) {
            ctx.set_cursor_grabbed(true);
            return;
        }
        ctx.set_cursor_grabbed(!self.paused);
        if self.paused || !ctx.is_cursor_grabbed() {
            return;
        }
        if input.key_pressed(KeyCode::KeyF) && self.pred.alive && self.pred.weapon.reload == 0.0 {
            self.inspect_t = Some(0.0);
        }
        if input.key_pressed(KeyCode::KeyM) && self.mode.is_team() {
            let team = self.my_team().other();
            self.send(&ClientMsg::ChangeTeam { team });
        }

        let mut sens = (0.022f32).to_radians() * self.settings.sensitivity;
        if let Some(z) = self.zoom_fov() {
            sens *= (z.to_radians() * 0.5).tan() / (self.settings.fov.to_radians() * 0.5).tan();
        }
        let d = input.mouse_delta();
        self.yaw = (self.yaw + d.x * sens).rem_euclid(std::f32::consts::TAU);
        self.pitch = (self.pitch - d.y * sens).clamp(-1.55, 1.55);
        self.anim.sway = (self.anim.sway + d * 0.002).clamp(Vec2::splat(-1.0), Vec2::splat(1.0));

        if !self.pred.alive && input.mouse_pressed(MouseButton::Left) {
            self.next_spectate();
        }
        self.jump_latch |= input.key_pressed(KeyCode::Space) || input.scroll() != 0.0;
        self.attack_latch |= input.mouse_pressed(MouseButton::Left);
        self.alt_latch |= input.mouse_pressed(MouseButton::Right);
        self.reload_latch |= input.key_pressed(KeyCode::KeyR);
        let keys = [
            KeyCode::Digit1,
            KeyCode::Digit2,
            KeyCode::Digit3,
            KeyCode::Digit4,
            KeyCode::Digit5,
            KeyCode::Digit6,
            KeyCode::Digit7,
            KeyCode::Digit8,
            KeyCode::Digit9,
        ];
        for (slot, key) in (1..).zip(keys) {
            if input.key_pressed(key) {
                self.select_latch = slot;
            }
        }
        if input.key_pressed(KeyCode::KeyT) || input.key_pressed(KeyCode::Digit0) {
            self.select_latch = WeaponKind::Translocator.slot();
        }
        if input.key_pressed(KeyCode::KeyQ) {
            self.select_latch = self.last_weapon.slot();
        }
    }

    fn make_cmd(&mut self, ctx: &Context) -> UserCmd {
        let i = &ctx.input;
        let active = ctx.is_cursor_grabbed() && !self.paused && self.chat.is_none();
        let mut cmd = UserCmd { yaw: self.yaw, pitch: self.pitch, ..Default::default() };
        if active {
            cmd.forward = i.axis(KeyCode::KeyS, KeyCode::KeyW) as i8;
            cmd.side = i.axis(KeyCode::KeyA, KeyCode::KeyD) as i8;
            let mut b = 0;
            if i.key_down(KeyCode::Space) || self.jump_latch {
                b |= buttons::JUMP;
            }
            if i.key_down(KeyCode::ControlLeft) || i.key_down(KeyCode::KeyC) {
                b |= buttons::CROUCH;
            }
            if i.key_down(KeyCode::ShiftLeft) {
                b |= buttons::WALK;
            }
            if i.mouse_down(MouseButton::Left) || self.attack_latch {
                b |= buttons::ATTACK;
            }
            if i.mouse_down(MouseButton::Right) || self.alt_latch {
                b |= buttons::ALT;
            }
            if i.key_down(KeyCode::KeyR) || self.reload_latch {
                b |= buttons::RELOAD;
            }
            cmd.buttons = b;
            cmd.select = self.select_latch;
        }
        if self.frozen() {
            freeze_cmd(&mut cmd);
        }
        self.jump_latch = false;
        self.attack_latch = false;
        self.alt_latch = false;
        self.reload_latch = false;
        self.select_latch = 0;
        cmd
    }

    fn next_spectate(&mut self) {
        let team = self.my_team();
        let candidates: Vec<u8> = self
            .remotes
            .iter()
            .filter(|r| r.alive && (!self.mode.is_team() || r.team == team))
            .map(|r| r.id)
            .collect();
        if candidates.is_empty() {
            self.spectate = None;
            return;
        }
        let next = match self.spectate.and_then(|cur| candidates.iter().position(|&c| c == cur)) {
            Some(i) => candidates[(i + 1) % candidates.len()],
            None => candidates[0],
        };
        self.spectate = Some(next);
    }

    // ------------------------------------------------------------ simulate

    fn run_tick(&mut self, ctx: &mut Context) {
        let Some(map) = self.map.take() else { return };
        self.seq += 1;
        let mut cmd = self.make_cmd(ctx);
        cmd.seq = self.seq;
        cmd.view_tick = self.render_tick() as f32;
        let before = self.pred.weapon.current;
        self.prev_pred = self.pred;
        let ev = simulate(self.my_id, &mut self.pred, &cmd, &self.move_cfg, &map, TICK_DT);
        if self.pred.weapon.current != before {
            self.last_weapon = before;
        }
        self.on_local_events(ctx, &map, ev, &cmd);
        self.map = Some(map);

        self.pending.push_back(cmd);
        while self.pending.len() > 128 {
            self.pending.pop_front();
        }
        let cmds: Vec<UserCmd> = self.pending.iter().rev().take(8).rev().copied().collect();
        let msg = ClientMsg::Input { cmds, ack_event: self.ack_event, client_time: self.clock, rtt_ms: self.rtt as u16 };
        self.send(&msg);
    }

    fn on_local_events(&mut self, ctx: &mut Context, map: &Map, ev: SimEvents, cmd: &UserCmd) {
        // Impact hammer wind-up.
        let charging = self.pred.weapon.charge > 0.0;
        if charging && !self.hammer_charging {
            ctx.audio.play(&self.sounds.hammer_charge, 0.45);
        }
        self.hammer_charging = charging;
        if let Some(shot) = ev.weapon.shot {
            let def = shot.weapon.def();
            ctx.audio.play(self.sounds.fire(shot.weapon, shot.alt), 0.55);
            // Heavier guns kick the viewmodel harder and shake the screen.
            self.anim.kick = (def.recoil / 0.03).clamp(0.5, 2.2);
            self.punch += def.recoil * 0.6;
            let shake = match (shot.weapon.look(), shot.alt) {
                (WeaponKind::Shotgun, _) => 0.38,
                (WeaponKind::Flak, _) | (WeaponKind::Railgun, false) => 0.3,
                (WeaponKind::Rocket, true) => 0.42,
                (WeaponKind::Rocket, false) => 0.25,
                (WeaponKind::Hammer, _) => 0.15 + shot.power * 0.45,
                (WeaponKind::Grenade, _) | (WeaponKind::Shock, _) => 0.14,
                (WeaponKind::Machinegun, _) => 0.07,
                _ => 0.0,
            };
            self.shake = (self.shake + shake).min(1.0);
            self.inspect_t = None;
            match shot.weapon.look() {
                WeaponKind::Hammer => self.slash_t = Some(0.0),
                WeaponKind::Railgun | WeaponKind::Shotgun => self.bolt_t = Some(0.0),
                _ => {}
            }
            let cam = view_rotation(self.yaw, self.pitch);
            if let Some(v) = self.visuals.as_mut() {
                v.local_shell(ctx, self.pred.mv.eye(), cam, shot.weapon);
            }
            let rot = cam;
            let muzzle = self.visuals.as_ref().map_or(shot.origin, |v| self.pred.mv.eye() + rot * v.muzzle_offset(shot.weapon));
            let team = self.my_team();
            // Nearest enemy (as we see them) along a ray.
            let enemy_dist = |remotes: &[Remote], dir: Vec3| {
                remotes
                    .iter()
                    .filter(|r| r.alive && (team == Team::None || r.team != team))
                    .filter_map(|r| ray_player(shot.origin, dir, r.pos, r.ducked).map(|(d, _)| d))
                    .fold(f32::INFINITY, f32::min)
            };
            // Predict our own projectiles (the translocator disc is in the player simulation).
            let launched = match (shot.alt, def.fire, def.alt) {
                (true, _, AltMode::Projectiles { kind, count, spread, fan, .. }) => Some((kind, count, spread, fan)),
                (false, FireMode::Projectiles { kind, count, spread, fan }, _) => Some((kind, count, spread, fan)),
                _ => None,
            };
            if let Some((kind, count, spread, fan)) = launched {
                if kind == ProjectileKind::TransDisc {
                    self.fakes.retain(|(_, f)| f.kind != kind);
                }
                for dir in spread_dirs(shot.dir, count, spread, fan, shot.seed) {
                    self.next_fake = self.next_fake.wrapping_add(1);
                    self.fakes.push((0xF000 | (self.next_fake & 0x0FFF), ProjState::launch(kind, shot.origin, dir)));
                }
                if let Some(v) = self.visuals.as_mut() {
                    if shot.weapon != WeaponKind::Translocator {
                        v.muzzle_flash(ctx, muzzle, shot.dir, shot.weapon);
                    }
                }
            } else if shot.alt {
                // Zoom or recall: nothing to draw.
            } else if def.fire == FireMode::Melee {
                let tr = map.world.trace_ray(shot.origin, shot.origin + shot.dir * def.range);
                let wall = if tr.hit() { tr.fraction * def.range } else { def.range };
                let d = enemy_dist(&self.remotes, shot.dir).min(wall);
                if d < def.range {
                    if let Some(v) = self.visuals.as_mut() {
                        v.hammer_blast(ctx, shot.origin + shot.dir * (d - 0.05));
                    }
                    self.punch += 0.02 + shot.power * 0.04;
                }
            } else if let FireMode::Pellets { count, spread } = def.fire {
                let mut ends = Vec::new();
                let mut marks = Vec::new();
                for dir in spread_dirs(shot.dir, count, spread, false, shot.seed) {
                    let path = trace_bullet(&map.world, shot.origin, dir, def);
                    let d = enemy_dist(&self.remotes, dir).min(path.stop);
                    ends.push(shot.origin + dir * d);
                    marks.extend(path.impacts.first().copied().filter(|(p, _)| p.distance(shot.origin) <= d + 0.01));
                }
                if let Some(v) = self.visuals.as_mut() {
                    v.pellets(ctx, muzzle, &ends);
                    for (p, n) in marks {
                        v.impact(ctx, p, n);
                    }
                }
            } else {
                let path = trace_bullet(&map.world, shot.origin, shot.dir, def);
                let mut end_dist = path.stop;
                if !def.penetrates_players {
                    end_dist = end_dist.min(enemy_dist(&self.remotes, shot.dir));
                }
                if let Some(v) = self.visuals.as_mut() {
                    let to = shot.origin + shot.dir * end_dist;
                    match def.beam {
                        Beam::Shock | Beam::Lightning | Beam::Rail => v.beam(ctx, muzzle, to, def.beam),
                        Beam::None => {}
                        Beam::Tracer => {
                            v.tracer(ctx, muzzle, to, Vec3::new(1.0, 0.9, 0.6));
                            v.muzzle_flash(ctx, muzzle, shot.dir, shot.weapon);
                        }
                    }
                    if def.beam != Beam::Lightning {
                        for (p, n) in path.impacts.iter().filter(|(p, _)| p.distance(shot.origin) <= end_dist + 0.01) {
                            v.impact(ctx, *p, *n);
                        }
                    }
                }
            }
        }
        if ev.pad {
            ctx.audio.play(&self.sounds.jumppad, 0.7);
        }
        if ev.disc_recalled {
            ctx.audio.play(&self.sounds.transloc_recall, 0.5);
        }
        if let Some((from, to)) = ev.translocated {
            // Instant: no interpolation smear, a flash and a quick FOV kick.
            self.prev_pred.mv.pos = to;
            self.smooth = Vec3::ZERO;
            self.hud.teleport_flash = 1.0;
            self.fov_kick = 1.0;
            ctx.audio.play(&self.sounds.teleport, 0.7);
            if let Some(v) = self.visuals.as_mut() {
                v.teleport_flash(ctx, from);
            }
        }
        if let Some((from, to, yaw)) = ev.teleported {
            // Face the exit and skip the interpolation smear.
            self.yaw = yaw;
            self.air_eggs.snap(yaw);
            self.prev_pred.mv.pos = to;
            ctx.audio.play(&self.sounds.teleport, 0.7);
            if let Some(v) = self.visuals.as_mut() {
                v.teleport_flash(ctx, from);
                v.teleport_flash(ctx, to);
            }
        }
        if ev.weapon.dry_fire {
            ctx.audio.play(&self.sounds.dry, 0.5);
        }
        if ev.weapon.switched || ev.weapon.reload_started {
            self.inspect_t = None;
        }
        if ev.weapon.reload_started {
            ctx.audio.play(&self.sounds.reload, 0.5);
        }
        if ev.weapon.zoom_changed {
            ctx.audio.play(&self.sounds.scope, 0.4);
        }
        if ev.mv.jumped {
            ctx.audio.play(&self.sounds.jump, 0.35);
            ctx.audio.play(self.sounds.step.get(), 0.25);
            let speed = self.pred.mv.horizontal_speed();
            self.hud.speed_color = if self.jump_speed == 0.0 { 0.0 } else if speed > self.jump_speed + 0.01 { 1.0 } else { -1.0 };
            self.jump_speed = speed;
        }
        if let Some(v) = ev.mv.landed {
            self.anim.land = (v / 8.0).clamp(0.2, 1.0);
            if v > 7.0 {
                self.shake = (self.shake + (v - 7.0) / 12.0).min(0.6);
            }
            ctx.audio.play(&self.sounds.land, (v / 12.0).clamp(0.1, 0.8));
        }
        if let Some(shout) = self.air_eggs.tick(self.yaw, self.pred.mv.on_ground, self.pred.alive, TICK_DT) {
            self.hud.banner = Some((shout.to_string(), 2.0));
        }
        if self.pred.mv.on_ground && !ev.mv.jumped {
            let speed = self.pred.mv.horizontal_speed();
            if speed < 1.0 {
                self.jump_speed = 0.0;
                self.hud.speed_color = 0.0;
            }
            if speed > 3.4 && !cmd.has(buttons::WALK) {
                self.step_dist += speed * TICK_DT;
                if self.step_dist > 2.0 {
                    self.step_dist = 0.0;
                    ctx.audio.play(self.sounds.step.get(), 0.25);
                }
            }
        }
    }

    fn interpolate_remotes(&mut self) {
        self.remotes.clear();
        let rt = self.render_tick();
        let Some(latest) = self.snapshots.back() else { return };
        let mut pair = (latest, latest, 0.0f32);
        for w in self.snapshots.iter().collect::<Vec<_>>().windows(2) {
            let (a, b) = (w[0], w[1]);
            if (a.0 as f64) <= rt && rt < b.0 as f64 {
                pair = (a, b, ((rt - a.0 as f64) / (b.0 - a.0) as f64) as f32);
                break;
            }
        }
        let (s0, s1, a) = pair;
        for p1 in &s1.1 {
            // Hidden: out of our sight, the server didn't say where they are.
            if p1.id == self.my_id || p1.hidden {
                continue;
            }
            let p0 = s0.1.iter().find(|p| p.id == p1.id).unwrap_or(p1);
            let teleport = p0.pos.distance(p1.pos) > 5.0 || p0.alive != p1.alive || p0.hidden;
            let (pos, yaw, pitch) = if teleport {
                (p1.pos, p1.yaw, p1.pitch)
            } else {
                let dy = (p1.yaw - p0.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                (p0.pos.lerp(p1.pos, a), p0.yaw + dy * a, p0.pitch + (p1.pitch - p0.pitch) * a)
            };
            self.remotes.push(Remote {
                id: p1.id,
                pos,
                vel: p1.vel,
                yaw,
                pitch,
                ducked: p1.ducked,
                alive: p1.alive,
                on_ground: p1.on_ground,
                weapon: p1.weapon,
                team: p1.team,
                reloading: p1.reloading,
            });
        }
    }

    // --------------------------------------------------------------- visuals

    fn update_menu_camera(&mut self, ctx: &mut Context, dt: f32) {
        self.menu_orbit += dt * 0.05;
        let a = self.menu_orbit;
        ctx.camera.position = Vec3::new(a.cos() * 34.0, 16.0, a.sin() * 34.0);
        ctx.camera.look_at(Vec3::new(0.0, 2.0, 0.0));
        ctx.camera.fov_y = 60f32.to_radians();
        if let Some(v) = self.visuals.as_mut() {
            v.update_effects(ctx, None, dt);
        }
    }

    fn update_scene(&mut self, ctx: &mut Context, dt: f32) {
        self.interpolate_remotes();
        let alpha = (self.tick_acc / TICK_DT).clamp(0.0, 1.0);
        self.smooth *= (-dt * 12.0).exp();
        if self.pred.mv.ducked != self.was_ducked {
            if self.pred.mv.on_ground {
                let (from, to) = if self.pred.mv.ducked { (STAND_EYE, CROUCH_EYE) } else { (CROUCH_EYE, STAND_EYE) };
                self.duck_offset += from - to;
            }
            self.was_ducked = self.pred.mv.ducked;
        }
        self.duck_offset *= (-dt * 14.0).exp();

        // Spectate a teammate in team rounds while dead.
        if !self.pred.alive && self.mode == GameMode::Rounds && self.respawn_in < 0.0 {
            if self.spectate.and_then(|id| self.remote(id)).is_none_or(|r| !r.alive) {
                self.next_spectate();
            }
        } else {
            self.spectate = None;
        }
        let spectated = self.spectate.and_then(|id| self.remote(id));

        let pos = self.prev_pred.mv.pos.lerp(self.pred.mv.pos, alpha) + self.smooth;
        let mut eye = pos + Vec3::Y * (self.pred.mv.eye_height() + self.duck_offset);
        let recoil_index =
            self.prev_pred.weapon.recoil_index + (self.pred.weapon.recoil_index - self.prev_pred.weapon.recoil_index) * alpha;
        let (rp, ry) = recoil_offset(self.pred.weapon.current, recoil_index);
        self.punch *= (-dt * 18.0).exp();
        // Screen shake: smooth noise scaled by trauma squared.
        self.shake = (self.shake - dt * 1.6).max(0.0);
        let amount = self.shake * self.shake * self.settings.shake;
        let t = self.clock as f32;
        let noise = |f: f32, o: f32| (t * f + o).sin() * 0.6 + (t * f * 2.13 + o * 1.7).sin() * 0.4;
        let (shake_yaw, shake_pitch) = (noise(31.0, 0.0) * amount * 0.035, noise(37.0, 5.0) * amount * 0.035);
        let mut view_yaw = self.yaw + ry * 0.5 + shake_yaw;
        let mut view_pitch = (self.pitch + rp * 0.5 + self.punch + shake_pitch).clamp(-1.55, 1.55);
        if let Some(r) = spectated {
            eye = r.pos + Vec3::Y * if r.ducked { CROUCH_EYE } else { STAND_EYE };
            view_yaw = r.yaw;
            view_pitch = r.pitch;
        }
        self.fov_kick = (self.fov_kick - dt * 5.0).max(0.0);
        let fov = self.zoom_fov().unwrap_or(self.settings.fov + 14.0 * self.fov_kick * self.fov_kick);
        ctx.camera.position = eye;
        ctx.camera.yaw = view_yaw;
        ctx.camera.pitch = view_pitch;
        ctx.camera.fov_y = fov.to_radians();
        ctx.camera.near = 0.03;
        ctx.audio.set_listener(eye, ctx.camera.right());
        ctx.audio.master_volume = self.settings.volume;

        // Projectiles: newest snapshot, extrapolated to now (matches event timing).
        let ahead = ((self.clock - self.projectiles_at) as f32).clamp(0.0, 0.1);
        if let Some(map) = &self.map {
            // Fly our predicted projectiles (world collisions only).
            let steps = (dt / TICK_DT).ceil().max(1.0) as usize;
            let step = dt / steps as f32;
            self.fakes.retain_mut(|(_, f)| {
                for _ in 0..steps {
                    if advance(f, &map.world, step, |_, _, _| None).is_some() {
                        return false;
                    }
                }
                f.age < 2.0 || f.kind == ProjectileKind::TransDisc
            });
        }
        let my_color = self.color_of(self.my_id);
        let mut projectiles: Vec<_> = self
            .projectiles
            .iter()
            .map(|p| (p.id, p.kind, p.pos + p.vel * ahead, p.vel, self.color_of(p.owner)))
            .collect();
        projectiles.extend(self.fakes.iter().map(|(id, f)| (*id, f.kind, f.pos, f.vel, my_color)));
        // Our own disc, straight from the prediction (smoothed between ticks).
        if let Some(d) = self.pred.disc.filter(|_| self.pred.alive) {
            let alpha = (self.tick_acc / TICK_DT).clamp(0.0, 1.0);
            let pos = self.prev_pred.disc.filter(|p| p.pos.distance(d.pos) < 3.0).map_or(d.pos, |p| p.pos.lerp(d.pos, alpha));
            projectiles.push((0xE000 | self.my_id as u16, d.kind, pos, if d.resting { Vec3::ZERO } else { d.vel }, my_color));
        }
        let time = ctx.time.elapsed();
        let items: Vec<(usize, ItemKind, Vec3, bool)> = match &self.map {
            Some(m) => m.items.iter().enumerate().map(|(k, it)| (k, it.kind, it.pos, self.items_up.get(k).copied().unwrap_or(false))).collect(),
            None => Vec::new(),
        };
        if let Some(v) = self.visuals.as_mut() {
            let cam = ctx.camera.position;
            v.update_projectiles(ctx, &projectiles, time, cam);
            for (k, kind, pos, up) in items {
                v.display_item(ctx, k as u32, kind, pos, up, time);
            }
        }

        let remotes = self.remotes.clone();
        let present: Vec<u8> = remotes.iter().map(|r| r.id).collect();
        let outfits: Vec<Outfit> = remotes.iter().map(|r| self.outfit_of(r.id)).collect();
        if let Some(v) = self.visuals.as_mut() {
            for (r, o) in remotes.iter().zip(outfits) {
                v.update_player(ctx, r.id, o, r.pose(Some(r.id) != self.spectate), dt);
            }
            v.remove_missing_players(ctx, &present);
        }
        for r in &remotes {
            let speed = Vec2::new(r.vel.x, r.vel.z).length();
            let acc = self.remote_steps.entry(r.id).or_insert(0.0);
            if r.alive && r.on_ground && speed > 3.4 {
                *acc += speed * dt;
                if *acc > 2.0 {
                    *acc = 0.0;
                    play_world(ctx, self.map.as_ref(), self.sounds.step.get(), r.pos, 0.6);
                }
            }
        }

        let w = &self.pred.weapon;
        let def = w.current.def();
        let speed_frac = (self.pred.mv.horizontal_speed() / self.move_cfg.max_speed).min(1.5);
        if self.pred.mv.on_ground {
            self.anim.bob_phase += self.pred.mv.horizontal_speed() * dt * 1.6;
            self.anim.bob_amount += (speed_frac - self.anim.bob_amount) * (dt * 8.0).min(1.0);
        } else {
            self.anim.bob_amount *= (-dt * 6.0).exp();
        }
        self.anim.kick *= (-dt * 14.0).exp();
        self.anim.sway *= (-dt * 10.0).exp();
        let air_target = if self.pred.mv.on_ground { 0.0 } else { 1.0 };
        self.anim.air += (air_target - self.anim.air) * (dt * 6.0).min(1.0);
        self.anim.reload = if w.reload > 0.0 { 1.0 - w.reload / def.reload_time } else { 0.0 };
        self.anim.deploy = if def.deploy_time > 0.0 { w.deploy / def.deploy_time } else { 0.0 };
        self.anim.land *= (-dt * 7.0).exp();
        // Timed one-shot animations: progress 0..1, None when finished.
        let advance = |t: &mut Option<f32>, len: f32, delay: f32| -> f32 {
            match t {
                Some(x) => {
                    *x += dt;
                    let p = (*x - delay) / len;
                    if p >= 1.0 {
                        *t = None;
                        0.0
                    } else {
                        p.max(0.0)
                    }
                }
                None => 0.0,
            }
        };
        self.anim.slash = advance(&mut self.slash_t, 0.25, 0.0);
        self.anim.bolt = advance(&mut self.bolt_t, 0.45, 0.0);
        self.anim.charge = w.charge / crate::shared::weapons::HAMMER_CHARGE;
        self.anim.hide_mag = w.current.def().fire == FireMode::Translocate && self.pred.disc.is_some();
        self.anim.time = self.clock as f32;
        self.anim.inspect = advance(&mut self.inspect_t, 2.2, 0.0);
        let visible = self.pred.alive && w.zoom == 0;
        let anim = self.anim;
        let current = w.current;
        let outfit = self.outfit_of(self.my_id);
        let map_world = self.map.as_ref().map(|m| m.world.clone());
        if let Some(v) = self.visuals.as_mut() {
            v.update_viewmodel(ctx, eye, view_rotation(view_yaw, view_pitch), current, outfit, visible, &anim);
            v.update_effects(ctx, map_world.as_ref(), dt);
        }
    }

    /// Names above teammates' heads.
    fn draw_nametags(&self, ctx: &mut Context) {
        if !self.mode.is_team() {
            return;
        }
        let team = self.my_team();
        let size = ctx.ui.size();
        let vp = ctx.camera.view_proj(size.x / size.y);
        let s = (size.y / 720.0).max(0.6);
        for r in self.remotes.iter().filter(|r| r.alive && r.team == team && Some(r.id) != self.spectate) {
            let head = r.pos + Vec3::Y * 2.15;
            let clip = vp * head.extend(1.0);
            if clip.w <= 0.1 {
                continue;
            }
            let ndc = clip.truncate() / clip.w;
            if ndc.x.abs() > 1.0 || ndc.y.abs() > 1.0 {
                continue;
            }
            let (x, y) = ((ndc.x * 0.5 + 0.5) * size.x, (0.5 - ndc.y * 0.5) * size.y);
            let c = team.color();
            ctx.ui.text_centered(x, y, 10.0 * s, [c[0], c[1], c[2], 0.9], &self.name_of(r.id));
        }
    }

    /// Demo viewer: play back a recorded match. Events go through the normal
    /// event handling, so beams, kills and explosions look like they did.
    fn update_demo(&mut self, ctx: &mut Context, dt: f32) {
        let Phase::Demo(mut view) = std::mem::replace(&mut self.phase, Phase::Playing) else { return };
        let input = ctx.input.clone();
        if input.key_pressed(KeyCode::Escape) {
            if ctx.is_cursor_grabbed() {
                ctx.set_cursor_grabbed(false);
            } else {
                ctx.exit();
            }
        }
        if input.key_pressed(KeyCode::Space) {
            view.paused = !view.paused;
        }
        if input.key_pressed(KeyCode::ArrowUp) {
            view.speed = (view.speed * 2.0).min(8.0);
        }
        if input.key_pressed(KeyCode::ArrowDown) {
            view.speed = (view.speed * 0.5).max(0.125);
        }
        let seek = 5.0 * crate::shared::TICK_RATE as f64;
        if input.key_pressed(KeyCode::ArrowLeft) {
            view.seek(view.t - seek);
        }
        if input.key_pressed(KeyCode::ArrowRight) {
            view.seek(view.t + seek);
        }
        if input.key_pressed(KeyCode::Tab) || input.mouse_pressed(MouseButton::Left) && view.follow.is_some() {
            view.cycle_follow(1);
        }
        if input.key_pressed(KeyCode::KeyQ) {
            view.cycle_follow(-1);
        }
        if input.key_pressed(KeyCode::KeyF) {
            view.follow = None;
        }
        // Play, and replay the events we pass.
        let events = if view.paused { Vec::new() } else { view.advance(dt as f64 * crate::shared::TICK_RATE as f64 * view.speed as f64) };
        let players = view.sample();
        self.roster = view
            .roster()
            .iter()
            .map(|(id, name, team, bot)| NetPlayer {
                id: *id,
                name: name.clone(),
                pos: Vec3::ZERO,
                vel: Vec3::ZERO,
                yaw: 0.0,
                pitch: 0.0,
                ducked: false,
                on_ground: true,
                alive: true,
                health: 100,
                weapon: WeaponKind::Machinegun,
                scoped: false,
                kills: 0,
                deaths: 0,
                score: 0,
                ping: 0,
                bot: *bot,
                team: *team,
                reloading: false,
                hidden: false,
            })
            .collect();
        self.remotes = players
            .iter()
            .map(|p| Remote {
                id: p.id,
                pos: p.pos,
                vel: p.vel,
                yaw: p.yaw,
                pitch: p.pitch,
                ducked: p.ducked,
                alive: p.alive,
                on_ground: p.on_ground,
                weapon: p.weapon,
                team: self.roster.iter().find(|r| r.id == p.id).map_or(Team::None, |r| r.team),
                reloading: false,
            })
            .collect();
        for e in events {
            self.on_event(ctx, e);
        }
        // Camera: through the followed player's eyes, or flying free.
        let followed = view.follow.and_then(|id| players.iter().find(|p| p.id == id && p.alive));
        if let Some(p) = followed {
            ctx.camera.position = p.pos + Vec3::Y * if p.ducked { CROUCH_EYE } else { STAND_EYE };
            ctx.camera.yaw = p.yaw;
            ctx.camera.pitch = p.pitch;
            view.cam_pos = ctx.camera.position;
            view.cam_yaw = p.yaw;
            view.cam_pitch = p.pitch;
        } else {
            if !ctx.is_cursor_grabbed() && input.mouse_pressed(MouseButton::Right) {
                ctx.set_cursor_grabbed(true);
            }
            if ctx.is_cursor_grabbed() {
                let m = input.mouse_delta() * 0.0022 * self.settings.sensitivity;
                view.cam_yaw += m.x;
                view.cam_pitch = (view.cam_pitch - m.y).clamp(-1.5, 1.5);
            }
            let fwd = crate::shared::weapons::view_dir(view.cam_yaw, view.cam_pitch);
            let right = fwd.cross(Vec3::Y).normalize_or(Vec3::X);
            let fast = if input.key_down(KeyCode::ShiftLeft) { 3.0 } else { 1.0 };
            let mv = fwd * input.axis(KeyCode::KeyS, KeyCode::KeyW) + right * input.axis(KeyCode::KeyA, KeyCode::KeyD) + Vec3::Y * input.axis(KeyCode::KeyC, KeyCode::KeyE);
            view.cam_pos += mv * 12.0 * fast * dt;
            ctx.camera.position = view.cam_pos;
            ctx.camera.yaw = view.cam_yaw;
            ctx.camera.pitch = view.cam_pitch;
        }
        ctx.camera.fov_y = self.settings.fov.to_radians();
        ctx.camera.near = 0.03;
        ctx.audio.set_listener(ctx.camera.position, ctx.camera.right());
        ctx.audio.master_volume = self.settings.volume;
        // Players (the one we're watching through is hidden).
        let outfits: Vec<Outfit> = self.remotes.iter().map(|r| self.outfit_of(r.id)).collect();
        let present: Vec<u8> = self.remotes.iter().map(|r| r.id).collect();
        let world = self.map.as_ref().map(|m| m.world.clone());
        if let Some(v) = self.visuals.as_mut() {
            for (r, o) in self.remotes.iter().zip(outfits) {
                v.update_player(ctx, r.id, o, r.pose(Some(r.id) != followed.map(|p| p.id)), dt);
            }
            v.remove_missing_players(ctx, &present);
            v.update_effects(ctx, world.as_ref(), dt);
        }
        // Overlay: time, speed, who we're watching, controls, recent kills.
        let size = ctx.ui.size();
        let s = (size.y / 720.0).max(0.6);
        let secs = |t: f64| ((t - view.start() as f64) / crate::shared::TICK_RATE as f64).max(0.0) as u32;
        let (now, total) = (secs(view.t), secs(view.end() as f64));
        let state = if view.paused { "PAUSED".to_string() } else { format!("x{}", view.speed) };
        let title = format!("DEMO  {}:{:02} / {}:{:02}   {state}", now / 60, now % 60, total / 60, total % 60);
        ctx.ui.text_centered(size.x * 0.5, 12.0 * s, 16.0 * s, [1.0, 0.75, 0.3, 1.0], &title);
        let frac = (view.t - view.start() as f64) / (view.end() - view.start()).max(1) as f64;
        ctx.ui.rect(size.x * 0.2, 36.0 * s, size.x * 0.6, 4.0 * s, [0.0, 0.0, 0.0, 0.6]);
        ctx.ui.rect(size.x * 0.2, 36.0 * s, size.x * 0.6 * frac as f32, 4.0 * s, [1.0, 0.75, 0.3, 0.9]);
        let watching = match followed {
            Some(p) => format!("WATCHING {}  (Tab / Q: next, F: free camera)", self.name_of(p.id)),
            None => "FREE CAMERA  (right-click to look, WASD + E/C to fly, Shift fast, Tab: follow a player)".into(),
        };
        ctx.ui.text_centered(size.x * 0.5, 48.0 * s, 11.0 * s, [0.9, 0.9, 0.9, 0.9], &watching);
        ctx.ui.text_centered(size.x * 0.5, size.y - 22.0 * s, 10.0 * s, [0.8, 0.8, 0.8, 0.8], "Space pause   Left/Right seek 5 s   Up/Down speed   Esc quit");
        self.hud.update(dt);
        for (k, e) in self.hud.feed.iter().rev().take(6).enumerate() {
            let line = match &e.info {
                Some(text) => text.clone(),
                None => format!("{} [{}] {}", e.killer, e.weapon.def().short, e.victim),
            };
            ctx.ui.text_shadow(10.0 * s, 70.0 * s + k as f32 * 16.0 * s, 11.0 * s, [0.95, 0.85, 0.6, 1.0], &line);
        }
        if let Some((text, _)) = &self.hud.banner {
            ctx.ui.text_centered(size.x * 0.5, size.y * 0.3, 18.0 * s, [1.0, 0.8, 0.3, 1.0], text);
        }
        self.phase = Phase::Demo(view);
    }

    fn draw_hud(&mut self, ctx: &mut Context) {
        let status = match &self.phase {
            Phase::Connecting { addr, elapsed, .. } => {
                Some(format!("Connecting to {addr}{}", ".".repeat((*elapsed * 2.0) as usize % 4)))
            }
            _ => self.download.as_ref().map(|d| {
                let pct = d.received() as f32 / d.total.max(1) as f32 * 100.0;
                format!("Downloading mod content {pct:.0}%  ({:.1} / {:.1} MB)", d.received() as f32 / 1e6, d.total as f32 / 1e6)
            }),
        };
        self.draw_nametags(ctx);
        let w = &self.pred.weapon;
        let speed_frac = self.pred.mv.horizontal_speed() / self.move_cfg.max_speed;
        let spread = current_spread(w, speed_frac, self.pred.mv.on_ground, self.pred.mv.ducked);
        let h = ctx.ui.size().y;
        let spread_px = spread.tan() / (ctx.camera.fov_y * 0.5).tan() * h * 0.5;
        let spectating = self.spectate.map(|id| self.name_of(id));
        let view = HudView {
            my_id: self.my_id,
            eye: ctx.camera.position,
            yaw: ctx.camera.yaw,
            alive: self.pred.alive,
            health: self.pred.health,
            armor: self.pred.armor,
            weapon: w.current,
            mag: w.mags[w.current.index()],
            reserve: w.reserves[w.current.index()],
            reloading: w.reload > 0.0,
            inventory: w,
            zoom: w.zoom,
            spread_px,
            speed_ups: self.pred.mv.horizontal_speed() * UNITS_PER_METER,
            respawn_in: self.respawn_in,
            players: &self.roster,
            show_scores: ctx.input.key_down(KeyCode::Tab) && !self.paused,
            fps: ctx.time.fps(),
            ping: self.rtt,
            time_left: self.time_left,
            status,
            paused: self.paused,
            mode: self.mode,
            round: self.round,
            team_scores: self.team_scores,
            frag_limit: self.frag_limit,
            my_team: self.my_team(),
            spectating,
            server_name: self.server_name.clone(),
            hidden: &self.hud_hidden,
        };
        hud::draw(&mut ctx.ui, &self.hud, &view);
        if let Some(mods) = &mut self.hud_mods {
            let me = self.roster.iter().find(|p| p.id == self.my_id);
            let info = HudInfo {
                health: self.pred.health,
                armor: self.pred.armor,
                ammo: w.mags[w.current.index()],
                weapon: w.current.def().name,
                slot: w.current.slot(),
                speed: self.pred.mv.horizontal_speed() * UNITS_PER_METER,
                alive: self.pred.alive,
                kills: me.map_or(0, |p| p.kills),
                deaths: me.map_or(0, |p| p.deaths),
                score: me.map_or(0, |p| p.score),
                time_left: self.time_left,
                zoom: w.zoom,
                fps: ctx.time.fps(),
                ping: self.rtt,
                mode: self.mode.short(),
            };
            mods.draw(&mut ctx.ui, &info);
        }
        if let Some((text, team)) = &self.chat {
            let size = ctx.ui.size();
            let s = (size.y / 720.0).max(0.6);
            let y = size.y - 58.0 * s - 40.0 * s;
            ctx.ui.rect(8.0 * s, y, size.x * 0.5, 26.0 * s, [0.0, 0.0, 0.0, 0.6]);
            let label = if *team { "say_team:" } else { "say:" };
            ctx.ui.text_shadow(14.0 * s, y + 7.0 * s, 12.0 * s, [1.0, 0.8, 0.4, 1.0], &format!("{label} {text}_"));
        }
    }

    /// Lineup of every outfit in different poses, with an orbiting camera.
    fn update_showcase(&mut self, ctx: &mut Context, t: f32, orbit: f32, dist: f32, focus: Option<usize>, dt: f32) {
        let Some(v) = self.visuals.as_mut() else { return };
        let poses: [(&str, f32, bool, bool, bool, bool, WeaponKind); 7] = [
            // name, speed, ducked, on_ground, alive, reloading, weapon
            ("idle", 0.0, false, true, true, false, WeaponKind::Machinegun),
            ("run", 6.0, false, true, true, false, WeaponKind::Flak),
            ("strafe", 5.0, false, true, true, false, WeaponKind::Railgun),
            ("crouch", 1.5, true, true, true, false, WeaponKind::Shotgun),
            ("jump", 6.0, false, false, true, false, WeaponKind::Hammer),
            ("reload", 0.0, false, true, true, true, WeaponKind::Rocket),
            ("dead", 0.0, false, true, false, false, WeaponKind::Machinegun),
        ];
        let outfits = [Outfit::Red, Outfit::Blue, outfit_from_rgb(player_color(4))];
        for (row, outfit) in outfits.iter().enumerate() {
            for (col, (name, speed, ducked, on_ground, alive, reloading, weapon)) in poses.iter().enumerate() {
                let id = (row * poses.len() + col + 1) as u8;
                let pos = Vec3::new(col as f32 * 1.6 - 4.8, 0.0, row as f32 * 2.2 - 2.0);
                let vel = if *name == "strafe" { Vec3::X * *speed } else { Vec3::NEG_Z * *speed };
                // The dead pose replays its fall every 4 seconds.
                let alive = *alive || (t % 4.0) < 0.05;
                if *name == "dead" && (t % 4.0) < 0.05 {
                    v.on_death(id, pos + Vec3::new(0.0, 0.0, -5.0), pos);
                }
                let pose = PlayerPose {
                    pos,
                    vel,
                    yaw: 0.0,
                    pitch: (t * 0.8).sin() * 0.25,
                    ducked: *ducked,
                    on_ground: *on_ground,
                    alive,
                    weapon: *weapon,
                    reloading: *reloading,
                    visible: true,
                };
                v.update_player(ctx, id, *outfit, pose, dt);
            }
        }
        // Weapon rack: every gun, slowly turning, in front of the lineup.
        // Two rows of five, side-on, gently swaying.
        for (k, w) in WeaponKind::ALL.into_iter().enumerate() {
            let (col, row) = ((k % 5) as f32, (k / 5) as f32);
            let at = Transform::from_xyz(3.2 - col * 1.6, 1.9 - row * 0.75, -12.0)
                .with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2 + (t * 0.6 + k as f32).sin() * 0.3))
                .with_uniform_scale(1.3);
            v.display_weapon(ctx, k as u32, w, at, true);
        }
        // Pickups row.
        let pickups = [ItemKind::Health, ItemKind::Mega, ItemKind::Weapon(WeaponKind::Rocket), ItemKind::Weapon(WeaponKind::Shock)];
        for (k, kind) in pickups.into_iter().enumerate() {
            v.display_item(ctx, 500 + k as u32, kind, Vec3::new(k as f32 * 1.6 - 2.4, 0.0, -7.0), true, t);
        }
        let target = match focus {
            Some(9) => Vec3::new(0.0, 0.8, -7.0),
            Some(8) => Vec3::new(0.0, 1.5, -12.0),
            Some(col) => Vec3::new(col as f32 * 1.6 - 4.8, 0.9, -2.0),
            None => Vec3::new(0.0, 0.9, 0.0),
        };
        let height = 0.35 * dist.min(8.0);
        ctx.camera.position = target + Vec3::new(orbit.sin() * dist, height, -orbit.cos() * dist);
        ctx.camera.look_at(target);
        ctx.camera.fov_y = 55f32.to_radians();
        let size = ctx.ui.size();
        let s = (size.y / 720.0).max(0.6);
        ctx.ui.text_centered(size.x * 0.5, 16.0 * s, 16.0 * s, [1.0, 0.6, 0.25, 1.0], "MODEL SHOWCASE  -  ESC to quit");
        ctx.ui.text_centered(
            size.x * 0.5,
            40.0 * s,
            11.0 * s,
            [0.9, 0.9, 0.9, 1.0],
            "idle   run   strafe   crouch   jump   reload   death     (red / blue / deathmatch)",
        );
        ctx.ui.text_centered(
            size.x * 0.5,
            size.y - 28.0 * s,
            10.0 * s,
            [0.8, 0.8, 0.8, 1.0],
            "arrows: orbit / zoom    1-7: poses    8: weapons    9: pickups    0: overview",
        );
        v.update_effects(ctx, None, dt);
    }

    /// Clickable in-game menu (Esc).
    fn draw_pause_menu(&mut self, ctx: &mut Context) {
        let input = ctx.input.clone();
        let mut g = Gui::new(&mut ctx.ui, &input);
        let s = g.s;
        let size = g.size();
        g.ui.rect(0.0, 0.0, size.x, size.y, [0.0, 0.0, 0.0, 0.5]);
        let (pw, ph) = (440.0 * s, 606.0 * s);
        let (x, y0) = (size.x * 0.5 - pw * 0.5, size.y * 0.5 - ph * 0.5);
        g.panel(x, y0, pw, ph);
        let ix = x + 24.0 * s;
        let iw = pw - 48.0 * s;
        g.label(ix, y0 + 20.0 * s, 22.0, ACCENT, "PAUSED");
        let mut y = y0 + 64.0 * s;
        let mut leave = false;
        let mut quit = false;
        if g.button(ix, y, iw, 38.0 * s, "RESUME") {
            self.paused = false;
        }
        y += 48.0 * s;
        if self.mode.is_team() {
            let team = self.my_team();
            let half = (iw - 8.0 * s) * 0.5;
            if g.button_sel(ix, y, half, 34.0 * s, "JOIN RED", team == Team::Red) && team != Team::Red {
                self.send(&ClientMsg::ChangeTeam { team: Team::Red });
            }
            if g.button_sel(ix + half + 8.0 * s, y, half, 34.0 * s, "JOIN BLUE", team == Team::Blue) && team != Team::Blue {
                self.send(&ClientMsg::ChangeTeam { team: Team::Blue });
            }
            y += 46.0 * s;
        }
        if menu::settings_steppers(&mut g, ix, y, iw, &mut self.settings) {
            self.settings.save();
        }
        y += 274.0 * s;
        let label = if self.hosted.is_some() { "END GAME" } else { "DISCONNECT" };
        if g.button(ix, y, iw, 38.0 * s, label) {
            leave = true;
        }
        y += 48.0 * s;
        if g.button(ix, y, iw, 38.0 * s, "QUIT TO DESKTOP") {
            quit = true;
        }
        g.label(ix, y0 + ph - 26.0 * s, 10.0, [0.6, 0.6, 0.65, 1.0], "1-9 weapons  T transloc  F inspect  Y/U chat  M team");
        drop(g);
        if leave {
            self.disconnect(ctx, None);
        }
        if quit {
            self.disconnect(ctx, None);
            ctx.exit();
        }
    }
}

impl Game for ClientGame {
    fn init(&mut self, ctx: &mut Context) {
        self.visuals = Some(Visuals::new(ctx));
        ctx.audio.master_volume = self.settings.volume;
        ctx.physics.enabled = false;
        ctx.renderer.set_palette(&palette::palette());
        ctx.set_title("STRAFE");
        // The default map is the menu backdrop.
        let _ = self.load_map(ctx, DEFAULT_MAP);
        match self.startup.take() {
            Some(Startup::Host(cfg)) => self.host(ctx, *cfg),
            Some(Startup::Connect { addr, password }) => self.connect(ctx, addr, password),
            Some(Startup::Demo(path)) => match DemoView::load(&path) {
                Ok(view) => {
                    let _ = self.load_map(ctx, &view.map);
                    self.mode = view.mode;
                    self.my_id = 0;
                    self.server_name = view.server.clone();
                    self.hud.banner = Some((format!("Demo: {}  -  {}", view.server, self.map.as_ref().map_or("", |m| m.name.as_str())), 4.0));
                    self.phase = Phase::Demo(Box::new(view));
                }
                Err(e) => {
                    self.menu.message = Some(format!("Can't play demo: {e}"));
                    self.phase = Phase::Menu;
                }
            },
            Some(Startup::Showcase) => {
                let stage = "name Showcase\nsun -0.5 -1 -0.7\nambient 0.45\nsunlight 2.2\nsky q_sky\nfog 0.06 0.04 0.04 0.01\ntex q_floor 2\ncolor 1 1 1\nbox -30 -1 -30 30 0 30\ntorch -3 1.5 -5 1\ntorch 3 1.5 -5 6\n";
                let _ = self.load_map(ctx, stage);
                self.phase = Phase::Showcase { t: 0.0, orbit: -1.2, dist: 9.0, focus: None };
            }
            _ => {}
        }
    }

    fn update(&mut self, ctx: &mut Context) {
        let dt = ctx.time.delta();
        ctx.renderer.post = self.menu.eggs.post(self.settings.post());
        let t = ctx.time.elapsed();
        if let Some(v) = self.visuals.as_mut() {
            v.update_lights(ctx, t);
        }
        self.clock += dt as f64;
        self.server_time += dt as f64;
        self.socket.flush();
        self.receive(ctx);
        self.handle_input(ctx);
        self.hud.update(dt);
        self.update_audio(ctx);

        match &mut self.phase {
            Phase::Showcase { t, orbit, dist, focus } => {
                *t += dt;
                let i = &ctx.input;
                *orbit += i.axis(KeyCode::ArrowLeft, KeyCode::ArrowRight) * dt * 1.5;
                *dist = (*dist * (1.0 - i.axis(KeyCode::ArrowDown, KeyCode::ArrowUp) * dt * 1.2)).clamp(1.5, 20.0);
                for (k, n) in [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3, KeyCode::Digit4, KeyCode::Digit5, KeyCode::Digit6, KeyCode::Digit7]
                    .into_iter()
                    .zip(0..)
                {
                    if i.key_pressed(k) {
                        *focus = Some(n);
                    }
                }
                if i.key_pressed(KeyCode::Digit0) {
                    *focus = None;
                }
                if i.key_pressed(KeyCode::Digit8) {
                    // Front view of the weapon rack.
                    *focus = Some(8);
                    *orbit = 0.0;
                    *dist = 5.0;
                }
                if i.key_pressed(KeyCode::Digit9) {
                    *focus = Some(9);
                }
                let (t, orbit, dist, focus) = (*t, *orbit, *dist, *focus);
                self.update_showcase(ctx, t, orbit, dist, focus, dt);
                if ctx.input.key_pressed(KeyCode::Escape) {
                    ctx.exit();
                }
                return;
            }
            Phase::Menu => {
                self.update_menu_camera(ctx, dt);
                self.menu.update(dt, &mut self.socket, &self.settings);
                let input = ctx.input.clone();
                if !self.menu.typing() {
                    if let Some(w) = self.menu.eggs.words.feed(input.typed_text()) {
                        self.menu.message = self.menu.eggs.word(w).map(str::to_string);
                    }
                }
                if !self.menu.typing() && self.menu.eggs.konami.feed(&input) {
                    self.menu.eggs.crt = !self.menu.eggs.crt;
                    self.menu.message = Some(if self.menu.eggs.crt { "+30 LIVES. (just kidding. enjoy the CRT.)".into() } else { "CRT unplugged.".into() });
                }
                let mut g = Gui::new(&mut ctx.ui, &input);
                let action = self.menu.draw(&mut g, &mut self.settings);
                drop(g);
                if input.key_pressed(KeyCode::Escape) && !self.menu.typing() {
                    self.menu.screen = menu::Screen::Main;
                }
                match action {
                    MenuAction::None => {}
                    MenuAction::Host => {
                        self.menu.message = None;
                        self.host_from_settings(ctx);
                    }
                    MenuAction::Connect { addr, password } => {
                        self.menu.message = None;
                        self.connect(ctx, addr, password);
                    }
                    MenuAction::Quit => ctx.exit(),
                }
                return;
            }
            Phase::Connecting { addr, password, elapsed, resend } => {
                *elapsed += dt;
                *resend -= dt;
                let (addr, password, e, r) = (*addr, password.clone(), *elapsed, *resend);
                if r <= 0.0 {
                    if let Phase::Connecting { resend, .. } = &mut self.phase {
                        *resend = 0.5;
                    }
                    let name = self.settings.name.clone();
                    let nonce = self.connect_nonce;
                    self.send(&ClientMsg::Connect { version: PROTOCOL_VERSION, name, password, nonce });
                }
                if ctx.input.key_pressed(KeyCode::Escape) {
                    self.disconnect(ctx, None);
                    return;
                }
                if e > 12.0 {
                    self.disconnect(ctx, Some(format!("No response from {addr}")));
                    return;
                }
                self.update_menu_camera(ctx, dt);
            }
            Phase::Demo(_) => {
                self.update_demo(ctx, dt);
                return;
            }
            Phase::Playing => {
                self.update_download(ctx);
                self.tick_acc += dt;
                let mut n = 0;
                while self.tick_acc >= TICK_DT && n < 8 {
                    self.tick_acc -= TICK_DT;
                    self.run_tick(ctx);
                    n += 1;
                }
                if self.tick_acc > TICK_DT {
                    self.tick_acc = 0.0;
                }
                self.update_scene(ctx, dt);
            }
        }
        self.draw_hud(ctx);
        if self.paused && matches!(self.phase, Phase::Playing) {
            self.draw_pause_menu(ctx);
        }
    }
}

impl Drop for ClientGame {
    fn drop(&mut self) {
        for _ in 0..3 {
            self.send(&ClientMsg::Disconnect);
        }
        self.socket.flush();
        if let Some(stop) = self.hosted.take() {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

/// Play a sound in the world, muffled when a wall is between it and you.
fn play_world(ctx: &mut Context, map: Option<&Map>, sound: &Sound, pos: Vec3, volume: f32) {
    let cam = ctx.camera.position;
    let back = (cam - pos).normalize_or_zero() * 0.3;
    let blocked = map.is_some_and(|m| pos.distance(cam) > 0.5 && m.world.trace_ray(cam, pos + back).hit());
    ctx.audio.play_at_muffled(sound, pos, volume, if blocked { 0.85 } else { 0.0 });
}

/// How a death without a killer reads ("Ziggy fell into the void").
fn death_phrase(cause: &str) -> String {
    match cause {
        "lava" => "burned in the lava".into(),
        "void" => "fell into the void".into(),
        "blast of their own rocket" => "blew themselves up".into(),
        "explosion" => "was caught in an explosion".into(),
        "flak" => "was shredded by flak".into(),
        other => format!("died ({other})"),
    }
}
