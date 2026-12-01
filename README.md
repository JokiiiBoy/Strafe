# STRAFE

A fast multiplayer FPS with **Source-engine movement** (bhop, air strafing, surf, crouch-jumps), **CS-style gunplay** and **trickshot scoring**. Play deathmatch, team deathmatch or team elimination rounds against friends or bots, on your own servers.

Built on [Rust-Engine](https://github.com/JokiiiBoy/Rust-Engine), the open-source engine (MIT) that anyone can use for their own games. STRAFE itself is a separate, private project that pulls the engine in as a git dependency.

![Old-school look](docs/retro.png)

## Quick start (Linux)

```bash
# one-time: system packages (Debian/Ubuntu names)
sudo apt install build-essential pkg-config libasound2-dev libxkbcommon-x11-0 mesa-vulkan-drivers

git clone git@github.com:JokiiiBoy/Strafe.git && cd Strafe
cargo run --release
```

Cargo downloads Rust-Engine automatically from its public repository. The first build takes a few minutes.

The game opens to the **main menu**:

- **Host game**: pick a mode, number of bots and skill, a server name and an optional password. Friends on your network see it in their server browser. Others join with your IP.
- **Find servers**: lists servers on your LAN automatically, plus servers you've joined before, with ping. Or type an address under *Direct connect*.
- **Settings**: name, sensitivity (CS scale), FOV, volume. Saved to `~/.config/strafe/settings.cfg`.

![Main menu](docs/menu.png) ![Server browser](docs/browser.png)

Shortcuts that skip the menu:

```bash
cargo run --release -- --host --mode rounds --bots 7     # host and play
cargo run --release -- --connect 192.168.1.20            # join
cargo run --release -- --help                            # everything else
```

## Hosting your own server

Anyone can run a server. There are two ways:

**1. From the game.** Main menu → *Host game*. Your game runs the server, so it stops when you leave.

**2. A dedicated server.** No window, runs 24/7 on a home PC or a cheap VPS:

```bash
# build without audio (servers don't need ALSA or a GPU)
cargo build --release --no-default-features
./target/release/strafe --server --config deploy/server.cfg
```

Edit [`deploy/server.cfg`](deploy/server.cfg) to set the server name, password, max players, mode, map, bots, time and round limits, and movement settings. Any of them can also be passed as flags (`--hostname`, `--password`, `--mode`, `--maxplayers`, ...).

The dedicated server has an **admin console**. Type into the terminal:

| Command | |
|---|---|
| `status` | list players with team, score and ping |
| `say <message>` | message everyone |
| `kick <name or #id>` | |
| `bots <n>` | add or remove bots (bots also leave automatically to make room for players) |
| `mode ffa\|tdm\|rounds` | switch game mode live |
| `map <file>` / `map default` | change map live (clients download it automatically) |
| `restart` | restart the match |
| `password [pw]` | set or clear the password |
| `set <key> <value>` | change any server.cfg setting live (e.g. `set airaccel 12`, `set gravity 8`); players' movement updates instantly |
| `plugins` / `plugins reload` | list or reload Lua plugins |
| `quit` | |

**Plugins.** Drop Lua scripts into `plugins/` to add chat commands, game modes and announcements. Two come enabled (`welcome.lua` with `!help !stats !time !top`, and killing-spree banners); `plugins/examples/` has low gravity, instagib and vampire mods to copy in. Plugins run sandboxed (no file or OS access). The whole API is in [`plugins/README.md`](plugins/README.md):

```lua
strafe.on("chat", function(p, text)
    if text == "!rocket" then strafe.give_weapon(p.id, "rocket") return false end
end)
strafe.on("kill", function(killer, victim, weapon, tricks)
    if #tricks >= 3 then strafe.banner(killer.name .. " pulled off a " .. table.concat(tricks, " + ")) end
end)
```

**Run it as a service** (Linux with systemd): `./deploy/install-server.sh` builds it, installs to `/opt/strafe`, creates a `strafe-server` service that restarts on failure, and opens the port in ufw. Logs: `journalctl -u strafe-server -f`.

**Docker:** see [`deploy/Dockerfile`](deploy/Dockerfile) (build the binary first, then `docker run -p 27015:27015/udp ...`).

**Letting people join over the internet:** the server uses **UDP port 27015**.

- On a VPS: open that port in its firewall.
- At home: forward UDP 27015 on your router to the server PC, then give friends your public IP.
- LAN players see the server in *Find servers* automatically.

## Game modes

| Mode | Rules |
|---|---|
| **Deathmatch** (`ffa`) | everyone for themselves, respawn after 2 s, highest score when the timer runs out wins |
| **Team Deathmatch** (`tdm`) | Red vs Blue, respawning, first team to the frag limit (default 50) |
| **Team Rounds** (`rounds`) | Red vs Blue, no respawns within a round. 3 s freeze time at the start, then eliminate the other team. First to 8 round wins takes the match. Dead players spectate teammates |

In team modes friendly fire is off, teammates show nametags, and teams auto-balance. Press **M** (or use the Esc menu) to switch teams.

## Controls

| Key | Action |
|---|---|
| WASD | move |
| Space / **mouse wheel** | jump (hold Space to auto-bhop) |
| Ctrl / C | crouch (crouch in the air to reach higher ledges) |
| Shift | walk (silent footsteps) |
| Left mouse | shoot (spectating: next player) |
| F | inspect weapon |
| Right mouse | alt-fire: AWP scope, shock ball, recall translocator disc |
| 1 / 2 / 3 / 4 | AK-47 / Deagle / Knife / AWP |
| 5 / 6 / 7 / 8 | Rocket Launcher / Grenade Launcher / Shock Rifle / Lightning Gun |
| 9 or T | Translocator |
| Q | last weapon |
| R | reload |
| Tab | scoreboard |
| M | switch team |
| Y / U | chat / team chat |
| Esc | menu: resume, team, settings, disconnect |
| F11 | fullscreen |

## Old-school look

STRAFE looks like a mid-90s software-rendered shooter in the spirit of Quake: dark, brown and rusty, lit by torches and lava.

- **256-color palette.** Every frame snaps to a fixed palette of 16 color ramps (browns, rust, olive, grays, blood, lava, gold...). Light fades to black in visible bands, like an old colormap. The palette is our own, not copied from any game.
- **Chunky low-resolution pixels** (pixel size 1–6x, default 3x) and no anti-aliasing.
- **Pixel-art textures** generated in code:
  - Big mossy stone blocks with bronze trim, sooty brick, rusty riveted metal panels, metal floor grating, tech panels with amber lights.
  - Dark wood beams, metal-banded crates, rock, and a glowing rune stone.
  - Lava, and a stormy purple sky.
- **Torches** on the walls with flickering light patterns, a pulsing rune light on the tower, and a **lava pit** that glows, and that kills you (40 damage/s).
- **Two-layer scrolling cloud sky**, very low ambient light, no sun shadows, dark distance haze.
- **Status bar** at the bottom with a pixel-art face that gets bloodier as you get hurt, big gold numbers, and **obituaries** in the corner ("Ziggy was perforated by Fragbot  HEADSHOT").

Toggle the palette and pixel filter under *Settings → Retro filter* (or the Esc menu) and pick a pixel size.

![Textures](docs/textures.png)

Maps choose textures per brush with `tex <name> [tile size in meters]` (see [Making maps](#making-maps)).

## Models and animation

![Characters](docs/models.png)

Everything is built procedurally from colored primitives (no asset files), using the engine's vertex colors so each body part is a single mesh.

- **Team outfits**
  - Red raiders: jacket, leather chest straps, backpack, beanie and bandana.
  - Blue operators: plate carrier with magazine pouches, knee pads, helmet with goggles and team patches.
  - Deathmatch players: their own color on shirt and cap.
- **Animation**: legs use inverse kinematics, so feet step in the direction a player actually moves. You can see enemies strafe, knees bend when crouching, and legs tuck in the air.
  - Arms grip the gun at the pistol grip and handguard, and follow where the player aims.
  - Players breathe, lean into strafes, dip on landing, kick back when firing, and lower the gun when switching.
  - On a reload the left hand pulls the magazine out and slaps a new one in.
  - Deaths fall away from the killer, knees buckling first.
- **Guns**
  - AK-47 with wood furniture and a curved magazine.
  - Deagle with a chrome slide.
  - AWP with a scope, bolt and muzzle brake.
  - Knife with a tapered blade.
  - The same models are used in first and third person.
- **First person**: your arms in your team's outfit hold the gun.
  - The magazine visibly drops out and returns during reloads.
  - The knife slashes in an arc.
  - The AWP cycles its bolt after each shot.
  - **F** inspects your weapon.
- **Effects**: brass shell casings eject and bounce off the level, impacts leave bullet holes with sparks and dust puffs, muzzle flashes are star-shaped with light, and hits spray blood.

![First person](docs/firstperson.png)

Want a closer look? `cargo run --release -- --showcase` opens a model viewer with every outfit in every pose (arrow keys orbit and zoom, 1–7 focus a pose).

## Movement

Movement is a faithful port of the Quake/Source `pmove` model, using CS:GO's values (converted to meters):

- **Air strafing**: strafe left while turning left, then right while turning right, to gain speed in the air.
- **Bunny hopping**: no friction on the tick you land and jump again, so chained hops keep and build speed. Holding Space auto-hops (`autobhop 0` on the server for timing-based hops).
- **Surfing**: slopes steeper than ~45° aren't ground. Strafe into a surf ramp to slide along it. The default map has a 54° surf ridge with a start platform.
- **Crouch-jumping** gives +0.46 m of reach, and stairs and small ledges are stepped automatically.
- The speedometer (units/second) turns green when a hop gained speed.
- Air acceleration defaults to 100 (bhop-server feel). `airaccel 12` gives stock CS:GO.

## Guns

| | Damage | Headshot | Wall penetration | Notes |
|---|---|---|---|---|
| AK-47 | 36 | ×4 (one-tap) | 0.8 m | 600 rpm, learnable spray pattern |
| Deagle | 53 | ×4 | 0.5 m | semi-auto, punishing while moving |
| AWP | 115 | ×4 | 1.6 m | one-shot body, even through thin walls. Close-range noscopes work. **Bullets go through players** |
| Knife | 55 | – | – | fastest movement |

### Arena weapons

| | Primary | Right-click | Notes |
|---|---|---|---|
| Rocket Launcher | rocket, 100 damage with splash | – | **rocket jump**: shoot your feet while jumping. You take 40% of your own splash damage |
| Grenade Launcher | bouncing grenade, 2.5 s fuse | – | explodes on contact with players |
| Shock Rifle | instant beam, 45 damage | slow energy ball | **shock combo**: shoot your ball with the beam for a huge 150-damage blast |
| Lightning Gun | continuous beam, 160 damage/s | – | short range (32 m), no spread |
| Translocator | throw the disc / **teleport to it** | recall the disc | land on someone to **telefrag** them. Reach places nobody expects |

Explosions knock everyone around, including you, so splash weapons are movement tools too. Arena weapons don't reload: they hold all their ammo.

### Pickups

You spawn with the knife, Deagle, AK-47 and translocator. The power weapons lie around the map, Quake style:
- rockets on mid, the shock rifle on top of the rune tower, the AWP in the sniper nest, the lightning gun on the catwalk, and grenades by the surf ramp.
- health packs (+25) are spread around, and **mega health** (+100, up to 200, slowly wears off) sits on the surf start platform.

Picking up a weapon you don't have switches to it, and picking it up again refills its ammo. Weapons come back after 15 s, health after 20 s and mega after 45 s. Place items in your own maps with `item rocket|grenade|shock|lightning|awp|health|mega x y z`. Servers can set `loadout all` to give everyone every weapon instead.

Your own rockets, grenades, shock balls and translocator discs appear the instant you fire, and translocator teleports happen instantly on your screen. The server fast-forwards your projectiles by your ping so the two match up.

**Wallbangs**: bullets go through walls up to the gun's penetration depth, losing damage the thicker the wall. The map has thin wooden panels around mid for this. Entry and exit holes appear on both sides.

Accuracy depends on movement: stand still, crouch or counter-strafe for precise shots. Recoil and spread are deterministic per shot, so the tracers you see match what the server hits.

## Trickshots and scoring

A kill is worth 100 points, plus a bonus for every trick (tricks stack):

| Trick | How | Bonus |
|---|---|---|
| TELEFRAG | translocate into an enemy | +300 |
| 360 | spin a full turn in the ~0.8 s before the kill | +250 |
| SHOCK COMBO | kill with a shock combo | +150 |
| DIRECT HIT | rocket/grenade/ball hits the victim directly | +75 |
| COLLATERAL | 2+ kills with one AWP bullet | +200 |
| NOSCOPE | AWP kill without scoping | +150 |
| AIRBORNE | you're in the air | +100 |
| WALLBANG | through a wall | +100 |
| SLICED | knife kill | +100 |
| QUICKSCOPE | AWP kill within 0.4 s of scoping | +75 |
| MIDAIR | your victim is in the air | +75 |
| SPEEDY | moving faster than 1.5× run speed | +75 |
| HEADSHOT / LONGSHOT (35 m+) | | +50 each |

Winning a round gives the whole team +50.

## Netcode

- **Server-authoritative** at a 64 tick rate. The client sends inputs (redundantly, to survive packet loss), never positions.
- **Client-side prediction**: your movement and weapons run locally with the same code the server runs. When a snapshot arrives the client replays unacknowledged inputs from the server's state. A test checks that prediction matches the server exactly over real UDP.
- **Entity interpolation**: other players are drawn 100 ms in the past, so they move smoothly.
- **Lag compensation**: hits are checked against where players were on *your* screen (up to 250 ms back).
- **Reliable events** (kills, hits, shots, rounds) are re-sent until acknowledged.
- Maps are sent to clients on join and on map change, so custom maps need no download step.
- **Server browser**: LAN servers are found by UDP broadcast. Recent servers are pinged directly.

Test bad connections with `--lag 100 --loss 5`.

## Making maps

Maps are plain text built from convex brushes. See [`maps/arena.map`](maps/arena.map) and the format notes in [`src/shared/map.rs`](src/shared/map.rs):

```text
tex q_metal 2                    # texture, repeating every 2 m: q_stone q_brick q_metal q_floor
                                 # q_tech q_wood q_rock q_rune q_trim q_crate (plus the older
                                 # dustfloor concrete brick sandstone plaster crate metal wood hazard tech)
color 1 1 1                      # tint (multiplies the texture)
ridge 2 0 26   34 7 36  x        # 54 degree surf ramp
ramp  22 0 -2.5  28 2.5 2.5 -x   # launch ramp
box   -12 0 -7  -11.8 2.6 -1     # thin panel: wallbang spot
glow 0.25                        # self-lit brushes (0 = off)
torch -39.6 3 0 1                # wall torch with flicker style 1
lava 24 -1 -24  36 -0.4 -12      # lava volume: glows and burns
ambient 0.26                     # environment: ambient / sunlight / sky q_sky / fog r g b density
spawn 8 0 24 -18                 # spawn for any mode
spawn -20 0 -6 90 red            # team spawns for team modes
```

Load it with `--map mymap.map`, the `map` server setting, or `map mymap.map` in the server console.

## Code layout

```
src/
├── main.rs            command line: menu / host / join / dedicated
├── shared/            deterministic code used by client and server
│   ├── movement.rs    Source-style pmove
│   ├── weapons.rs     weapon table, spread, recoil, reload/scope state machine
│   ├── ballistics.rs  bullet paths and wall penetration
│   ├── projectile.rs  projectile physics and translocator landing (shared for prediction)
│   ├── player.rs      UserCmd, PlayerState, simulate(), hitboxes
│   ├── rules.rs       teams, game modes, round phases
│   ├── protocol.rs    network messages, trick flags
│   └── map.rs         map parser
├── server/
│   ├── mod.rs         simulation, game modes, lag-compensated hits, scoring, admin console
│   ├── config.rs      server.cfg settings
│   ├── plugins.rs     Lua plugin runtime and API
│   ├── bots.rs        bot AI
│   └── tests.rs
└── client/
    ├── mod.rs         sessions, input, prediction, interpolation, events, pause menu
    ├── menu.rs        main menu, host screen, server browser
    ├── widgets.rs     buttons / text fields / steppers
    ├── settings.rs    saved player settings
    ├── models.rs      procedural character and weapon models, IK helpers
    ├── visuals.rs     animation rig, player models, first-person arms and gun, effects
    ├── textures.rs    procedural pixel-art textures
    ├── hud.rs         crosshair, scope, kill feed, team scores, scoreboard
    └── sounds.rs      synthesized sound effects
deploy/                server.cfg, systemd service, install script, Dockerfile
```

`cargo test` runs the movement, weapon, ballistics, map, config, bot-match, team-round and networking tests.
