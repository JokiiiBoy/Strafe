//! Master server: the internet server list.
//!
//! Game servers send a heartbeat every minute (from their game port). Before
//! listing a server the master queries it back, so only real, reachable
//! STRAFE servers get listed (nobody can list someone else's address).
//! Clients ask the master for the list and then ping each server
//! themselves, which also checks official servers' signatures.
//!
//! Run one with `strafe --master` (UDP 27950 by default).

use crate::shared::protocol::{ClientMsg, ServerMsg};
use crate::shared::{PROTOCOL_ID, PROTOCOL_VERSION};
use rust_engine::net::NetSocket;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const DEFAULT_MASTER_PORT: u16 = 27950;
/// A server drops off the list this long after its last heartbeat.
const EXPIRE: Duration = Duration::from_secs(180);
/// Servers are queried again this often to make sure they're still real.
const REVERIFY: Duration = Duration::from_secs(600);
const MAX_PER_IP: usize = 16;
/// Addresses per list packet.
const PER_PACKET: usize = 150;

struct Listed {
    last_heartbeat: Instant,
    verified_at: Instant,
}

pub struct Master {
    socket: NetSocket,
    /// Second socket for querying servers back (it receives server replies).
    probe: NetSocket,
    listed: HashMap<SocketAddr, Listed>,
    /// Probes awaiting a reply: nonce -> (server address, sent).
    probes: HashMap<u32, (SocketAddr, Instant)>,
    /// List requests per IP this minute (simple flood protection).
    requests: HashMap<IpAddr, (u32, Instant)>,
    next_nonce: u32,
}

impl Master {
    pub fn bind(port: u16) -> anyhow::Result<Self> {
        Ok(Self {
            socket: NetSocket::bind(("0.0.0.0", port), PROTOCOL_ID)?,
            probe: NetSocket::bind("0.0.0.0:0", PROTOCOL_ID)?,
            listed: HashMap::new(),
            probes: HashMap::new(),
            requests: HashMap::new(),
            next_nonce: crate::shared::random_u32(),
        })
    }

    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.socket.local_addr().ok()
    }

    pub fn servers(&self) -> Vec<SocketAddr> {
        self.listed.keys().copied().collect()
    }

    /// Handle everything that arrived; call often.
    pub fn poll(&mut self) {
        let now = Instant::now();
        while let Some((from, msg)) = self.socket.recv::<ClientMsg>() {
            match msg {
                ClientMsg::Heartbeat { port } => {
                    let addr = SocketAddr::new(from.ip(), if port == 0 { from.port() } else { port });
                    match self.listed.get_mut(&addr) {
                        Some(l) if now.duration_since(l.verified_at) < REVERIFY => l.last_heartbeat = now,
                        _ => {
                            let per_ip = self.listed.keys().filter(|a| a.ip() == addr.ip()).count();
                            if per_ip < MAX_PER_IP || self.listed.contains_key(&addr) {
                                self.next_nonce = self.next_nonce.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                                self.probes.insert(self.next_nonce, (addr, now));
                                let _ = self.probe.send(addr, &ClientMsg::Query { nonce: self.next_nonce });
                            }
                        }
                    }
                }
                ClientMsg::ListServers { nonce } => {
                    let entry = self.requests.entry(from.ip()).or_insert((0, now));
                    if now.duration_since(entry.1) > Duration::from_secs(60) {
                        *entry = (0, now);
                    }
                    entry.0 += 1;
                    if entry.0 > 30 {
                        continue;
                    }
                    let all = self.servers();
                    let chunks: Vec<&[SocketAddr]> = if all.is_empty() { vec![&[]] } else { all.chunks(PER_PACKET).collect() };
                    for (k, chunk) in chunks.iter().enumerate() {
                        let msg = ServerMsg::ServerList { nonce, servers: chunk.to_vec(), more: k + 1 < chunks.len() };
                        let _ = self.socket.send(from, &msg);
                    }
                }
                _ => {}
            }
        }
        // Replies to our probes: the server is real and reachable.
        while let Some((from, msg)) = self.probe.recv::<ServerMsg>() {
            if let ServerMsg::Info(info) = msg {
                if let Some((addr, _)) = self.probes.remove(&info.nonce) {
                    if addr == from && info.version == PROTOCOL_VERSION {
                        if !self.listed.contains_key(&addr) {
                            log::info!("listed {addr} \"{}\"", info.name);
                        }
                        self.listed.insert(addr, Listed { last_heartbeat: now, verified_at: now });
                    }
                }
            }
        }
        self.probes.retain(|_, (_, t)| now.duration_since(*t) < Duration::from_secs(5));
        self.listed.retain(|addr, l| {
            let keep = now.duration_since(l.last_heartbeat) < EXPIRE;
            if !keep {
                log::info!("dropped {addr} (no heartbeat)");
            }
            keep
        });
        self.requests.retain(|_, (_, t)| now.duration_since(*t) < Duration::from_secs(120));
        self.socket.flush();
        self.probe.flush();
    }

    pub fn run(mut self, stop: Arc<AtomicBool>) {
        log::info!("master server on UDP {}", self.local_addr().map_or(0, |a| a.port()));
        while !stop.load(Ordering::Relaxed) {
            self.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
