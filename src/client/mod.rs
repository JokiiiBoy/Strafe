//! The game client: input, prediction, interpolation, rendering and HUD.

mod hud;
mod sounds;
mod visuals;

use crate::shared::map::Map;
use crate::shared::movement::MoveConfig;
use crate::shared::player::{buttons, ray_player, simulate, PlayerState, SimEvents, UserCmd};
use crate::shared::protocol::{tricks, ClientMsg, GameEvent, NetPlayer, ServerMsg, Snapshot};
use crate::shared::weapons::{current_spread, recoil_offset, WeaponKind};
use crate::shared::{PROTOCOL_ID, PROTOCOL_VERSION, TICK_DT, UNITS_PER_METER};
use hud::{HudState, HudView, KillFeedEntry, MenuView};
use rust_engine::net::{NetSim, NetSocket};
use rust_engine::prelude::*;
use sounds::Sounds;
use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use visuals::{muzzle_offset, view_rotation, Visuals, VmAnim};

/// How far behind the server remote players are drawn.
const INTERP_DELAY: f64 = 0.1;

pub struct ClientConfig {
    pub server: SocketAddr,
    pub name: String,
    /// CS-style sensitivity (0.022° per mouse count × sensitivity).
    pub sensitivity: f32,
    /// Vertical field of view in degrees.
    pub fov: f32,
    pub volume: f32,
    pub sim: NetSim,
}

enum Phase {
    Connecting { elapsed: f32, resend: f32 },
    Playing,
    Failed(String),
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
}

pub struct ClientGame {
    cfg: ClientConfig,
    socket: NetSocket,
    phase: Phase,
    clock: f64,
    my_id: u8,
    move_cfg: MoveConfig,
    map: Option<Map>,
    visuals: Option<Visuals>,
    sounds: Sounds,
    hud: HudState,

    // input
    yaw: f32,
    pitch: f32,
    menu: bool,
    jump_latch: bool,
    attack_latch: bool,
    alt_latch: bool,
    select_latch: u8,
    last_weapon: WeaponKind,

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

    // server state
    server_time: f64,
    latest_tick: u32,
    snapshots: VecDeque<(u32, Vec<NetPlayer>)>,
    roster: Vec<NetPlayer>,
    remotes: Vec<Remote>,
    remote_steps: HashMap<u8, f32>,
    ack_event: u32,
    rtt: f32,
    time_left: f32,

    // view effects
    anim: VmAnim,
    punch: f32,
}

impl ClientGame {
    pub fn new(cfg: ClientConfig) -> anyhow::Result<Self> {
        let mut socket = NetSocket::bind("0.0.0.0:0", PROTOCOL_ID)?;
        socket.sim = cfg.sim;
        Ok(Self {
            cfg,
            socket,
            phase: Phase::Connecting { elapsed: 0.0, resend: 0.0 },
            clock: 0.0,
            my_id: 0,
            move_cfg: MoveConfig::default(),
            map: None,
            visuals: None,
            sounds: Sounds::new(),
            hud: HudState::default(),
            yaw: 0.0,
            pitch: 0.0,
            menu: false,
            jump_latch: false,
            attack_latch: false,
            alt_latch: false,
            select_latch: 0,
            last_weapon: WeaponKind::Pistol,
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
            server_time: 0.0,
            latest_tick: 0,
            snapshots: VecDeque::new(),
            roster: Vec::new(),
            remotes: Vec::new(),
            remote_steps: HashMap::new(),
            ack_event: 0,
            rtt: 0.0,
            time_left: 0.0,
            anim: VmAnim::default(),
            punch: 0.0,
        })
    }

    fn send(&mut self, msg: &ClientMsg) {
        let _ = self.socket.send(self.cfg.server, msg);
    }

    fn name_of(&self, id: u8) -> String {
        self.roster.iter().find(|p| p.id == id).map_or_else(|| format!("#{id}"), |p| p.name.clone())
    }

    fn render_tick(&self) -> f64 {
        ((self.server_time - INTERP_DELAY) / TICK_DT as f64).max(0.0)
    }

    fn zoom_fov(&self) -> Option<f32> {
        let w = &self.pred.weapon;
        let fovs = w.current.def().zoom_fovs;
        (w.zoom > 0 && self.pred.alive).then(|| fovs[(w.zoom - 1) as usize])
    }

    // ------------------------------------------------------------------ net

