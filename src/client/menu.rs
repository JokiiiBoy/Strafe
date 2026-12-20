//! Main menu: host a game, browse/join servers, settings.

use super::eastereggs::MenuEggs;
use super::settings::Settings;
use super::widgets::{Gui, ACCENT, DIM, TEXT};
use crate::shared::protocol::{ClientMsg, ServerInfo};
use crate::shared::rules::GameMode;
use crate::shared::{DEFAULT_PORT, PROTOCOL_VERSION};
use rust_engine::net::NetSocket;
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Main,
    Host,
    Join,
    Settings,
}

pub enum MenuAction {
    None,
    Host,
    Connect { addr: SocketAddr, password: String },
    Quit,
}

pub struct BrowserEntry {
    pub addr: SocketAddr,
    pub info: ServerInfo,
    pub ping_ms: f32,
    pub lan: bool,
    /// Verified official server (certificate + signed nonce).
    pub official: bool,
}

pub use crate::shared::random_u32;

pub struct Menu {
    pub screen: Screen,
    focus: u32,
    ip: String,
    password: String,
    pub message: Option<String>,
    servers: Vec<BrowserEntry>,
    pending: HashMap<u32, Instant>,
    query_timer: f32,
    nonce: u32,
    /// Nonce of our last request to the master server.
    list_nonce: u32,
    pub eggs: MenuEggs,
}

const ID_NAME: u32 = 1;
const ID_IP: u32 = 10;
const ID_PASSWORD: u32 = 11;
const ID_HOST_NAME: u32 = 20;
const ID_HOST_PASSWORD: u32 = 21;

/// Where to broadcast LAN queries: 255.255.255.255 and the local network's
/// own broadcast address (e.g. 192.168.1.255). Windows sends 255.255.255.255
/// out of a single adapter, often a VPN or virtual one, so the subnet address
/// is what reliably reaches the other PCs.
fn lan_broadcasts() -> Vec<Ipv4Addr> {
    let mut v = vec![Ipv4Addr::BROADCAST];
    if let Some(ip) = local_ipv4().filter(|ip| ip.is_private()) {
        let [a, b, c, _] = ip.octets();
        v.push(Ipv4Addr::new(a, b, c, 255));
    }
    v
}

/// This PC's address on the network with the default route. Connecting a UDP
/// socket only picks a route; nothing is sent.
fn local_ipv4() -> Option<Ipv4Addr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    match s.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) if !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

/// Parse "host", "host:port", "1.2.3.4:27016".
pub fn resolve(host: &str) -> Option<SocketAddr> {
    let host = host.trim();
    if host.is_empty() {
        return None;
    }
    let with_port = if host.contains(':') { host.to_string() } else { format!("{host}:{DEFAULT_PORT}") };
    with_port.to_socket_addrs().ok()?.find(|a| a.is_ipv4())
}

impl Menu {
    pub fn new() -> Self {
        Self {
            screen: Screen::Main,
            focus: 0,
            ip: String::new(),
            password: String::new(),
            message: None,
            servers: Vec::new(),
            pending: HashMap::new(),
            query_timer: 0.0,
            list_nonce: 0,
            nonce: 1,
            eggs: MenuEggs::new(),
        }
    }

    pub fn typing(&self) -> bool {
        self.focus != 0
    }

    /// Broadcast a query on the LAN and ping recent servers.
    fn refresh(&mut self, socket: &mut NetSocket, settings: &Settings) {
        let _ = socket.set_broadcast(true);
        self.servers.retain(|s| !s.lan || s.ping_ms < 1000.0);
        let mut targets: Vec<(SocketAddr, bool)> = Vec::new();
        for ip in lan_broadcasts() {
            targets.extend((DEFAULT_PORT..DEFAULT_PORT + 5).map(|p| (SocketAddr::from((ip, p)), true)));
        }
        targets.push((SocketAddr::from(([127, 0, 0, 1], DEFAULT_PORT)), true));
        for r in &settings.recent {
            if let Some(a) = resolve(r) {
                targets.push((a, false));
            }
        }
        // Internet servers from the master server.
        if let Some(master) = resolve(&settings.master) {
            self.list_nonce = random_u32();
            let _ = socket.send(master, &ClientMsg::ListServers { nonce: self.list_nonce });
        }
        for (addr, _) in targets {
            // Random nonces: official servers sign them, so answers can't be replayed.
            self.nonce = random_u32();
            self.pending.insert(self.nonce, Instant::now());
            let _ = socket.send(addr, &ClientMsg::Query { nonce: self.nonce });
        }
        self.pending.retain(|_, t| t.elapsed().as_secs_f32() < 5.0);
    }

