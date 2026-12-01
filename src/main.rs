//! STRAFE: a fast multiplayer FPS with Source-style movement.
//!
//! ```text
//! strafe                          host a game (others can join) with bots, and play
//! strafe --connect HOST[:PORT]    join someone's game
//! strafe --server                 dedicated server, no window
//! ```

mod client;
mod server;
mod shared;

use client::{ClientConfig, ClientGame};
use rust_engine::net::NetSim;
use server::{Server, ServerConfig};
use shared::DEFAULT_PORT;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

const HELP: &str = "\
STRAFE - fast multiplayer FPS

USAGE:
    strafe [OPTIONS]                      host a game with bots and play
    strafe --connect HOST[:PORT]          join a game
    strafe --server [OPTIONS]             run a dedicated server

SERVER OPTIONS (host / --server):
    --port N            UDP port (default 27015)
    --bots N            number of bots (default 5 when hosting, 0 dedicated)
    --bot-skill F       0.0 - 1.0 (default 0.4)
    --map FILE          custom map file
    --airaccel F        air acceleration (default 100; CS:GO is 12)
    --no-autobhop       require timing jumps instead of holding space
    --time SECONDS      match length (default 600)

CLIENT OPTIONS:
    --name NAME         player name
    --sens F            sensitivity, CS:GO scale (default 2.0)
    --fov DEG           vertical field of view (default 74 = CS:GO's 90 at 4:3)
    --volume F          0.0 - 1.0 (default 0.7)
    --fullscreen
    --res WxH           window size (default 1600x900)
    --lag MS            simulate network latency (testing)
    --loss PCT          simulate packet loss percent (testing)
";

struct Args {
    connect: Option<String>,
    dedicated: bool,
    port: u16,
    bots: Option<usize>,
    bot_skill: f32,
    map: Option<String>,
    airaccel: Option<f32>,
    autobhop: bool,
    time: f32,
    name: String,
    sens: f32,
    fov: f32,
    volume: f32,
    fullscreen: bool,
    res: (u32, u32),
    lag: f32,
    loss: f32,
}

fn parse_args() -> anyhow::Result<Args> {
    let mut a = Args {
        connect: None,
        dedicated: false,
        port: DEFAULT_PORT,
        bots: None,
        bot_skill: 0.4,
        map: None,
        airaccel: None,
        autobhop: true,
        time: 600.0,
        name: std::env::var("USER").unwrap_or_else(|_| "player".into()),
        sens: 2.0,
        fov: 74.0,
        volume: 0.7,
        fullscreen: false,
        res: (1600, 900),
        lag: 0.0,
        loss: 0.0,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut val = || it.next().ok_or_else(|| anyhow::anyhow!("{arg} needs a value"));
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                std::process::exit(0);
            }
            "--connect" | "-c" => a.connect = Some(val()?),
            "--server" => a.dedicated = true,
            "--port" => a.port = val()?.parse()?,
            "--bots" => a.bots = Some(val()?.parse()?),
            "--bot-skill" => a.bot_skill = val()?.parse()?,
            "--map" => a.map = Some(val()?),
            "--airaccel" => a.airaccel = Some(val()?.parse()?),
            "--no-autobhop" => a.autobhop = false,
            "--time" => a.time = val()?.parse()?,
            "--name" => a.name = val()?,
            "--sens" => a.sens = val()?.parse()?,
            "--fov" => a.fov = val()?.parse()?,
            "--volume" => a.volume = val()?.parse()?,
            "--fullscreen" => a.fullscreen = true,
            "--res" => {
                let v = val()?;
                let (w, h) = v.split_once('x').ok_or_else(|| anyhow::anyhow!("--res expects WxH"))?;
                a.res = (w.parse()?, h.parse()?);
            }
            "--lag" => a.lag = val()?.parse()?,
            "--loss" => a.loss = val()?.parse()?,
            other => anyhow::bail!("unknown option {other} (try --help)"),
        }
    }
    Ok(a)
}

fn server_config(a: &Args, default_bots: usize) -> anyhow::Result<ServerConfig> {
    let mut cfg = ServerConfig {
        port: a.port,
        bots: a.bots.unwrap_or(default_bots),
        bot_skill: a.bot_skill,
        match_time: a.time,
        ..Default::default()
    };
    if let Some(path) = &a.map {
        cfg.map_source = std::fs::read_to_string(path).map_err(|e| anyhow::anyhow!("can't read map {path}: {e}"))?;
    }
    if let Some(aa) = a.airaccel {
        cfg.move_cfg.air_accelerate = aa;
    }
    cfg.move_cfg.auto_bhop = a.autobhop;
    Ok(cfg)
}

fn resolve(host: &str) -> anyhow::Result<SocketAddr> {
    let with_port = if host.contains(':') { host.to_string() } else { format!("{host}:{DEFAULT_PORT}") };
    with_port.to_socket_addrs()?.next().ok_or_else(|| anyhow::anyhow!("can't resolve {host}"))
}

fn main() -> anyhow::Result<()> {
    let args = parse_args()?;
    env_logger_init(args.dedicated);

    if args.dedicated {
        let server = Server::new(server_config(&args, 0)?, true)?;
        println!(
            "STRAFE dedicated server on UDP port {} | map \"{}\" | {} bots",
            args.port,
            server.map.name,
            server.cfg.bots
        );
        server.run(Arc::new(AtomicBool::new(false)));
        return Ok(());
    }

    let server_addr = match &args.connect {
        Some(host) => resolve(host)?,
        None => {
            // Listen server: host in a background thread, then join it.
            let server = Server::new(server_config(&args, 5)?, true)
                .map_err(|e| anyhow::anyhow!("can't host on port {}: {e}", args.port))?;
            println!("Hosting on UDP port {} - friends can join with: strafe --connect <your-ip>", args.port);
            let stop = Arc::new(AtomicBool::new(false));
            std::thread::spawn(move || server.run(stop));
            SocketAddr::from(([127, 0, 0, 1], args.port))
        }
    };

    let client = ClientGame::new(ClientConfig {
        server: server_addr,
        name: args.name.clone(),
        sensitivity: args.sens,
        fov: args.fov,
        volume: args.volume,
        sim: NetSim { latency_ms: args.lag, jitter_ms: args.lag * 0.1, loss: args.loss / 100.0 },
    })?;
    let config = rust_engine::EngineConfig {
        title: "STRAFE".into(),
        width: args.res.0,
        height: args.res.1,
        vsync: false,
        show_stats: false,
        fullscreen: args.fullscreen,
    };
    rust_engine::run(config, client)
}

fn env_logger_init(verbose: bool) {
    let level = if verbose { "info" } else { "warn" };
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(level)).try_init();
}