    fn receive(&mut self, ctx: &mut Context) {
        while let Some((from, msg)) = self.socket.recv::<ServerMsg>() {
            if from != self.cfg.server {
                continue;
            }
            match msg {
                ServerMsg::Welcome { id, map, cfg, .. } => {
                    if !matches!(self.phase, Phase::Connecting { .. }) {
                        continue;
                    }
                    match Map::parse(&map) {
                        Ok(map) => {
                            self.my_id = id;
                            self.move_cfg = cfg;
                            if let Some(v) = &mut self.visuals {
                                v.load_map(ctx, &map);
                            }
                            self.map = Some(map);
                            self.phase = Phase::Playing;
                            self.hud.banner = Some(("Welcome to STRAFE  -  ESC for controls".into(), 5.0));
                        }
                        Err(e) => self.phase = Phase::Failed(format!("bad map from server: {e}")),
                    }
                }
                ServerMsg::Reject { reason } => self.phase = Phase::Failed(format!("Rejected: {reason}")),
                ServerMsg::Snapshot(s) => {
                    if matches!(self.phase, Phase::Playing) {
                        self.on_snapshot(ctx, *s);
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
            self.snapshots.push_back((s.tick, s.players.clone()));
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
            ctx.audio.play(&self.sounds.hurt, 0.6);
        }
        self.last_health = server_state.health;

        self.pending.retain(|c| c.seq > last_cmd);
        let mut st = server_state;
        for cmd in &self.pending {
            simulate(self.my_id, &mut st, cmd, &self.move_cfg, &map.world, TICK_DT);
        }
        if !was_alive && st.alive {
            // Respawned: snap everything.
            self.yaw = st.yaw;
            self.pitch = 0.0;
            self.prev_pred = st;
            self.smooth = Vec3::ZERO;
            self.hud.killed_by = None;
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
                }
                if victim == self.my_id {
                    self.hud.killed_by = Some((kn.clone(), weapon));
                }
                self.hud.feed.push(KillFeedEntry {
                    killer: kn,
                    killer_id: killer,
                    victim: vn,
                    victim_id: victim,
                    weapon,
                    tricks: flags,
                    info: None,
                    age: 0.0,
                });
            }
            GameEvent::Hit { shooter, victim, headshot, .. } => {
                if shooter == self.my_id {
                    self.hud.hitmarker = 0.25;
                    self.hud.hitmarker_head = headshot;
                    let s = if headshot { &self.sounds.headshot } else { &self.sounds.hit };
                    ctx.audio.play(s, 0.45);
                }
                if let (Some(r), Some(v)) = (self.remote(victim), self.visuals.as_mut()) {
                    let hb = crate::shared::player::hitboxes(r.pos, r.ducked);
                    let at = if headshot { hb.head_center } else { (hb.body_min + hb.body_max) * 0.5 + Vec3::Y * 0.3 };
                    v.blood(ctx, at, headshot);
                }
            }
            GameEvent::Shot { shooter, weapon, from, to, impact, normal } => {
                if shooter == self.my_id {
                    return; // already predicted locally
                }
                let muzzle = self
                    .remote(shooter)
                    .map_or(from, |r| Visuals::remote_muzzle(r.pos, r.yaw, r.pitch, r.ducked));
                let sound = self.weapon_sound(weapon);
                ctx.audio.play_at(sound, from, 1.0);
                if let Some(v) = self.visuals.as_mut() {
                    if weapon != WeaponKind::Knife {
                        v.tracer(ctx, muzzle, to, Vec3::new(1.0, 0.85, 0.5));
                        v.muzzle_flash(ctx, muzzle);
                    }
                    if let Some(p) = impact {
                        v.impact(ctx, p, normal);
                    }
                }
            }
            GameEvent::Info { text } => self.hud.feed.push(KillFeedEntry {
                killer: String::new(),
                killer_id: 0,
                victim: String::new(),
                victim_id: 0,
                weapon: WeaponKind::Knife,
                tricks: 0,
                info: Some(text),
                age: 0.0,
            }),
            GameEvent::MatchOver { winner } => {
                let name = self.name_of(winner);
                self.hud.banner = Some((format!("MATCH OVER  -  {name} WINS"), 7.0));
            }
        }
    }

    fn weapon_sound(&self, w: WeaponKind) -> &Sound {
        match w {
            WeaponKind::Rifle => &self.sounds.rifle,
            WeaponKind::Pistol => &self.sounds.pistol,
            WeaponKind::Sniper => &self.sounds.sniper,
            WeaponKind::Knife => &self.sounds.knife,
        }
    }

    // ---------------------------------------------------------------- input

    fn handle_input(&mut self, ctx: &mut Context) {
        let input = ctx.input.clone();
        if input.key_pressed(KeyCode::F11) {
            let fs = ctx.is_fullscreen();
            ctx.set_fullscreen(!fs);
        }
        if input.key_pressed(KeyCode::F10) {
            self.send(&ClientMsg::Disconnect);
            ctx.exit();
        }
        if input.key_pressed(KeyCode::Escape) {
            self.menu = !self.menu;
        }
        if !ctx.is_cursor_grabbed() && !self.menu && input.mouse_pressed(MouseButton::Left) {
            // first click just grabs the mouse
            ctx.set_cursor_grabbed(true);
            return;
        }
        if self.menu && input.mouse_pressed(MouseButton::Left) {
            self.menu = false;
        }
        ctx.set_cursor_grabbed(!self.menu && matches!(self.phase, Phase::Playing));

        if self.menu {
            if input.key_pressed(KeyCode::BracketLeft) {
                self.cfg.sensitivity = (self.cfg.sensitivity - 0.1).max(0.1);
            }
            if input.key_pressed(KeyCode::BracketRight) {
                self.cfg.sensitivity += 0.1;
            }
            if input.key_pressed(KeyCode::Minus) {
                self.cfg.volume = (self.cfg.volume - 0.1).max(0.0);
            }
            if input.key_pressed(KeyCode::Equal) {
                self.cfg.volume = (self.cfg.volume + 0.1).min(1.0);
            }
            if input.key_pressed(KeyCode::Comma) {
                self.cfg.fov = (self.cfg.fov - 2.0).max(50.0);
            }
            if input.key_pressed(KeyCode::Period) {
                self.cfg.fov = (self.cfg.fov + 2.0).min(110.0);
            }
            ctx.audio.master_volume = self.cfg.volume;
            return;
        }
        if !ctx.is_cursor_grabbed() {
            return;
        }

        // Mouse look (CS units), scaled down while zoomed.
        let mut sens = (0.022f32).to_radians() * self.cfg.sensitivity;
        if let Some(z) = self.zoom_fov() {
            sens *= (z.to_radians() * 0.5).tan() / (self.cfg.fov.to_radians() * 0.5).tan();
        }
        let d = input.mouse_delta();
        self.yaw = (self.yaw + d.x * sens).rem_euclid(std::f32::consts::TAU);
        self.pitch = (self.pitch - d.y * sens).clamp(-1.55, 1.55);
        self.anim.sway = (self.anim.sway + d * 0.002).clamp(Vec2::splat(-1.0), Vec2::splat(1.0));

        // Scroll wheel jumps, like every bhop config ever.
        self.jump_latch |= input.key_pressed(KeyCode::Space) || input.scroll() != 0.0;
        self.attack_latch |= input.mouse_pressed(MouseButton::Left);
        self.alt_latch |= input.mouse_pressed(MouseButton::Right);
        for (key, slot) in [(KeyCode::Digit1, 1), (KeyCode::Digit2, 2), (KeyCode::Digit3, 3), (KeyCode::Digit4, 4)] {
            if input.key_pressed(key) {
                self.select_latch = slot;
            }
        }
        if input.key_pressed(KeyCode::KeyQ) {
            self.select_latch = match self.last_weapon {
                WeaponKind::Rifle => 1,
                WeaponKind::Pistol => 2,
                WeaponKind::Knife => 3,
                WeaponKind::Sniper => 4,
            };
        }
    }

    fn make_cmd(&mut self, ctx: &Context) -> UserCmd {
        let i = &ctx.input;
        let active = ctx.is_cursor_grabbed() && !self.menu;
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
            if i.key_down(KeyCode::KeyR) {
                b |= buttons::RELOAD;
            }
            cmd.buttons = b;
            cmd.select = self.select_latch;
        }
        self.jump_latch = false;
        self.attack_latch = false;
        self.alt_latch = false;
        self.select_latch = 0;
        cmd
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
        let ev = simulate(self.my_id, &mut self.pred, &cmd, &self.move_cfg, &map.world, TICK_DT);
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
        let p = &self.pred;
        if let Some(shot) = ev.weapon.shot {
            let def = shot.weapon.def();
            ctx.audio.play(self.weapon_sound(shot.weapon), if shot.weapon == WeaponKind::Knife { 0.6 } else { 0.55 });
            self.anim.kick = 1.0;
            self.punch += def.recoil * 0.6;
            if shot.weapon != WeaponKind::Knife {
                let wall = map.world.trace_ray(shot.origin, shot.origin + shot.dir * def.range);
                let mut end_dist = wall.fraction * def.range;
                let mut hit_player = false;
                for r in self.remotes.iter().filter(|r| r.alive) {
                    if let Some((d, _)) = ray_player(shot.origin, shot.dir, r.pos, r.ducked) {
                        if d < end_dist && !def.penetrates_players {
                            end_dist = d;
                            hit_player = true;
                        }
                    }
                }
                let rot = view_rotation(self.yaw, self.pitch);
                let muzzle = p.mv.eye() + rot * muzzle_offset(shot.weapon);
                let end = shot.origin + shot.dir * end_dist;
                if let Some(v) = self.visuals.as_mut() {
                    v.tracer(ctx, muzzle, end, Vec3::new(1.0, 0.9, 0.6));
                    v.muzzle_flash(ctx, muzzle);
                    if wall.fraction < 1.0 && !hit_player {
                        v.impact(ctx, wall.end, wall.normal);
                    }
                }
            }
        }
        if ev.weapon.dry_fire {
            ctx.audio.play(&self.sounds.dry, 0.5);
        }
        if ev.weapon.reload_started {
            ctx.audio.play(&self.sounds.reload, 0.5);
        }
        if ev.weapon.zoom_changed {
            ctx.audio.play(&self.sounds.scope, 0.4);
        }
        if ev.mv.jumped {
            ctx.audio.play(&self.sounds.step, 0.3);
            // Speedometer turns green/red depending on whether this hop gained speed.
            let speed = self.pred.mv.horizontal_speed();
            self.hud.speed_color = if self.jump_speed == 0.0 { 0.0 } else if speed > self.jump_speed + 0.01 { 1.0 } else { -1.0 };
            self.jump_speed = speed;
        }
        if let Some(v) = ev.mv.landed {
            ctx.audio.play(&self.sounds.land, (v / 12.0).clamp(0.1, 0.8));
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
                    ctx.audio.play(&self.sounds.step, 0.25);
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
            if p1.id == self.my_id {
                continue;
            }
            let p0 = s0.1.iter().find(|p| p.id == p1.id).unwrap_or(p1);
            let teleport = p0.pos.distance(p1.pos) > 5.0 || p0.alive != p1.alive;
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
            });
        }
    }

    // --------------------------------------------------------------- visuals

    fn update_scene(&mut self, ctx: &mut Context, dt: f32) {
        self.interpolate_remotes();
        let alpha = (self.tick_acc / TICK_DT).clamp(0.0, 1.0);
        self.smooth *= (-dt * 12.0).exp();
        // Smooth the view height when crouching on the ground (in the air the
        // feet move instead, so the eye stays put).
        if self.pred.mv.ducked != self.was_ducked {
            if self.pred.mv.on_ground {
                let (from, to) = if self.pred.mv.ducked {
                    (crate::shared::movement::STAND_EYE, crate::shared::movement::CROUCH_EYE)
                } else {
                    (crate::shared::movement::CROUCH_EYE, crate::shared::movement::STAND_EYE)
                };
                self.duck_offset += from - to;
            }
            self.was_ducked = self.pred.mv.ducked;
        }
        self.duck_offset *= (-dt * 14.0).exp();

        let pos = self.prev_pred.mv.pos.lerp(self.pred.mv.pos, alpha) + self.smooth;
        let eye = pos + Vec3::Y * (self.pred.mv.eye_height() + self.duck_offset);

        // Camera follows the spray at half strength (bullets go where the full
        // recoil points), plus a quick decaying kick.
        let recoil_index = self.prev_pred.weapon.recoil_index + (self.pred.weapon.recoil_index - self.prev_pred.weapon.recoil_index) * alpha;
        let (rp, ry) = recoil_offset(self.pred.weapon.current, recoil_index);
        self.punch *= (-dt * 18.0).exp();
        let view_yaw = self.yaw + ry * 0.5;
        let view_pitch = (self.pitch + rp * 0.5 + self.punch).clamp(-1.55, 1.55);
        let fov = self.zoom_fov().unwrap_or(self.cfg.fov);
        ctx.camera.position = eye;
        ctx.camera.yaw = view_yaw;
        ctx.camera.pitch = view_pitch;
        ctx.camera.fov_y = fov.to_radians();
        ctx.camera.near = 0.03;
        ctx.audio.set_listener(eye, ctx.camera.right());

        // Remote players.
        let remotes = self.remotes.clone();
        let present: Vec<u8> = remotes.iter().map(|r| r.id).collect();
        if let Some(v) = self.visuals.as_mut() {
            for r in &remotes {
                v.update_player(ctx, r.id, r.pos, r.yaw, r.pitch, r.ducked, r.alive);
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
                    ctx.audio.play_at(&self.sounds.step, r.pos, 0.6);
                }
            }
        }

        // First-person weapon.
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
        let visible = self.pred.alive && w.zoom == 0 && matches!(self.phase, Phase::Playing);
        let anim = self.anim;
        let current = w.current;
        if let Some(v) = self.visuals.as_mut() {
            v.update_viewmodel(ctx, eye, view_rotation(view_yaw, view_pitch), current, visible, &anim);
            v.update_effects(ctx, dt);
        }
    }

    fn draw_hud(&mut self, ctx: &mut Context) {
        let status = match &self.phase {
            Phase::Connecting { elapsed, .. } => {
                Some(format!("Connecting to {}{}", self.cfg.server, ".".repeat((*elapsed * 2.0) as usize % 4)))
            }
            Phase::Failed(reason) => Some(format!("{reason}   (F10 to quit)")),
            Phase::Playing => None,
        };
        let w = &self.pred.weapon;
        let speed_frac = self.pred.mv.horizontal_speed() / self.move_cfg.max_speed;
        let spread = current_spread(w, speed_frac, self.pred.mv.on_ground, self.pred.mv.ducked);
        let h = ctx.ui.size().y;
        let fov = ctx.camera.fov_y;
        let spread_px = spread.tan() / (fov * 0.5).tan() * h * 0.5;
        let view = HudView {
            my_id: self.my_id,
            alive: self.pred.alive,
            health: self.pred.health,
            weapon: w.current,
            mag: w.mags[w.current.index()],
            reserve: w.reserves[w.current.index()],
            reloading: w.reload > 0.0,
            zoom: w.zoom,
            spread_px,
            speed_ups: self.pred.mv.horizontal_speed() * UNITS_PER_METER,
            respawn_in: self.respawn_in,
            players: &self.roster,
            show_scores: ctx.input.key_down(KeyCode::Tab),
            fps: ctx.time.fps(),
            ping: self.rtt,
            time_left: self.time_left,
            menu: self.menu.then_some(MenuView { sensitivity: self.cfg.sensitivity, volume: self.cfg.volume, fov: self.cfg.fov }),
            status,
        };
        hud::draw(&mut ctx.ui, &self.hud, &view);
    }
}