    /// The master server's list: ping every server on it.
    pub fn on_server_list(&mut self, nonce: u32, servers: &[SocketAddr], socket: &mut NetSocket) {
        if nonce != self.list_nonce || nonce == 0 {
            return;
        }
        for &addr in servers.iter().take(512) {
            self.nonce = random_u32();
            self.pending.insert(self.nonce, Instant::now());
            let _ = socket.send(addr, &ClientMsg::Query { nonce: self.nonce });
        }
    }

    /// Feed a server-info reply from the network.
    pub fn on_info(&mut self, from: SocketAddr, info: ServerInfo, settings: &Settings) {
        let Some(sent) = self.pending.get(&info.nonce) else { return }; // not an answer to us
        let ping_ms = sent.elapsed().as_secs_f32() * 1000.0;
        let official = info.official.as_ref().is_some_and(|p| {
            p.verify(&crate::shared::official::trusted_keys(), info.nonce, &info.name, crate::server::anticheat::now_unix())
        });
        let lan = !settings.recent.iter().any(|r| resolve(r) == Some(from));
        // The same server can answer on several addresses (loopback + LAN); keep one.
        let same = |s: &BrowserEntry| s.addr == from || (s.addr.port() == from.port() && s.info.name == info.name && s.info.map == info.map);
        match self.servers.iter_mut().find(|s| same(s)) {
            Some(e) => {
                e.info = info;
                e.ping_ms = ping_ms;
                e.official = official;
            }
            None => self.servers.push(BrowserEntry { addr: from, info, ping_ms, lan, official }),
        }
        // Official servers first, then by ping.
        self.servers.sort_by(|a, b| b.official.cmp(&a.official).then(a.ping_ms.total_cmp(&b.ping_ms)));
    }

    pub fn update(&mut self, dt: f32, socket: &mut NetSocket, settings: &Settings) {
        self.eggs.update(dt);
        if self.screen == Screen::Join {
            self.query_timer -= dt;
            if self.query_timer <= 0.0 {
                self.query_timer = 3.0;
                self.refresh(socket, settings);
            }
        }
    }

    pub fn draw(&mut self, g: &mut Gui, settings: &mut Settings) -> MenuAction {
        let s = g.s;
        let size = g.size();
        let (w, h) = (size.x, size.y);
        g.ui.rect(0.0, 0.0, w, h, [0.0, 0.0, 0.0, 0.35]);
        self.eggs.draw_snow(g.ui, s);
        let title = self.eggs.season.title;
        let title_w = rust_engine::ui::Ui::text_width(title, 54.0 * s);
        if g.clicked && g.mouse.x >= 40.0 * s && g.mouse.x <= 40.0 * s + title_w && g.mouse.y >= 34.0 * s && g.mouse.y <= 34.0 * s + 56.0 * s {
            self.eggs.title_clicks += 1;
        }
        g.label(40.0 * s, 34.0 * s, 54.0, self.eggs.title_color(ACCENT), title);
        let tagline = self.eggs.poke_message().or(self.eggs.season.tagline).unwrap_or("movement shooter  -  bhop / surf / trickshots");
        g.label(44.0 * s, 98.0 * s, 12.0, DIM, tagline);
        if let Some(msg) = self.message.clone() {
            let tw = rust_engine::ui::Ui::text_width(&msg, 13.0 * s);
            g.ui.rect(w * 0.5 - tw * 0.5 - 16.0 * s, h - 60.0 * s, tw + 32.0 * s, 34.0 * s, [0.5, 0.1, 0.08, 0.9]);
            g.label_centered(w * 0.5, h - 50.0 * s, 13.0, TEXT, &msg);
        }
        match self.screen {
            Screen::Main => self.main(g, settings),
            Screen::Host => self.host(g, settings),
            Screen::Join => self.join(g, settings),
            Screen::Settings => self.settings(g, settings),
        }
    }

