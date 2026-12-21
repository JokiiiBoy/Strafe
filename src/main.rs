//! STRAFE: a fast multiplayer FPS with Source-style movement.

// On Windows the game is a window app (no console popping up behind it);
// `windows_console` gives the server and tools a console when they need one.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod client;
mod launcher;
mod server;
mod shared;

use client::{ClientGame, Settings, Startup};
use rust_engine::net::NetSim;
use server::{Server, ServerConfig};
use shared::DEFAULT_PORT;
use std::io::BufRead;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

const HELP: &str = "\
STRAFE - fast multiplayer FPS

USAGE:
    strafe                                open the main menu
    strafe --host [OPTIONS]               host a game and play (skips the menu)
    strafe --connect HOST[:PORT]          join a server (skips the menu)
    strafe --server [OPTIONS]             run a dedicated server (no window)
    strafe --showcase                     model viewer: characters and animations
    strafe --launcher                     update to the newest release, then play
    strafe --demo FILE                    watch a recorded demo (servers record with `demos`)

OFFICIAL SERVERS (see OFFICIAL.md):
    strafe --master [--port N]            run a master server (internet server list, UDP 27950)
    strafe keygen FILE                    make a key (master key or server key)
    strafe sign-server --master FILE --server-key FILE --name NAME [--days N] [--out FILE]
                                          issue an official server certificate

SERVER OPTIONS (--host / --server):
    --config FILE       load settings from a server.cfg file (see deploy/server.cfg)
    --hostname NAME     name shown in server browsers
    --port N            UDP port (default 27015)
    --password PW       require a password to join
    --maxplayers N      (default 16)
    --mode MODE         ffa | tdm | rounds (default ffa)
    --bots N            number of bots (default 5 when hosting, 0 dedicated)
    --bot-skill F       0.0 - 1.0 (default 0.4)
    --map NAME|FILE     built-in map (arena, foundry, skyway, rampage,
                        overdrive) or a .map file
    --maps LIST         map rotation, e.g. arena,foundry
    --mods LIST         mods to run from mods/ (comma-separated, or all)
    --airaccel F        air acceleration (default 100; CS:GO is 12)
    --no-autobhop       require timing jumps instead of holding space
    --time SECONDS      match length for ffa/tdm (default 600)

CLIENT OPTIONS:
    --name NAME         player name
    --sens F            sensitivity, CS:GO scale
    --fov DEG           vertical field of view (74 = CS:GO's 90 at 4:3)
    --volume F          0.0 - 1.0
    --fullscreen
    --res WxH           window size (default 1600x900)
    --lag MS            simulate network latency (testing)
    --loss PCT          simulate packet loss percent (testing)

The dedicated server reads admin commands from its console: type `help`.
";

#[derive(Default)]
struct Args {
    connect: Option<String>,
    password: String,
    host: bool,
    showcase: bool,
    demo: Option<String>,
    dedicated: bool,
    server_settings: Vec<(String, String)>,
    bots: Option<usize>,
    name: Option<String>,
    sens: Option<f32>,
    fov: Option<f32>,
    volume: Option<f32>,
    fullscreen: bool,
    res: Option<(u32, u32)>,
    lag: f32,
    loss: f32,
}

fn parse_args() -> anyhow::Result<Args> {
    let mut a = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut val = || it.next().ok_or_else(|| anyhow::anyhow!("{arg} needs a value"));
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                std::process::exit(0);
            }
            "--connect" | "-c" => a.connect = Some(val()?),
            "--host" => a.host = true,
            "--showcase" => a.showcase = true,
            "--demo" => a.demo = Some(val()?),
            "--server" => a.dedicated = true,
            "--password" => {
                let v = val()?;
                a.password = v.clone();
                a.server_settings.push(("password".into(), v));
            }
            "--config" => a.server_settings.push(("@config".into(), val()?)),
            "--hostname" => a.server_settings.push(("hostname".into(), val()?)),
            "--port" => a.server_settings.push(("port".into(), val()?)),
            "--maxplayers" => a.server_settings.push(("maxplayers".into(), val()?)),
            "--mode" => a.server_settings.push(("mode".into(), val()?)),
            "--bots" => a.bots = Some(val()?.parse()?),
            "--bot-skill" => a.server_settings.push(("bot_skill".into(), val()?)),
            "--map" => a.server_settings.push(("map".into(), val()?)),
            "--maps" => a.server_settings.push(("maps".into(), val()?)),
            "--mods" => a.server_settings.push(("mods".into(), val()?)),
            "--airaccel" => a.server_settings.push(("airaccel".into(), val()?)),
            "--no-autobhop" => a.server_settings.push(("autobhop".into(), "0".into())),
            "--time" => a.server_settings.push(("timelimit".into(), val()?)),
            "--name" => a.name = Some(val()?),
            "--sens" => a.sens = Some(val()?.parse()?),
            "--fov" => a.fov = Some(val()?.parse()?),
            "--volume" => a.volume = Some(val()?.parse()?),
            "--fullscreen" => a.fullscreen = true,
            "--res" => {
                let v = val()?;
                let (w, h) = v.split_once('x').ok_or_else(|| anyhow::anyhow!("--res expects WxH"))?;
                a.res = Some((w.parse()?, h.parse()?));
            }
            "--lag" => a.lag = val()?.parse()?,
            "--loss" => a.loss = val()?.parse()?,
            other => anyhow::bail!("unknown option {other} (try --help)"),
        }
    }
    Ok(a)
}