impl Game for ClientGame {
    fn init(&mut self, ctx: &mut Context) {
        self.visuals = Some(Visuals::new(ctx));
        ctx.audio.master_volume = self.cfg.volume;
        ctx.physics.enabled = false;
        ctx.set_title("STRAFE");
        ctx.camera.position = Vec3::new(0.0, 20.0, 40.0);
        ctx.camera.look_at(Vec3::ZERO);
        let name = self.cfg.name.clone();
        self.send(&ClientMsg::Connect { version: PROTOCOL_VERSION, name });
    }

    fn update(&mut self, ctx: &mut Context) {
        let dt = ctx.time.delta();
        self.clock += dt as f64;
        self.server_time += dt as f64;
        self.socket.flush();
        self.receive(ctx);
        self.handle_input(ctx);
        self.hud.update(dt);

        match &mut self.phase {
            Phase::Connecting { elapsed, resend } => {
                *elapsed += dt;
                *resend -= dt;
                let (e, r) = (*elapsed, *resend);
                if r <= 0.0 {
                    if let Phase::Connecting { resend, .. } = &mut self.phase {
                        *resend = 0.5;
                    }
                    let name = self.cfg.name.clone();
                    self.send(&ClientMsg::Connect { version: PROTOCOL_VERSION, name });
                }
                if e > 15.0 {
                    self.phase = Phase::Failed(format!("No response from {}", self.cfg.server));
                }
            }
            Phase::Failed(_) => {}
            Phase::Playing => {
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
            }
        }
        self.update_scene(ctx, dt);
        self.draw_hud(ctx);
    }
}

impl Drop for ClientGame {
    fn drop(&mut self) {
        for _ in 0..3 {
            self.send(&ClientMsg::Disconnect);
        }
        self.socket.flush();
    }
}