    fn main(&mut self, g: &mut Gui, settings: &mut Settings) -> MenuAction {
        let s = g.s;
        let (x, mut y, bw, bh) = (44.0 * s, 170.0 * s, 300.0 * s, 46.0 * s);
        g.label(x, y, 12.0, DIM, "PLAYER NAME");
        y += 20.0 * s;
        let before = settings.name.clone();
        g.field(ID_NAME, &mut self.focus, x, y, bw, 36.0 * s, &mut settings.name, "name", false, 16);
        if settings.name != before {
            settings.save();
        }
        y += 60.0 * s;
        let mut action = MenuAction::None;
        if g.button(x, y, bw, bh, "HOST GAME") {
            self.screen = Screen::Host;
        }
        y += bh + 12.0 * s;
        if g.button(x, y, bw, bh, "FIND SERVERS") {
            self.screen = Screen::Join;
            self.query_timer = 0.0;
        }
        y += bh + 12.0 * s;
        if g.button(x, y, bw, bh, "SETTINGS") {
            self.screen = Screen::Settings;
        }
        y += bh + 12.0 * s;
        if g.button(x, y, bw, bh, "QUIT") {
            action = MenuAction::Quit;
        }
        action
    }

    fn back(&mut self, g: &mut Gui) {
        let s = g.s;
        let h = g.size().y;
        if g.button(44.0 * s, h - 110.0 * s, 140.0 * s, 40.0 * s, "BACK") {
            self.screen = Screen::Main;
            self.focus = 0;
        }
    }

    fn host(&mut self, g: &mut Gui, settings: &mut Settings) -> MenuAction {
        let s = g.s;
        let (x, y0, pw) = (44.0 * s, 150.0 * s, 520.0 * s);
        g.panel(x - 16.0 * s, y0 - 16.0 * s, pw + 32.0 * s, 558.0 * s);
        let mut y = y0;
        g.label(x, y, 18.0, TEXT, "HOST GAME");
        y += 40.0 * s;
        g.label(x, y + 8.0 * s, 13.0, DIM, "MODE");
        let mut bx = x + 120.0 * s;
        for (m, label) in GameMode::ALL.into_iter().zip(["DEATHMATCH", "TEAM DM", "ROUNDS"]) {
            let bw = 124.0 * s;
            if g.button_sel(bx, y, bw, 30.0 * s, label, settings.host_mode == m) {
                settings.host_mode = m;
                settings.save();
            }
            bx += bw + 8.0 * s;
        }
        y += 48.0 * s;
        // Mods: none, one folder from mods/, or all of them.
        let mut mods = vec!["none".to_string()];
        mods.extend(mod_folders());
        if mods.len() > 2 {
            mods.push("all".into());
        }
        let cur = mods.iter().position(|m| *m == settings.host_mods).unwrap_or(0);
        let d = g.stepper(x, y, pw, "MODS", &mods[cur].to_ascii_uppercase());
        if d != 0 {
            settings.host_mods = mods[(cur as i32 + d).rem_euclid(mods.len() as i32) as usize].clone();
        }
        y += 44.0 * s;
        // Map: each built-in map, the chosen mods' maps, or all built-ins in rotation.
        let mut choices: Vec<String> = crate::shared::map::BUILTIN_MAPS.iter().map(|(n, _)| n.to_string()).collect();
        choices.extend(mod_maps(&settings.host_mods));
        choices.push("rotation".into());
        let cur = choices.iter().position(|c| *c == settings.host_map).unwrap_or(0);
        let d = g.stepper(x, y, pw, "MAP", &choices[cur].to_ascii_uppercase());
        if d != 0 {
            let n = choices.len() as i32;
            settings.host_map = choices[(cur as i32 + d).rem_euclid(n) as usize].clone();
        }
        y += 44.0 * s;
        match g.stepper(x, y, pw, "BOTS", &format!("{}", settings.host_bots)) {
            -1 => settings.host_bots = settings.host_bots.saturating_sub(1),
            1 => settings.host_bots = (settings.host_bots + 1).min(15),
            _ => {}
        }
        y += 44.0 * s;
        let d = g.stepper(x, y, pw, "BOT SKILL", &format!("{:.0}%", settings.host_skill * 100.0));
        settings.host_skill = (settings.host_skill + d as f32 * 0.1).clamp(0.0, 1.0);
        y += 50.0 * s;
        g.label(x, y, 12.0, DIM, "SERVER NAME (shown in server browsers)");
        y += 20.0 * s;
        g.field(ID_HOST_NAME, &mut self.focus, x, y, pw, 34.0 * s, &mut settings.host_name, "My STRAFE server", false, 32);
        y += 50.0 * s;
        g.label(x, y, 12.0, DIM, "PASSWORD (optional)");
        y += 20.0 * s;
        g.field(ID_HOST_PASSWORD, &mut self.focus, x, y, pw, 34.0 * s, &mut settings.host_password, "none", true, 24);
        y += 56.0 * s;
        g.label(x, y, 11.0, DIM, &format!("Others join with your IP on UDP port {DEFAULT_PORT}."));
        y += 30.0 * s;
        let mut action = MenuAction::None;
        if g.button(x, y, 220.0 * s, 46.0 * s, "START") {
            settings.save();
            action = MenuAction::Host;
        }
        self.back(g);
        action
    }