fn server_config(a: &Args, default_bots: usize, settings: Option<&Settings>) -> anyhow::Result<ServerConfig> {
    let mut cfg = ServerConfig { bots: default_bots, ..Default::default() };
    if let Some(st) = settings {
        cfg.name = st.host_name.clone();
        cfg.mode = st.host_mode;
        cfg.bots = st.host_bots;
        cfg.bot_skill = st.host_skill;
        cfg.password = st.host_password.clone();
    }
    // Config file first, then individual flags override it.
    for (_, path) in a.server_settings.iter().filter(|(k, _)| k == "@config") {
        cfg.load_file(path)?;
    }
    for (k, v) in a.server_settings.iter().filter(|(k, _)| k != "@config") {
        cfg.set(k, v).map_err(|e| anyhow::anyhow!(e))?;
    }
    if let Some(b) = a.bots {
        cfg.bots = b;
    }
    Ok(cfg)
}

fn resolve(host: &str) -> anyhow::Result<SocketAddr> {
    let with_port = if host.contains(':') { host.to_string() } else { format!("{host}:{DEFAULT_PORT}") };
    with_port.to_socket_addrs()?.find(|a| a.is_ipv4()).ok_or_else(|| anyhow::anyhow!("can't resolve {host}"))
}

fn run_dedicated(args: &Args) -> anyhow::Result<()> {
    let cfg = server_config(args, 0, None)?;
    let server = Server::new(cfg, true)?;
    println!(
        "STRAFE dedicated server \"{}\" on UDP port {} | {} | map \"{}\" | {} bots{}",
        server.cfg.name,
        server.cfg.port,
        server.cfg.mode.title(),
        server.map.name,
        server.cfg.bots,
        if server.cfg.password.is_empty() { "" } else { " | password protected" }
    );
    println!("Type `help` for admin commands.");
    // Admin console on stdin.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    server.run(Arc::new(AtomicBool::new(false)), Some(rx));
    Ok(())
}

