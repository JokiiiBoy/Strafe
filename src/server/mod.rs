//! Authoritative game server: simulates every player from their commands,
//! runs the game mode (deathmatch, team deathmatch, team rounds), does
//! lag-compensated hit detection with wall penetration, scoring and
//! trickshot detection, and broadcasts snapshots.

pub mod bots;
pub mod config;

use crate::shared::ballistics::trace_bullet;
use crate::shared::map::Map;
use crate::shared::movement::MoveState;
use crate::shared::player::{freeze_cmd, ray_player, simulate, PlayerState, UserCmd};
use crate::shared::protocol::{
    tricks, ClientMsg, GameEvent, NetPlayer, OwnState, RoundInfo, ServerInfo, ServerMsg, Snapshot,
};
use crate::shared::rules::{GameMode, RoundPhase, Team};
use crate::shared::weapons::{Shot, WeaponKind, WeaponState};
use crate::shared::{MAX_PLAYERS, PROTOCOL_ID, PROTOCOL_VERSION, TICK_DT, TICK_RATE};
use bots::Bot;
pub use config::ServerConfig;
use rust_engine::glam::Vec3;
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
    quit: bool,
}

fn wrap_angle(a: f32) -> f32 {
    (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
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
            round: Round { phase: RoundPhase::Warmup, timer: 0.0, number: 0, wins: [0; 2] },
            team_scores: [0; 2],
            quit: false,
        };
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
        self.events.push_back((self.next_event, self.tick, e));
        self.next_event += 1;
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
        });
        let i = self.players.len() - 1;
        if self.cfg.mode == GameMode::Rounds && matches!(self.round.phase, RoundPhase::Live | RoundPhase::Ended) {
            self.players[i].respawn = f32::INFINITY; // joins next round
        } else {
            self.respawn(i);
        }
    }

    /// Add or remove bots to reach `n`.
    pub fn set_bot_count(&mut self, n: usize) {
        let n = n.min(MAX_PLAYERS);
        while self.players.iter().filter(|p| p.bot.is_some()).count() > n {
            let i = self.players.iter().rposition(|p| p.bot.is_some()).unwrap();
            let p = self.players.remove(i);
            self.info(format!("{} left", p.name));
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
            let d = others
                .iter()
                .map(|(o, enemy)| o.distance(spawn.pos) * if *enemy { 1.0 } else { 4.0 })
                .fold(100.0, f32::min)
                + self.rand() * 4.0;
            if d > best.0 {
                best = (d, s);
            }
        }
        let spawn = spawns[best.1];
        let rounds = self.cfg.mode == GameMode::Rounds && self.round.phase != RoundPhase::Warmup;
        let p = &mut self.players[i];
        let mut weapon = WeaponState::default();
        if let Some(bot) = &mut p.bot {
            weapon.current = bot.pick_weapon();
        }
        p.state = PlayerState { mv: MoveState { pos: spawn.pos, ..Default::default() }, weapon, yaw: spawn.yaw, pitch: 0.0, health: 100, alive: true };
        p.last_yaw = spawn.yaw;
        p.yaw_history.clear();
        p.respawn = 0.0;
        p.protected = if rounds { 0.0 } else { SPAWN_PROTECTION };
    }

    // ------------------------------------------------------------ main loop

    /// Run in real time until `stop` is set or the `quit` command is given.
    /// Lines from `console` are executed as admin commands.
    pub fn run(mut self, stop: Arc<AtomicBool>, console: Option<Receiver<String>>) {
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
        self.receive();

        for i in 0..self.players.len() {
            if self.players[i].pending.len() > 32 {
                let excess = self.players[i].pending.len() - 32;
                self.players[i].pending.drain(..excess);
            }
            while let Some(cmd) = self.players[i].pending.pop_front() {
                self.process_cmd(i, cmd);
            }
        }

        let seen: Vec<bots::Seen> = self
            .players
            .iter()
            .map(|p| bots::Seen { id: p.id, pos: p.state.mv.pos, ducked: p.state.mv.ducked, alive: p.state.alive, team: p.team })
            .collect();
        for i in 0..self.players.len() {
            let Some(mut bot) = self.players[i].bot.take() else { continue };
            let p = &self.players[i];
            let mut cmd = bot.think(p.id, p.team, &p.state, &seen, &self.map, &self.cfg.move_cfg);
            cmd.view_tick = self.tick as f32;
            self.players[i].bot = Some(bot);
            self.process_cmd(i, cmd);
        }

        self.apply_lava();
        self.update_mode();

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
            let p = self.players.remove(i);
            self.info(format!("{} timed out", p.name));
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
            if !p.state.alive || !self.map.in_lava(p.state.mv.pos) {
                p.burn = 0.0;
                continue;
            }
            p.burn += LAVA_DPS * TICK_DT;
            let whole = p.burn.floor();
            p.burn -= whole;
            p.state.health -= whole as i32;
            if p.state.health <= 0 {
                let rounds = self.cfg.mode == GameMode::Rounds && self.round.phase != RoundPhase::Warmup;
                p.state.alive = false;
                p.state.health = 0;
                p.deaths += 1;
                p.score -= 50;
                p.respawn = if rounds { f32::INFINITY } else { RESPAWN_TIME };
                let (victim, name) = (p.id, p.name.clone());
                log::info!("{name} burned in lava");
                self.push_event(GameEvent::Died { victim, cause: "lava".into() });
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
    }

    fn end_match(&mut self, team: Team) {
        let winner = self.players.iter().max_by_key(|p| p.score).map(|p| p.id).unwrap_or(0);
        if let Some(w) = self.players.iter().find(|p| p.id == winner) {
            log::info!("match over: team {} / top player {} ({} pts)", team.name(), w.name, w.score);
        }
        self.push_event(GameEvent::MatchOver { winner, team });
        self.restart();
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
        self.round = Round { phase: RoundPhase::Warmup, timer: 0.0, number: 0, wins: [0; 2] };
        for i in 0..self.players.len() {
            self.respawn(i);
        }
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
        self.cfg.map_source = source.to_string();
        self.history.clear();
        self.restart();
        self.broadcast_map();
        Ok(())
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
                       restart, timelimit <s>, password [pw], hostname <name>, set <key> <value>, quit"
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
                        let p = self.players.remove(i);
                        if let (Some(addr), Some(sock)) = (p.addr, self.socket.as_mut()) {
                            let _ = sock.send(addr, &ServerMsg::Reject { reason: "kicked by admin".into() });
                        }
                        self.info(format!("{} was kicked", p.name));
                        format!("kicked {}", p.name)
                    }
                    None => format!("no player `{arg}`"),
                }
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
                let source = if arg.is_empty() || arg == "default" {
                    Ok(crate::shared::map::DEFAULT_MAP.to_string())
                } else {
                    std::fs::read_to_string(arg)
                };
                match source.map_err(anyhow::Error::from).and_then(|s| self.load_map(&s)) {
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
                match self.cfg.set(key, value.trim()) {
                    Ok(()) => format!("{key} = {}", value.trim()),
                    Err(e) => e,
                }
            }
            "quit" | "exit" => {
                self.quit = true;
                "shutting down".into()
            }
            other => format!("unknown command `{other}` (try help)"),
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
                ClientMsg::Connect { version, name, password } => {
                    let reject = |socket: &mut NetSocket, reason: &str| {
                        let _ = socket.send(addr, &ServerMsg::Reject { reason: reason.into() });
                    };
                    if version != PROTOCOL_VERSION {
                        reject(&mut socket, &format!("version mismatch (server {PROTOCOL_VERSION}, you {version})"));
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
                ClientMsg::ChangeTeam { team } => {
                    if let Some(i) = idx {
                        self.change_team(i, team);
                    }
                }
                ClientMsg::Disconnect => {
                    if let Some(i) = idx {
                        let p = self.players.remove(i);
                        self.info(format!("{} left", p.name));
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
        if self.frozen() {
            freeze_cmd(&mut cmd);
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
        let ev = simulate(id, &mut p.state, &cmd, &self.cfg.move_cfg, &self.map.world, TICK_DT);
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
        let shooter_id = self.players[shooter].id;
        let shooter_team = self.players[shooter].team;
        let path = trace_bullet(&self.map.world, shot.origin, shot.dir, def);

        let positions = self.rewind(view_tick);
        let friendly = |id: u8| -> bool {
            shooter_team != Team::None && self.players.iter().any(|p| p.id == id && p.team == shooter_team)
        };
        let mut hits: Vec<(f32, bool, u8)> = positions
            .iter()
            .filter(|(id, _, _, alive)| *id != shooter_id && *alive && !friendly(*id))
            .filter_map(|&(id, pos, ducked, _)| {
                ray_player(shot.origin, shot.dir, pos, ducked).filter(|(d, _)| *d < path.stop).map(|(d, hs)| (d, hs, id))
            })
            .collect();
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        if !def.penetrates_players {
            hits.truncate(1);
        }

        let stop_dist = if def.penetrates_players { path.stop } else { hits.first().map_or(path.stop, |h| h.0) };
        let impacts: Vec<(Vec3, Vec3)> =
            path.impacts.iter().copied().filter(|(p, _)| p.distance(shot.origin) <= stop_dist + 0.01).collect();
        if shot.weapon != WeaponKind::Knife || !hits.is_empty() || !impacts.is_empty() {
            self.push_event(GameEvent::Shot {
                shooter: shooter_id,
                weapon: shot.weapon,
                from: shot.origin,
                to: shot.origin + shot.dir * stop_dist,
                impacts,
            });
        }

        let mut kills_this_shot = 0;
        for (dist, headshot, victim_id) in hits {
            let Some(v) = self.players.iter().position(|p| p.id == victim_id) else { continue };
            if !self.players[v].state.alive || self.players[v].protected > 0.0 {
                continue;
            }
            let (wall_mult, walls) = path.at(dist);
            let mult = if headshot { def.headshot_mult } else { 1.0 };
            let damage = (def.damage * mult * def.falloff.powf(dist / 10.0) * wall_mult).round() as i32;
            if damage <= 0 {
                continue;
            }
            self.players[v].state.health -= damage;
            self.push_event(GameEvent::Hit { shooter: shooter_id, victim: victim_id, damage: damage as u16, headshot });
            if self.players[v].state.health <= 0 {
                kills_this_shot += 1;
                self.kill(shooter, v, shot, headshot, dist, kills_this_shot, walls > 0);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn kill(&mut self, k: usize, v: usize, shot: Shot, headshot: bool, dist: f32, nth: u32, wallbang: bool) {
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
            if wallbang {
                flags |= tricks::WALLBANG;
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
        log::info!("{} killed {} with {} {:?}", self.players[k].name, self.players[v].name, shot.weapon.def().name, tricks::names(flags));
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
                team: p.team,
                reloading: p.state.weapon.reload > 0.0,
            })
            .collect();
        let round = RoundInfo {
            phase: self.round.phase,
            round: self.round.number,
            wins: self.round.wins,
            alive: [self.alive_count(Team::Red) as u8, self.alive_count(Team::Blue) as u8],
            rounds_to_win: self.cfg.rounds_to_win,
        };
        let time_left = if self.cfg.mode == GameMode::Rounds { self.round.timer.max(0.0) } else { self.time_left };
        for p in &self.players {
            let Some(addr) = p.addr else { continue };
            let events: Vec<(u32, GameEvent)> =
                self.events.iter().filter(|(id, _, _)| *id > p.ack_event).take(16).map(|(id, _, e)| (*id, e.clone())).collect();
            let respawn_in = if p.respawn.is_finite() { p.respawn.max(0.0) } else { -1.0 };
            let snap = Snapshot {
                tick: self.tick,
                you: Some(OwnState { last_cmd: p.last_cmd, state: p.state, respawn_in }),
                players: players.clone(),
                events,
                echo_time: p.client_time,
                time_left,
                mode: self.cfg.mode,
                round,
                team_scores: self.team_scores,
                frag_limit: self.cfg.frag_limit,
            };
            let _ = socket.send(addr, &ServerMsg::Snapshot(Box::new(snap)));
        }
        self.socket = Some(socket);
    }
}

#[cfg(test)]
mod tests;