    fn join(&mut self, g: &mut Gui, settings: &mut Settings) -> MenuAction {
        let s = g.s;
        let size = g.size();
        let (x, y0) = (44.0 * s, 150.0 * s);
        let pw = (size.x - 88.0 * s).min(900.0 * s);
        let list_h = size.y - y0 - 260.0 * s;
        g.panel(x - 16.0 * s, y0 - 16.0 * s, pw + 32.0 * s, list_h + 150.0 * s);
        let mut action = MenuAction::None;
        g.label(x, y0, 18.0, TEXT, "SERVERS");
        if g.button(x + pw - 130.0 * s, y0 - 4.0 * s, 130.0 * s, 30.0 * s, "REFRESH") {
            self.query_timer = 0.0;
        }
        let mut y = y0 + 40.0 * s;
        let cols = [x, x + pw * 0.45, x + pw * 0.62, x + pw * 0.8, x + pw * 0.92];
        for (cx, t) in cols.iter().zip(["NAME", "MAP", "MODE", "PLAYERS", "PING"]) {
            g.label(*cx, y, 11.0, DIM, t);
        }
        y += 22.0 * s;
        let row_h = 30.0 * s;
        if self.servers.is_empty() {
            g.label(x, y + 6.0 * s, 13.0, DIM, "Searching your network...  (or type an address below)");
        }
        let mut clicked = None;
        for (i, e) in self.servers.iter().enumerate() {
            if y + row_h > y0 + 40.0 * s + list_h {
                break;
            }
            let hover = g.mouse.x >= x && g.mouse.x <= x + pw && g.mouse.y >= y && g.mouse.y < y + row_h;
            g.ui.rect(x - 6.0 * s, y, pw + 12.0 * s, row_h - 3.0 * s, if hover { [1.0, 1.0, 1.0, 0.1] } else { [1.0, 1.0, 1.0, 0.03] });
            let ok = e.info.version == PROTOCOL_VERSION;
            let color = if ok { TEXT } else { DIM };
            let lock = if e.info.password { " [PW]" } else { "" };
            let tag = if e.lan { "" } else { " *" };
            let modded = if e.info.mods.is_empty() { "" } else { " [MODS]" };
            let ty = y + 8.0 * s;
            if e.official {
                // Gold badge for verified official servers.
                g.ui.rect(x - 6.0 * s, y, 4.0 * s, row_h - 3.0 * s, [1.0, 0.75, 0.2, 1.0]);
                g.label(cols[0], ty, 12.0, [1.0, 0.8, 0.3, 1.0], &format!("[OFFICIAL] {}{lock}", e.info.name));
            } else {
                g.label(cols[0], ty, 12.0, color, &format!("{}{lock}{modded}{tag}", e.info.name));
            }
            g.label(cols[1], ty, 12.0, color, &e.info.map);
            g.label(cols[2], ty, 12.0, color, e.info.mode.short());
            g.label(cols[3], ty, 12.0, color, &format!("{}/{} +{}b", e.info.players, e.info.max_players, e.info.bots));
            g.label(cols[4], ty, 12.0, color, &if ok { format!("{:.0}", e.ping_ms) } else { "OLD".into() });
            if hover && g.clicked && ok {
                clicked = Some(i);
            }
            y += row_h;
        }
        if let Some(i) = clicked {
            let e = &self.servers[i];
            if e.info.password && self.password.is_empty() {
                self.message = Some("This server needs a password - type it below, then click it again".into());
                self.focus = ID_PASSWORD;
            } else {
                action = MenuAction::Connect { addr: e.addr, password: self.password.clone() };
            }
        }

        let y = y0 + 60.0 * s + list_h;
        g.label(x, y, 12.0, DIM, "DIRECT CONNECT  (ip or host[:port])");
        let fy = y + 20.0 * s;
        g.field(ID_IP, &mut self.focus, x, fy, pw * 0.45, 34.0 * s, &mut self.ip, "e.g. 192.168.1.20", false, 64);
        g.field(ID_PASSWORD, &mut self.focus, x + pw * 0.47, fy, pw * 0.28, 34.0 * s, &mut self.password, "password (if any)", true, 24);
        let go = g.button(x + pw * 0.77, fy, pw * 0.23, 34.0 * s, "CONNECT") || (g.enter && self.focus == ID_IP);
        if go {
            match resolve(&self.ip) {
                Some(addr) => action = MenuAction::Connect { addr, password: self.password.clone() },
                None => self.message = Some(format!("Can't find server `{}`", self.ip.trim())),
            }
        }
        if !settings.recent.is_empty() {
            g.label(x, fy + 46.0 * s, 10.0, DIM, "* = from your recent servers");
        }
        self.back(g);
        action
    }

