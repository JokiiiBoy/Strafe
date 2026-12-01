//! Authoritative game server: simulates every player from their commands,
//! does lag-compensated hit detection, scoring and trickshot detection, and
//! broadcasts snapshots.

pub mod bots;

use crate::shared::map::Map;
use crate::shared::movement::MoveConfig;
use crate::shared::player::{ray_player, simulate, PlayerState, UserCmd};
use crate::shared::protocol::{tricks, ClientMsg, GameEvent, NetPlayer, OwnState, ServerMsg, Snapshot};
use crate::shared::weapons::{Shot, WeaponKind, WeaponState};
use crate::shared::{MAX_PLAYERS, PROTOCOL_ID, PROTOCOL_VERSION, TICK_DT, TICK_RATE};
use bots::Bot;
use rust_engine::glam::Vec3;
use rust_engine::net::NetSocket;
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// (id, feet position, ducked, alive) recorded each tick for lag compensation.
type HistoryEntry = (u8, Vec3, bool, bool);

const RESPAWN_TIME: f32 = 2.0;
const SPAWN_PROTECTION: f32 = 1.5;
const TIMEOUT_TICKS: u32 = TICK_RATE * 10;
const MAX_LAG_COMP: f32 = 0.25;
const HISTORY_TICKS: usize = TICK_RATE as usize;

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub port: u16,
    pub bots: usize,
    pub bot_skill: f32,
    pub move_cfg: MoveConfig,
    pub map_source: String,
    /// Match length in seconds.
    pub match_time: f32,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            port: crate::shared::DEFAULT_PORT,
            bots: 0,
            bot_skill: 0.5,
            move_cfg: MoveConfig::default(),
            map_source: crate::shared::map::DEFAULT_MAP.to_string(),
            match_time: 600.0,
        }
    }
}

struct Player {
    id: u8,
    name: String,
    addr: Option<SocketAddr>,
    bot: Option<Bot>,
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
}

pub struct Server {
    socket: Option<NetSocket>,
    pub map: Map,
    pub cfg: ServerConfig,
    tick: u32,
    players: Vec<Player>,
    events: VecDeque<(u32, u32, GameEvent)>,
    next_event: u32,
    /// Per tick: (id, pos, ducked, alive)
    history: VecDeque<(u32, Vec<HistoryEntry>)>,
    rng: u32,
    time_left: f32,
}

fn wrap_angle(a: f32) -> f32 {
    let t = std::f32::consts::TAU;
    (a + std::f32::consts::PI).rem_euclid(t) - std::f32::consts::PI
}

impl Server {
    /// Create a server. With `bind = false` no socket is opened (for tests).
    pub fn new(cfg: ServerConfig, bind: bool) -> anyhow::Result<Self> {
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
        };
        for i in 0..server.cfg.bots.min(MAX_PLAYERS) {
            let id = server.free_id().unwrap();
            let name = bots::BOT_NAMES[i % bots::BOT_NAMES.len()].to_string();
            let skill = server.cfg.bot_skill;
            server.add_player(id, name, None, Some(Bot::new(id as u32 * 7919 + 1, skill)));
        }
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

    fn add_player(&mut self, id: u8, name: String, addr: Option<SocketAddr>, bot: Option<Bot>) {
        log::info!("{name} joined");
        self.push_event(GameEvent::Info { text: format!("{name} joined") });
        self.players.push(Player {
            id,
            name,
            addr,
            bot,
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
        });
        let i = self.players.len() - 1;
        self.respawn(i);
    }

    fn push_event(&mut self, e: GameEvent) {
        self.events.push_back((self.next_event, self.tick, e));
        self.next_event += 1;
    }

    #[allow(dead_code)]
    pub fn player_count(&self) -> usize {
        self.players.len()
    }

    /// Total kills so far (for tests and logs).
    #[allow(dead_code)]
    pub fn total_kills(&self) -> u32 {
        self.players.iter().map(|p| p.kills as u32).sum()
    }