/// `strafe keygen` / `strafe sign-server`: official server keys and certificates.
fn run_tool(argv: &[String]) -> anyhow::Result<bool> {
    use shared::official as off;
    match argv.first().map(String::as_str) {
        Some("keygen") => {
            let path = argv.get(1).ok_or_else(|| anyhow::anyhow!("usage: strafe keygen FILE"))?;
            let key = off::generate_key()?;
            off::save_key(path, &key)?;
            println!("wrote secret key to {path} (keep it private)");
            println!("public key: {}", off::to_hex(key.verifying_key().as_bytes()));
            Ok(true)
        }
        Some("sign-server") => {
            let mut opts = std::collections::HashMap::new();
            let mut it = argv[1..].iter();
            while let Some(k) = it.next() {
                let v = it.next().ok_or_else(|| anyhow::anyhow!("{k} needs a value"))?;
                opts.insert(k.trim_start_matches('-').to_string(), v.clone());
            }
            let need = |k: &str| opts.get(k).cloned().ok_or_else(|| anyhow::anyhow!("missing --{k}"));
            let master = off::load_key(&need("master")?)?;
            let server = off::load_key(&need("server-key")?)?;
            let name = need("name")?;
            anyhow::ensure!(!name.is_empty() && name.len() <= 40, "--name must be 1-40 characters (it's the server's name in browsers)");
            let days: u64 = opts.get("days").map_or(Ok(365), |d| d.parse())?;
            let expires = server::anticheat::now_unix() + days * 86_400;
            let cert = off::Certificate::issue(&master, server.verifying_key().to_bytes(), &name, expires);
            let out = opts.get("out").cloned().unwrap_or_else(|| "server.cert".into());
            std::fs::write(&out, cert.to_text())?;
            println!("wrote {out}: \"{name}\", valid for {days} days");
            println!("clients must trust master key {}", off::to_hex(master.verifying_key().as_bytes()));
            Ok(true)
        }
        Some("--master") | Some("master") => {
            let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).try_init();
            let port = match argv.iter().position(|a| a == "--port") {
                Some(i) => argv.get(i + 1).ok_or_else(|| anyhow::anyhow!("--port needs a value"))?.parse()?,
                None => server::master::DEFAULT_MASTER_PORT,
            };
            let master = server::master::Master::bind(port)?;
            println!("STRAFE master server on UDP port {port}");
            master.run(Arc::new(AtomicBool::new(false)));
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// Windows: print to the console we were started from (cmd, PowerShell), and
/// open a console window for the dedicated or master server when started from
/// Explorer or a shortcut, so the admin console works. Returns whether
/// output reaches a terminal or file.
#[cfg(windows)]
fn windows_console(argv: &[String]) -> bool {
    use windows_sys::Win32::Storage::FileSystem::{GetFileType, FILE_TYPE_UNKNOWN};
    use windows_sys::Win32::System::Console::{AllocConsole, AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE};
    let needs_console = argv.iter().any(|a| matches!(a.as_str(), "--server" | "--master" | "master" | "keygen" | "sign-server" | "-h" | "--help"));
    // SAFETY: plain Win32 calls; the handle is only inspected.
    unsafe {
        // Output already goes somewhere (a pipe, a file, a service log): keep it.
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        if !out.is_null() && out != -1isize as _ && GetFileType(out) != FILE_TYPE_UNKNOWN {
            return true;
        }
        AttachConsole(ATTACH_PARENT_PROCESS) != 0 || (needs_console && AllocConsole() != 0)
    }
}

fn main() -> anyhow::Result<()> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(windows)]
    let has_console = windows_console(&argv);
    let result = run(argv);
    // A window app has nowhere to print errors (no GPU driver, port in use...),
    // so show them in a message box.
    #[cfg(windows)]
    if let (Err(e), false) = (&result, has_console) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (text, title) = (wide(&format!("{e:#}")), wide("STRAFE"));
        // SAFETY: both strings are NUL-terminated and outlive the call.
        unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR) };
    }
    result
}

fn run(argv: Vec<String>) -> anyhow::Result<()> {
    if argv.iter().any(|a| a == "--launcher") {
        return launcher::run(&argv);
    }
    if run_tool(&argv)? {
        return Ok(());
    }
    let args = parse_args()?;
    let level = if args.dedicated { "info" } else { "warn" };
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(level)).try_init();

    if args.dedicated {
        return run_dedicated(&args);
    }

    let mut settings = Settings::load();
    if let Some(n) = &args.name {
        settings.name = n.clone();
    }
    if let Some(v) = args.sens {
        settings.sensitivity = v;
    }
    if let Some(v) = args.fov {
        settings.fov = v;
    }
    if let Some(v) = args.volume {
        settings.volume = v;
    }

    let startup = if let Some(path) = &args.demo {
        Startup::Demo(path.clone())
    } else if args.showcase {
        Startup::Showcase
    } else if let Some(host) = &args.connect {
        Startup::Connect { addr: resolve(host)?, password: args.password.clone() }
    } else if args.host {
        let cfg = server_config(&args, 5, Some(&settings))?;
        settings.host_password = cfg.password.clone();
        println!("Hosting \"{}\" ({}) on UDP port {}", cfg.name, cfg.mode.title(), cfg.port);
        Startup::Host(Box::new(cfg))
    } else {
        Startup::Menu
    };

    let sim = NetSim { latency_ms: args.lag, jitter_ms: args.lag * 0.1, loss: args.loss / 100.0 };
    let client = ClientGame::new(settings, startup, sim)?;
    let (width, height) = args.res.unwrap_or((1600, 900));
    let config = rust_engine::EngineConfig {
        title: "STRAFE".into(),
        width,
        height,
        vsync: false,
        show_stats: false,
        fullscreen: args.fullscreen,
        // Old-school rendering: crisp edges, pixel-art textures, blocky shadows.
        renderer: rust_engine::renderer::RendererConfig {
            msaa: false,
            pixel_art_textures: true,
            shadow_map_size: 1024,
            texture_size: 64,
            max_textures: 64,
        },
    };
    rust_engine::run(config, client)
}
