# STRAFE

A fast multiplayer FPS with **Source-engine movement** (bhop, air strafing, surf, crouch-jumps) and **CS-style gunplay**, built for trickshots. It runs on [`rust_engine`](../../README.md).

![Gameplay](docs/gameplay.png)

## Quick start (Linux)

```bash
# one-time: system packages (Debian/Ubuntu names)
sudo apt install build-essential pkg-config libasound2-dev libxkbcommon-x11-0 mesa-vulkan-drivers

# clone and run
cargo run --release                         # host a game with 5 bots and play
cargo run --release -- --connect 192.168.1.20   # join a friend
cargo run --release -- --server --bots 4        # dedicated server (no window)
cargo run --release -- --help                   # all options
```

Hosting opens UDP port **27015**. Friends on your LAN join with `--connect <your-ip>`. Over the internet, forward UDP 27015 on your router or run a dedicated server on a VPS.

## Controls

| Key | Action |
|---|---|
| WASD | move |
| Space / **mouse wheel** | jump (hold Space to auto-bhop) |
| Ctrl / C | crouch (crouch in the air to reach higher ledges) |
| Shift | walk (silent footsteps) |
| Left mouse | shoot |
| Right mouse | scope (AWP: two zoom levels) |
| 1 / 2 / 3 / 4 | AK-47 / Deagle / Knife / AWP |
| Q | last weapon |
| R | reload |
| Tab | scoreboard |
| Esc | menu: sensitivity, volume, FOV |
| F11 / F10 | fullscreen / quit |

Sensitivity uses the CS:GO scale (`--sens 2.0` here feels like `sensitivity 2` in CS).

## Movement

Movement is a faithful port of the Quake/Source `pmove` model, in meters with CS:GO's values:

- **Air strafing**: in the air you can only add ~30 u/s along your wish direction, but turning lets you keep adding. Strafe left while turning left, then right while turning right, and you gain speed.
- **Bunny hopping**: friction isn't applied on the tick you land and jump, so chained jumps keep (and build) speed. Holding Space auto-hops; turn it off with `--no-autobhop` for a classic timing challenge.
- **Surfing**: slopes steeper than ~45° aren't ground. Strafe *into* a surf ramp and you slide along it at full speed. The map has a 54° surf ridge with a start platform.
- **Crouch-jumping** tucks your legs up mid-air (+0.46 m reach). **Stairs and small ledges** are stepped up automatically.
- The speedometer shows units/second and turns green when a hop gained speed and red when it lost speed.
- Air acceleration defaults to 100 (bhop-server feel). `--airaccel 12` gives stock CS:GO.

## Guns

| | Damage | Headshot | Notes |
|---|---|---|---|
| AK-47 | 36 | ×4 (one-tap) | 600 rpm, learnable spray pattern (pull down, then follow the wobble) |
| Deagle | 53 | ×4 | semi-auto, punishing while moving |
| AWP | 115 | ×4 | one-shot body. Unscoped shots are accurate enough for close noscopes. **Bullets go through players** (collaterals) |
| Knife | 55 | – | fastest movement speed |

Accuracy depends on movement: stand still, crouch, or counter-strafe for precise shots. Jump-shots are inaccurate unless you're good (or lucky). Recoil and spread are deterministic per shot, so the tracers you see locally match what the server hits.

## Trickshots and scoring

Free-for-all deathmatch, 10-minute matches, 2 s respawn with 1.5 s of spawn protection. A kill is worth 100 points, plus a bonus for every trick:

| Trick | How | Bonus |
|---|---|---|
| 360 | spin a full turn in the ~0.8 s before the kill | +250 |
| COLLATERAL | 2+ kills with one AWP bullet | +200 |
| NOSCOPE | AWP kill without scoping | +150 |
| AIRBORNE | you're in the air | +100 |
| SLICED | knife kill | +100 |
| QUICKSCOPE | AWP kill within 0.4 s of scoping | +75 |
| MIDAIR | your victim is in the air | +75 |
| SPEEDY | you're moving faster than 1.5× run speed | +75 |
| HEADSHOT / LONGSHOT (35 m+) | | +50 each |

Tricks stack. A **NOSCOPE + 360 + AIRBORNE + HEADSHOT** kill is worth 650. The scoreboard ranks by score, not kills.

## Netcode

- **Server-authoritative** at a 64 tick rate. The client sends inputs (with redundant copies to survive packet loss), never positions.
- **Client-side prediction**: your movement and weapons run locally with *the same code* the server runs, so input feels instant. When a snapshot arrives the client rewinds to the server's state and replays unacknowledged inputs. A test checks that prediction matches the server exactly over real UDP.
- **Entity interpolation**: other players are drawn 100 ms in the past, between two snapshots, so they move smoothly.
- **Lag compensation**: when you shoot, the server rewinds every player's hitbox to what *you* saw (up to 250 ms), so you hit what's on your screen.
- **Reliable events** (kills, hits, shots) are re-sent until acknowledged.
- The map is sent to clients when they join, so custom maps just work.

Test bad connections with `--lag 100 --loss 5`.

## Making maps

Maps are plain text built from convex brushes: boxes, ramps and surf ridges. See [`maps/arena.map`](maps/arena.map) and the format docs in [`src/shared/map.rs`](src/shared/map.rs):

```text
color 0.55 0.35 0.85
ridge 2 0 26   34 7 36  x        # 54 degree surf ramp
ramp  22 0 -2.5  28 2.5 2.5 -x   # launch ramp
spawn 8 0 24 -18
```

Run with `--map mymap.map`. Everything renders with a world-space grid so distances and speed read clearly.

## Code layout

```
src/
├── main.rs            command line: host / join / dedicated
├── shared/            deterministic code used by both client and server
│   ├── movement.rs    Source-style pmove (+ tests: bhop gain, surf, stairs, crouch-jump)
│   ├── weapons.rs     weapon table, spread, recoil patterns, reload/scope state machine
│   ├── player.rs      UserCmd, PlayerState, simulate(), hitboxes
│   ├── protocol.rs    network messages, trick flags
│   └── map.rs         map parser
├── server/
│   ├── mod.rs         authoritative simulation, lag-compensated hits, scoring, snapshots
│   └── bots.rs        bot AI
└── client/
    ├── mod.rs         input, prediction & reconciliation, interpolation, events
    ├── visuals.rs     map meshes, player models, first-person weapon, tracers/impacts
    ├── hud.rs         crosshair, scope, kill feed, scoreboard, speedometer, menu
    └── sounds.rs      synthesized sound effects
```

`cargo test` runs the movement, weapon, map, bot-match and networked-prediction tests.