    fn respawn(&mut self, i: usize) {
        // Pick the spawn farthest from living enemies, with a bit of randomness.
        let others: Vec<Vec3> = self
            .players
            .iter()
            .enumerate()
            .filter(|(j, p)| *j != i && p.state.alive)
            .map(|(_, p)| p.state.mv.pos)
            .collect();
        let mut best = (f32::MIN, 0);
        for s in 0..self.map.spawns.len() {
            let pos = self.map.spawns[s].0;
            let d = others.iter().map(|o| o.distance(pos)).fold(100.0, f32::min) + self.rand() * 8.0;
            if d > best.0 {
                best = (d, s);
            }
        }
        let (pos, yaw) = self.map.spawns[best.1];
        let p = &mut self.players[i];
        let mut weapon = WeaponState::default();
        if let Some(bot) = &mut p.bot {
            weapon.current = bot.pick_weapon();
        }
        p.state = PlayerState {
            mv: crate::shared::movement::MoveState { pos, ..Default::default() },
            weapon,
            yaw,
            pitch: 0.0,
            health: 100,
            alive: true,
        };
        p.last_yaw = yaw;
        p.yaw_history.clear();
        p.respawn = 0.0;
        p.protected = SPAWN_PROTECTION;
    }

    /// Run the server in real time until `stop` is set.
    pub fn run(mut self, stop: Arc<AtomicBool>) {
        let dt = Duration::from_secs_f64(1.0 / TICK_RATE as f64);
        let mut next = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            self.tick();
            next += dt;
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else if now - next > Duration::from_millis(250) {
                next = now; // fell far behind; don't try to catch up
            }
        }
    }

    pub fn tick(&mut self) {
        self.tick += 1;
        self.receive();

        // Human commands.
        for i in 0..self.players.len() {
            if self.players[i].pending.len() > 32 {
                let excess = self.players[i].pending.len() - 32;
                self.players[i].pending.drain(..excess);
            }
            while let Some(cmd) = self.players[i].pending.pop_front() {
                self.process_cmd(i, cmd);
            }
        }

        // Bots.
        let snapshot: Vec<bots::Seen> = self
            .players
            .iter()
            .map(|p| bots::Seen { id: p.id, pos: p.state.mv.pos, ducked: p.state.mv.ducked, alive: p.state.alive })
            .collect();
        for i in 0..self.players.len() {
            let Some(mut bot) = self.players[i].bot.take() else { continue };
            let mut cmd = bot.think(self.players[i].id, &self.players[i].state, &snapshot, &self.map, &self.cfg.move_cfg);
            cmd.view_tick = self.tick as f32;
            self.players[i].bot = Some(bot);
            self.process_cmd(i, cmd);
        }

        // Respawns.
        for i in 0..self.players.len() {
            if !self.players[i].state.alive {
                self.players[i].respawn -= TICK_DT;
                if self.players[i].respawn <= 0.0 {
                    self.respawn(i);
                }
            }
        }

        // Lag-compensation history.
        let frame = self.players.iter().map(|p| (p.id, p.state.mv.pos, p.state.mv.ducked, p.state.alive)).collect();
        self.history.push_back((self.tick, frame));
        while self.history.len() > HISTORY_TICKS {
            self.history.pop_front();
        }

        // Match timer.
        self.time_left -= TICK_DT;
        if self.time_left <= 0.0 {
            let winner = self.players.iter().max_by_key(|p| p.score).map(|p| p.id).unwrap_or(0);
            if let Some(w) = self.players.iter().find(|p| p.id == winner) {
                log::info!("match over, {} wins with {} points", w.name, w.score);
            }
            self.push_event(GameEvent::MatchOver { winner });
            for i in 0..self.players.len() {
                let p = &mut self.players[i];
                p.kills = 0;
                p.deaths = 0;
                p.score = 0;
                self.respawn(i);
            }
            self.time_left = self.cfg.match_time;
        }

        // Drop silent clients.
        let tick = self.tick;
        let gone: Vec<usize> = (0..self.players.len())
            .filter(|&i| self.players[i].addr.is_some() && tick - self.players[i].last_heard > TIMEOUT_TICKS)
            .collect();
        for i in gone.into_iter().rev() {
            let p = self.players.remove(i);
            self.push_event(GameEvent::Info { text: format!("{} timed out", p.name) });
        }

        while self.events.front().is_some_and(|(_, t, _)| tick - t > TICK_RATE * 3) {
            self.events.pop_front();
        }
        self.send_snapshots();
    }

    fn receive(&mut self) {
        let Some(mut socket) = self.socket.take() else { return };
        while let Some((addr, msg)) = socket.recv::<ClientMsg>() {
            let idx = self.players.iter().position(|p| p.addr == Some(addr));
            match msg {
                ClientMsg::Connect { version, name } => {
                    if version != PROTOCOL_VERSION {
                        let reason = format!("version mismatch (server {PROTOCOL_VERSION}, client {version})");
                        let _ = socket.send(addr, &ServerMsg::Reject { reason });
                        continue;
                    }
                    let id = match idx {
                        Some(i) => self.players[i].id,
                        None => {
                            // Make room by kicking a bot if full.
                            if self.free_id().is_none() {
                                if let Some(b) = self.players.iter().position(|p| p.bot.is_some()) {
                                    self.players.remove(b);
                                }
                            }
                            let Some(id) = self.free_id() else {
                                let _ = socket.send(addr, &ServerMsg::Reject { reason: "server full".into() });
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
                    let newest_queued = p.pending.back().map_or(p.last_cmd, |c| c.seq);
                    let mut fresh: Vec<UserCmd> = cmds.into_iter().filter(|c| c.seq > newest_queued).collect();
                    fresh.sort_by_key(|c| c.seq);
                    p.pending.extend(fresh);
                }
                ClientMsg::Disconnect => {
                    if let Some(i) = idx {
                        let p = self.players.remove(i);
                        log::info!("{} left", p.name);
                        self.push_event(GameEvent::Info { text: format!("{} left", p.name) });
                    }
                }
            }
        }
        self.socket = Some(socket);
    }

    fn process_cmd(&mut self, i: usize, cmd: UserCmd) {
        let p = &mut self.players[i];
        p.last_cmd = cmd.seq;
        if !p.state.alive {
            return;
        }
        // Track turning for 360 detection (~0.8 s window).
        let delta = wrap_angle(cmd.yaw - p.last_yaw);
        p.last_yaw = cmd.yaw;
        p.yaw_history.push_back((cmd.seq, delta));
        while p.yaw_history.front().is_some_and(|(s, _)| cmd.seq.saturating_sub(*s) > 52) {
            p.yaw_history.pop_front();
        }
        p.scoped_time = if p.state.weapon.zoom > 0 { p.scoped_time + TICK_DT } else { 0.0 };
        p.protected = (p.protected - TICK_DT).max(0.0);

        let id = p.id;
        let ev = simulate(id, &mut p.state, &cmd, &self.cfg.move_cfg, &self.map.world, TICK_DT);
        if let Some(shot) = ev.weapon.shot {
            self.players[i].protected = 0.0;
            self.fire(i, shot, cmd.view_tick);
        }
    }

    /// Positions of everyone at a (fractional) past tick.
    fn rewind(&self, view_tick: f32) -> Vec<(u8, Vec3, bool, bool)> {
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
        let shooter_id = self.players[shooter].id;
        let end = shot.origin + shot.dir * def.range;
        let wall = self.map.world.trace_ray(shot.origin, end);
        let wall_dist = wall.fraction * def.range;

        let positions = self.rewind(view_tick);
        let mut hits: Vec<(f32, bool, u8)> = positions
            .iter()
            .filter(|(id, _, _, alive)| *id != shooter_id && *alive)
            .filter_map(|&(id, pos, ducked, _)| {
                ray_player(shot.origin, shot.dir, pos, ducked).filter(|(d, _)| *d < wall_dist).map(|(d, hs)| (d, hs, id))
            })
            .collect();
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        if !def.penetrates_players {
            hits.truncate(1);
        }

        let stop_dist = if def.penetrates_players { wall_dist } else { hits.first().map_or(wall_dist, |h| h.0) };
        let hit_wall = wall.fraction < 1.0 && (def.penetrates_players || hits.is_empty());
        if shot.weapon != WeaponKind::Knife || !hits.is_empty() || hit_wall {
            self.push_event(GameEvent::Shot {
                shooter: shooter_id,
                weapon: shot.weapon,
                from: shot.origin,
                to: shot.origin + shot.dir * stop_dist,
                impact: hit_wall.then_some(wall.end),
                normal: wall.normal,
            });
        }

        let mut kills_this_shot = 0;
        for (dist, headshot, victim_id) in hits {
            let Some(v) = self.players.iter().position(|p| p.id == victim_id) else { continue };
            if !self.players[v].state.alive || self.players[v].protected > 0.0 {
                continue;
            }
            let mult = if headshot { def.headshot_mult } else { 1.0 };
            let damage = (def.damage * mult * def.falloff.powf(dist / 10.0)).round() as i32;
            self.players[v].state.health -= damage;
            self.push_event(GameEvent::Hit { shooter: shooter_id, victim: victim_id, damage: damage as u16, headshot });
            if self.players[v].state.health <= 0 {
                kills_this_shot += 1;
                self.kill(shooter, v, shot, headshot, dist, kills_this_shot);
            }
        }
    }

    fn kill(&mut self, k: usize, v: usize, shot: Shot, headshot: bool, dist: f32, nth: u32) {
        let cfg = self.cfg.move_cfg;
        let mut flags = 0u16;
        {
            let killer = &self.players[k];
            let victim = &self.players[v];
            if headshot && shot.weapon != WeaponKind::Knife {
                flags |= tricks::HEADSHOT;
            }
            if shot.weapon == WeaponKind::Sniper {
                if !shot.scoped {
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
            if nth >= 2 {
                flags |= tricks::COLLATERAL;
            }
            if killer.state.mv.horizontal_speed() > cfg.max_speed * 1.5 {
                flags |= tricks::SPEED;
            }
            if !victim.state.mv.on_ground {
                flags |= tricks::MIDAIR;
            }
            if shot.weapon == WeaponKind::Knife {
                flags |= tricks::KNIFE;
            }
        }
        let score = 100 + tricks::bonus(flags);
        let (killer_id, victim_id) = (self.players[k].id, self.players[v].id);
        {
            let victim = &mut self.players[v];
            victim.state.alive = false;
            victim.state.health = 0;
            victim.deaths += 1;
            victim.respawn = RESPAWN_TIME;
        }
        self.players[k].kills += 1;
        self.players[k].score += score;
        log::info!(
            "{} killed {} with {} {:?}",
            self.players[k].name,
            self.players[v].name,
            shot.weapon.def().name,
            tricks::names(flags)
        );
        self.push_event(GameEvent::Kill { killer: killer_id, victim: victim_id, weapon: shot.weapon, tricks: flags, score });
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
            })
            .collect();
        for p in &self.players {
            let Some(addr) = p.addr else { continue };
            let events: Vec<(u32, GameEvent)> =
                self.events.iter().filter(|(id, _, _)| *id > p.ack_event).take(16).map(|(id, _, e)| (*id, e.clone())).collect();
            let snap = Snapshot {
                tick: self.tick,
                you: Some(OwnState { last_cmd: p.last_cmd, state: p.state, respawn_in: p.respawn.max(0.0) }),
                players: players.clone(),
                events,
                echo_time: p.client_time,
                time_left: self.time_left,
            };
            let _ = socket.send(addr, &ServerMsg::Snapshot(Box::new(snap)));
        }
        self.socket = Some(socket);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bots_fight_and_score_kills() {
        let cfg = ServerConfig { bots: 6, bot_skill: 0.8, ..Default::default() };
        let mut server = Server::new(cfg, false).unwrap();
        for _ in 0..TICK_RATE * 90 {
            server.tick();
        }
        let kills = server.total_kills();
        for p in &server.players { eprintln!("{:10} K {:3} D {:3} score {}", p.name, p.kills, p.deaths, p.score); }
        assert!(kills >= 3, "only {kills} kills in 90 s");
        // Everyone is either alive or waiting to respawn, and nobody fell out of the map.
        for p in &server.players {
            assert!(p.state.mv.pos.y > -1.0, "{} at {:?}", p.name, p.state.mv.pos);
        }
    }

    /// A fake client talks to a real server over localhost UDP and checks that
    /// its own prediction matches the server bit-for-bit.
    #[test]
    fn networked_prediction_matches_server() {
        use crate::shared::player::buttons;
        let cfg = ServerConfig { port: 0, bots: 2, ..Default::default() };
        let mut server = Server::new(cfg, true).unwrap();
        let addr = SocketAddr::from(([127, 0, 0, 1], server.local_addr().unwrap().port()));
        let mut sock = NetSocket::bind("127.0.0.1:0", PROTOCOL_ID).unwrap();
        sock.send(addr, &ClientMsg::Connect { version: PROTOCOL_VERSION, name: "tester".into() }).unwrap();

        let pump = |server: &mut Server, sock: &mut NetSocket| -> Vec<ServerMsg> {
            server.tick();
            std::thread::sleep(Duration::from_millis(1));
            let mut out = Vec::new();
            while let Some((_, m)) = sock.recv::<ServerMsg>() {
                out.push(m);
            }
            out
        };

        let mut my_id = 0;
        let mut map = None;
        for _ in 0..50 {
            for m in pump(&mut server, &mut sock) {
                if let ServerMsg::Welcome { id, map: src, .. } = m {
                    my_id = id;
                    map = Some(Map::parse(&src).unwrap());
                }
            }
            if map.is_some() {
                break;
            }
        }
        let map = map.expect("no welcome");
        assert_eq!(server.player_count(), 3);

        // Wait for our first snapshot to learn our spawn state.
        let mut state = None;
        for _ in 0..50 {
            for m in pump(&mut server, &mut sock) {
                if let ServerMsg::Snapshot(s) = m {
                    state = s.you.map(|y| y.state);
                }
            }
            if state.is_some() {
                break;
            }
        }
        let mut predicted = state.expect("no snapshot");
        let move_cfg = MoveConfig::default();

        // Run forward, jumping, turning, firing - predicting locally.
        let mut cmds = Vec::new();
        for seq in 1..=200u32 {
            let mut b = 0;
            if seq % 40 < 20 {
                b |= buttons::JUMP;
            }
            if seq % 30 == 0 {
                b |= buttons::ATTACK;
            }
            let cmd = UserCmd { seq, forward: 1, side: if seq % 50 < 25 { 1 } else { -1 }, yaw: predicted.yaw + seq as f32 * 0.01, buttons: b, ..Default::default() };
            simulate(my_id, &mut predicted, &cmd, &move_cfg, &map.world, TICK_DT);
            cmds.push(cmd);
            let recent: Vec<UserCmd> = cmds.iter().rev().take(4).rev().copied().collect();
            sock.send(addr, &ClientMsg::Input { cmds: recent, ack_event: 0, client_time: 0.0, rtt_ms: 0 }).unwrap();
            let _ = pump(&mut server, &mut sock);
        }
        // Let the server catch up and read its authoritative state.
        let mut last = None;
        for _ in 0..20 {
            for m in pump(&mut server, &mut sock) {
                if let ServerMsg::Snapshot(s) = m {
                    last = s.you;
                }
            }
        }
        let own = last.unwrap();
        assert_eq!(own.last_cmd, 200);
        if own.state.alive {
            assert_eq!(own.state.mv, predicted.mv, "prediction diverged from server");
            assert_eq!(own.state.weapon.mags, predicted.weapon.mags);
            assert!(predicted.mv.pos.distance(state.unwrap().mv.pos) > 1.0, "didn't move");
        }
    }

    #[test]
    fn rewind_interpolates_history() {
        let mut server = Server::new(ServerConfig { bots: 1, ..Default::default() }, false).unwrap();
        server.history.clear();
        server.history.push_back((10, vec![(1, Vec3::ZERO, false, true)]));
        server.history.push_back((11, vec![(1, Vec3::new(1.0, 0.0, 0.0), false, true)]));
        server.tick = 11;
        let r = server.rewind(10.25);
        assert!((r[0].1.x - 0.25).abs() < 1e-5);
    }
}