    fn settings(&mut self, g: &mut Gui, settings: &mut Settings) -> MenuAction {
        let s = g.s;
        let (x, y0, pw) = (44.0 * s, 150.0 * s, 520.0 * s);
        g.panel(x - 16.0 * s, y0 - 16.0 * s, pw + 32.0 * s, 356.0 * s);
        g.label(x, y0, 18.0, TEXT, "SETTINGS");
        if settings_steppers(g, x, y0 + 44.0 * s, pw, settings) {
            settings.save();
        }
        self.back(g);
        MenuAction::None
    }
}

/// Mod folders under `mods/`.
pub fn mod_folders() -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(crate::shared::paths::data_dir("mods")) else { return Vec::new() };
    let mut v: Vec<String> = entries.filter_map(|e| e.ok()).filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().to_string()).collect();
    v.sort();
    v
}

/// Map names from the chosen mods ("none", a folder, or "all").
pub fn mod_maps(mods: &str) -> Vec<String> {
    let folders = match mods {
        "none" | "" => return Vec::new(),
        "all" => mod_folders(),
        one => vec![one.to_string()],
    };
    let mut maps = Vec::new();
    for f in folders {
        if let Ok(entries) = std::fs::read_dir(std::path::Path::new(&crate::shared::paths::data_dir("mods")).join(&f).join("maps")) {
            for e in entries.filter_map(|e| e.ok()) {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "map") {
                    maps.push(p.file_stem().unwrap().to_string_lossy().to_ascii_lowercase());
                }
            }
        }
    }
    maps.sort();
    maps
}

/// Settings rows (264 px tall at scale 1). Returns true if anything changed.
pub fn settings_steppers(g: &mut Gui, x: f32, y: f32, w: f32, settings: &mut Settings) -> bool {
    let s = g.s;
    let mut changed = false;
    let d = g.stepper(x, y, w, "SENSITIVITY", &format!("{:.2}", settings.sensitivity));
    if d != 0 {
        settings.sensitivity = (settings.sensitivity + d as f32 * 0.1).clamp(0.1, 10.0);
        changed = true;
    }
    let d = g.stepper(x, y + 44.0 * s, w, "FIELD OF VIEW", &format!("{:.0}", settings.fov));
    if d != 0 {
        settings.fov = (settings.fov + d as f32 * 2.0).clamp(50.0, 110.0);
        changed = true;
    }
    let d = g.stepper(x, y + 88.0 * s, w, "VOLUME", &format!("{:.0}%", settings.volume * 100.0));
    if d != 0 {
        settings.volume = (settings.volume + d as f32 * 0.1).clamp(0.0, 1.0);
        changed = true;
    }
    let d = g.stepper(x, y + 132.0 * s, w, "MUSIC", &format!("{:.0}%", settings.music * 100.0));
    if d != 0 {
        settings.music = (settings.music + d as f32 * 0.1).clamp(0.0, 1.0);
        changed = true;
    }
    let d = g.stepper(x, y + 176.0 * s, w, "SCREEN SHAKE", &format!("{:.0}%", settings.shake * 100.0));
    if d != 0 {
        settings.shake = (settings.shake + d as f32 * 0.25).clamp(0.0, 1.0);
        changed = true;
    }
    let d = g.stepper(x, y + 220.0 * s, w, "PIXEL SIZE", &format!("{}x", settings.pixel_size));
    if d != 0 {
        settings.pixel_size = (settings.pixel_size as i32 + d).clamp(1, 3) as u32;
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    #[test]
    fn lan_broadcasts_include_the_subnet() {
        let v = super::lan_broadcasts();
        assert_eq!(v[0], std::net::Ipv4Addr::BROADCAST);
        if let Some(ip) = super::local_ipv4().filter(|ip| ip.is_private()) {
            let [a, b, c, _] = ip.octets();
            assert_eq!(v[1], std::net::Ipv4Addr::new(a, b, c, 255));
        }
    }
}
