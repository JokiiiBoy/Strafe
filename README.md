# STRAFE

A fast multiplayer FPS with **Source-engine movement** (bhop, air strafing, surf, crouch-jumps), **Quake / UT-style arena weapons** and **trickshot scoring**. Play deathmatch, team deathmatch or team elimination rounds against friends or bots, on your own servers.

Built on [Rust-Engine](https://github.com/JokiiiBoy/Rust-Engine), the open-source engine (MIT) that anyone can use for their own games. STRAFE itself is a separate, private project that pulls the engine in as a git dependency.

![A railgun shot across the arena toward the rune tower](docs/retro.png)

## Download and install

Grab the latest build from the **Releases** page:

| | Installer | Portable |
|---|---|---|
| **Windows 10/11** (64-bit) | `strafe-VERSION-windows-x64-setup.exe`: installs for your user (no admin needed), adds Start menu entries for the game and a dedicated server, and an uninstaller | `strafe-VERSION-windows-x64.zip`: unzip anywhere, run `strafe.exe` |
| **Linux** (x86_64, glibc 2.30+) | `strafe-VERSION-linux-x86_64-setup.sh`: run `sh strafe-*-setup.sh`. Installs to `~/.local/share/strafe` with an app-menu entry and a `strafe` command; uninstall with `~/.local/share/strafe/uninstall.sh` | `strafe-VERSION-linux-x86_64.tar.gz`: unpack anywhere, run `./strafe` |

Windows may show a SmartScreen warning because the installer isn't code-signed: click *More info*, then *Run anyway*. On Linux the game needs ALSA for sound (`libasound2`, already on nearly every desktop) and a Vulkan or OpenGL driver.

Settings live in `~/.config/strafe/` on Linux and `%APPDATA%\strafe\` on Windows.

### Updates (the launcher)

The STRAFE shortcut (Start menu, desktop, app menu) opens the **launcher** (`strafe --launcher`). It checks this repo's GitHub releases, downloads a newer version if there is one, checks it against GitHub's SHA-256 checksum, installs it in place and restarts. Then hit **Play**. Your edits in `deploy/`, `plugins/` and `mods/` are kept, and so are your settings. Without internet the launcher just lets you play. The portable downloads update the same way: run `strafe --launcher` from the unpacked folder. Builds run from a source checkout (`cargo run`) never update themselves.

Releases are made by pushing a version tag (`vX.Y.Z`, matching `Cargo.toml`). The release notes list the commit titles since the previous tag, and the launcher shows them under *What's new*.

### Building the downloads

```bash
./packaging/build-linux.sh      # dist/*-linux-x86_64-setup.sh and .tar.gz (builds in a Debian 11 container via docker; --native to skip it)
./packaging/build-windows.sh    # dist/*-windows-x64-setup.exe and .zip (cross-compiles with cargo-xwin; needs wine for the installer)
```

Pushing a tag like `v0.2.0` builds both on GitHub Actions and publishes them as a release (`.github/workflows/release.yml`).

## Quick start (from source, Linux)

```bash
# one-time: system packages (Debian/Ubuntu names)
sudo apt install build-essential pkg-config libasound2-dev libxkbcommon-x11-0 mesa-vulkan-drivers

git clone git@github.com:JokiiiBoy/Strafe.git && cd Strafe
cargo run --release
```

Cargo downloads Rust-Engine automatically from its public repository. The first build takes a few minutes.

The game opens to the **main menu**:

- **Host game**: pick a mode, a map (or all maps in rotation), number of bots and skill, a server name and an optional password. Friends on your network see it in their server browser. Others join with your IP.
- **Find servers**: lists internet servers from the master server, servers on your LAN and servers you've joined before, with ping. **Official servers** show a gold `[OFFICIAL]` badge and come first; modded servers are tagged `[MODS]`. Or type an address under *Direct connect*.
- **Settings**: name, sensitivity (CS scale), FOV, volume, music volume, screen shake, pixel size. Saved to `~/.config/strafe/settings.cfg` (Windows: `%APPDATA%\strafe\settings.cfg`).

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

**Friends can't see or join your server?** Your firewall is almost always the reason: STRAFE uses **UDP port 27015** (the LAN browser also checks 27016-27019).
- Linux with ufw (on by default on CachyOS, Manjaro and others): `sudo ufw allow from 192.168.0.0/16 to any port 27015:27019 proto udp`
- firewalld (Fedora): `sudo firewall-cmd --permanent --add-port=27015-27019/udp && sudo firewall-cmd --reload`
- Windows: allow STRAFE when Windows asks the first time you host, on *Private* networks. If you clicked it away, search for *Allow an app through Windows Firewall* and tick STRAFE.
- Over the internet: also forward UDP 27015 on your router to your PC.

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
| `ban <name, #id or ip> [minutes] [reason]` / `unban <ip>` / `bans` | bans are saved (by IP) and survive restarts; 0 minutes = forever |
| `flags` | players the anticheat flagged, and why |
| `demo` | the demo being recorded (with `demos <folder>`) |
| `bots <n>` | add or remove bots (bots also leave automatically to make room for players) |
| `mode ffa\|tdm\|rounds` | switch game mode live |
| `map <name or file>` | change map live: `arena`, `foundry`, `skyway`, `rampage`, `overdrive` or a `.map` file (clients download it automatically) |
| `restart` | restart the match |
| `password [pw]` | set or clear the password |
| `set <key> <value>` | change any server.cfg setting live (e.g. `set airaccel 12`, `set gravity 8`); players' movement updates instantly |
| `plugins` / `plugins reload` | list or reload Lua plugins |
| `quit` | |

**Mods.** Servers can run mods with new maps, game modes, weapons, textures, sounds and weapon models (`mods example` in `server.cfg`, `--mods example`, or *Mods* under *Host game*). Players download them automatically when they join. See [Modding](#modding).

**Plugins.** Drop Lua scripts into `plugins/` to add chat commands, game modes and announcements. Two come enabled (`welcome.lua` with `!help !stats !time !top`, and bonus points for ending a killing spree); `plugins/examples/` has low gravity, instagib and vampire mods to copy in. Plugins run sandboxed (no file or OS access). The whole API is in [`plugins/README.md`](plugins/README.md):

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
| Right mouse | alt-fire: flak shell, 3-rocket spread, shock ball, railgun zoom, translocator teleport |
| 1 / 2 / 3 / 4 / 5 | Impact Hammer / Machinegun / Super Shotgun / Flak Cannon / Rocket Launcher |
| 6 / 7 / 8 / 9 | Grenade Launcher / Shock Rifle / Lightning Gun / Railgun |
| 0 or T | Translocator (left: throw / recall the disc, right: teleport to it) |
| Q | last weapon |
| Tab | scoreboard |
| M | switch team |
| Y / U | chat / team chat |
| Esc | menu: resume, team, settings, disconnect |
| F11 | fullscreen |

## Old-school look

STRAFE looks like a mid-90s software-rendered shooter in the spirit of Quake: dark, brown and rusty, lit by torches and lava.

- **256-color palette.** Every frame snaps to a fixed palette of 16 color ramps (browns, rust, olive, grays, blood, lava, gold...). Light fades to black in visible bands, like an old colormap. The palette is our own, not copied from any game.
- **Slightly chunky pixels** (pixel size 1–3x, default 2x) and no anti-aliasing.
- **Pixel-art textures** generated in code:
  - Big mossy stone blocks with bronze trim, sooty brick, rusty riveted metal panels, metal floor grating, tech panels with amber lights.
  - Dark wood beams, metal-banded crates, rock, and a glowing rune stone.
  - Lava, and a stormy purple sky.
- **Torches** on the walls with flickering light patterns, a pulsing rune light on the tower, and a **lava pit** that glows, and that kills you (40 damage/s).
- **Two-layer scrolling cloud sky**, very low ambient light, no sun shadows, dark distance haze.
- **Status bar** at the bottom with a pixel-art face that gets bloodier as you get hurt, big gold numbers, a **weapon row** showing which guns you own and how much ammo each has left, and **obituaries** in the corner ("Ziggy ate both barrels of Fragbot"). A meter under the crosshair fills while you charge the Impact Hammer.

The look is always on; pick how chunky the pixels are under *Settings → Pixel size* (or in the Esc menu).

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
  - Deaths fall away from the killer, knees buckling first.
- **Guns**
  - Impact Hammer: a yellow pneumatic piston with a studded striking plate.
  - Machinegun with a vented shroud, carry handle and drum magazine.
  - Double-barreled Super Shotgun with walnut stock and hammers.
  - Flak Cannon with heat fins, four bores and a glowing ammo window.
  - Three-barrel Rocket Launcher, Railgun with glowing coils between twin rails.
  - The same models are used in first and third person.
- **First person**: your arms in your team's outfit hold the gun. The hammer punches forward, the shotgun and railgun kick and recover, and **F** inspects your weapon.
- **Effects**: glowing flak chunks that bounce around corners, a railgun trail that spirals and slowly dissolves, pellet tracers, a hammer shockwave, brass casings, bullet holes with sparks, star-shaped muzzle flashes with light, and blood.

![First person: the Flak Cannon](docs/firstperson.png)

Want a closer look? `cargo run --release -- --showcase` opens a model viewer with every outfit in every pose (arrow keys orbit and zoom, 1–7 focus a pose, 8 shows the weapon rack, 9 the pickups).

## Movement

Movement is a faithful port of the Quake/Source `pmove` model, using CS:GO's values (converted to meters):

- **Air strafing**: strafe left while turning left, then right while turning right, to gain speed in the air.
- **Bunny hopping**: no friction on the tick you land and jump again, so chained hops keep and build speed. Holding Space auto-hops (`autobhop 0` on the server for timing-based hops).
- **Surfing**: slopes steeper than ~45° aren't ground. Strafe into a surf ramp to slide along it. The default map has a 54° surf ridge with a start platform.
- **Crouch-jumping** gives +0.46 m of reach, and stairs and small ledges are stepped automatically.
- The speedometer (units/second) turns green when a hop gained speed.
- Air acceleration defaults to 100 (bhop-server feel). `airaccel 12` gives stock CS:GO.

## Weapons

Arena weapons in the spirit of Quake and UT2003. Nothing reloads: every gun holds all its ammo, and you refill by picking it up again.

![Every weapon in first person](docs/weapons.png)

| Key | Weapon | Primary | Right-click | Notes |
|---|---|---|---|---|
| 1 | **Impact Hammer** | hold to charge, release to smash (35–150 damage) | – | smash the floor or a wall to **hammer jump**: the more charge, the higher you fly |
| 2 | **Machinegun** | fast hitscan, 9 damage | – | your starting gun |
| 3 | **Super Shotgun** | 14 pellets, 6 damage each | – | devastating up close, shoves people around |
| 4 | **Flak Cannon** | 8 glowing chunks that **bounce off walls** | flak shell (90 damage splash) | shoot around corners |
| 5 | Rocket Launcher | rocket, 100 damage with splash | **3 rockets in a spread** | **rocket jump**: shoot your feet while jumping. You take 40% of your own splash damage |
| 6 | Grenade Launcher | bouncing grenade, 2.5 s fuse | – | explodes on contact with players |
| 7 | Shock Rifle | instant beam, 45 damage | slow energy ball | **shock combo**: shoot your ball with the beam for a huge 150-damage blast |
| 8 | Lightning Gun | continuous beam, 140 damage/s | – | short range (32 m), no spread |
| 9 | **Railgun** | piercing rail, 85 damage (headshot ×2) | zoom (2 levels) | goes **through players** and thin walls. Noscopes work |
| 0 / T | Translocator | throw the disc (click again to recall it) | **teleport to it**, even mid-flight | UT style: the disc flies far and skips along the floor, you keep your momentum, and landing on someone **telefrags** them |

Explosions, shotgun blasts and the hammer knock everyone around, including you, so they double as movement tools.

Heavy guns kick the view and shake the screen (turn it down under *Settings → Screen shake*), muzzle flashes are colored per weapon, explosions throw sparks and debris and leave scorch marks, and red markers around the crosshair show where hits come from.

![Weapons in action](docs/action.png)

### Pickups

You spawn with the Impact Hammer, Machinegun and Translocator. Everything else lies around the map, Quake style:
- rockets on mid, the shock rifle on top of the rune tower, the railgun in the sniper nest, the lightning gun on the catwalk, grenades by the surf ramp, and the shotgun and flak cannon on the floor near the wallbang panels.
- health packs (+25) are spread around, and **mega health** (+100, up to 200, slowly wears off) sits on the surf start platform.
- **armor**: shards (+50, up to 150) and **heavy armor** (+100, up to 200). Armor soaks up two thirds of the damage you take until it runs out.

Picking up a weapon you don't have switches to it, and picking it up again refills its ammo. Weapons come back after 15 s, health after 20 s, armor after 25 s, heavy armor after 40 s and mega after 45 s. Place items in your own maps with `item shotgun|flak|rocket|grenade|shock|lightning|rail|mg|health|mega|armor|heavyarmor x y z`. Servers can set `loadout all` to give everyone every weapon instead.

Your own rockets, flak, grenades, shock balls and translocator discs appear the instant you fire, and translocator teleports happen instantly on your screen. The server fast-forwards your projectiles by your ping so the two match up.

**Wallbangs**: the railgun goes through up to 1 m of wall, losing damage the thicker the wall. The map has thin wooden panels around mid for this.

Spread, shotgun pellets and flak chunks are deterministic per shot, so the tracers you see match what the server hits.

### Sound

Every sound is synthesized when the game starts (no audio files): resonant filters, FM synthesis, saturation and a room reverb. Most weapons have several variations so rapid fire doesn't repeat the same sample, footsteps vary, and weapon, health, armor and mega pickups each have their own sound.

- **Music**: a moody looping track in the menu and, quieter, in game (*Settings → Music*).
- **Ambience**: wind, the rumble and bubbling of nearby lava, crackling torches, and a heartbeat when you're low on health.
- **Positional sound**: distant sounds are duller and sounds behind walls are muffled, and a tiny delay between your ears makes direction easy to hear.
- **Announcements**: FIRST BLOOD, multi-kills (DOUBLE, MULTI, MEGA, MONSTER KILL for kills within 3 s) and killing sprees every 5 kills (KILLING SPREE, RAMPAGE, DOMINATING, UNSTOPPABLE, GODLIKE), each with its own stinger.

Want to hear them outside the game? `STRAFE_DUMP_SOUNDS=sounds cargo test --release dump_sounds` writes every sound as a WAV file.

## Trickshots and scoring

A kill is worth 100 points, plus a bonus for every trick (tricks stack):

| Trick | How | Bonus |
|---|---|---|
| TELEFRAG | translocate into an enemy | +300 |
| 360 | spin a full turn in the ~0.8 s before the kill | +250 |
| SHOCK COMBO | kill with a shock combo | +150 |
| DIRECT HIT | rocket/grenade/ball hits the victim directly | +75 |
| COLLATERAL | 2+ kills with one rail | +200 |
| NOSCOPE | unscoped railgun kill from 12 m+ | +150 |
| AIRBORNE | you're in the air | +100 |
| WALLBANG | through a wall | +100 |
| SMASHED | impact hammer kill | +100 |
| QUICKSCOPE | railgun kill within 0.4 s of zooming | +75 |
| MIDAIR | your victim is in the air | +75 |
| SPEEDY | moving faster than 1.5× run speed | +75 |
| SENT FLYING | knock someone into the void or lava (they die within 4 s of your hit) | +100 |
| HEADSHOT / LONGSHOT (35 m+) | | +50 each |

Winning a round gives the whole team +50.

## Official servers and anticheat

Full guide for running them: [`OFFICIAL.md`](OFFICIAL.md).

![Server browser with an official server](docs/official.png)

- **Official servers** carry a certificate signed with the game owner's master key. The browser checks it with a signed challenge every time (so the badge can't be copied or faked) and shows `[OFFICIAL]`. They run vanilla: no mods or plugins, default movement, anticheat kicking, every match recorded. Tools: `strafe keygen`, `strafe sign-server`.
- **Master server** (`strafe --master`): the internet server list. Servers send heartbeats; the master queries each one back before listing it.
- **Anticheat on every server**: the server is authoritative (clients only send inputs), plus a one-command-per-tick limit (no speedhacks), input validation, enemies out of sight not being sent at all (wallhacks see nothing), aim-snap and headshot-ratio detection, persistent bans and logs.
- **Demos**: servers record matches (`demos <folder>`, always on for official servers); `strafe --demo FILE` replays one, through any player's eyes or with a free camera.

## Modding

STRAFE is built to be modded. Full guide: [`MODDING.md`](MODDING.md).

- **Server mods** (`mods/<name>/`): maps, Lua game modes, a `weapons.cfg` that redefines any of the ten weapon slots (damage, fire modes, projectiles, pellets, zoom, looks), and replacement textures (PNG), sounds (WAV) and weapon models (OBJ). Joining players download everything automatically (cached, up to 32 MB per server). Servers running mods are tagged `[MODS]` in the browser.
- **HUD mods** (`~/.config/strafe/hud/*.lua`): hide parts of the HUD and draw your own. They only see your own player, so they work everywhere, official servers included.
- Everything Lua runs sandboxed, and runaway scripts are stopped.

[`mods/example`](mods/example) has a Gun Game mode, a Pulse Rifle, a Cluster Launcher, a custom railgun model and a small map (`--mods example --map pit`). [`hud-examples/minimal.lua`](hud-examples/minimal.lua) is a minimal HUD.

## Netcode

- **Server-authoritative** at a 64 tick rate. The client sends inputs (redundantly, to survive packet loss), never positions.
- **Client-side prediction**: your movement and weapons run locally with the same code the server runs. When a snapshot arrives the client replays unacknowledged inputs from the server's state. A test checks that prediction matches the server exactly over real UDP.
- **Entity interpolation**: other players are drawn 100 ms in the past, so they move smoothly.
- **Lag compensation**: hits are checked against where players were on *your* screen (up to 250 ms back).
- **Reliable events** (kills, hits, shots, rounds) are re-sent until acknowledged.
- Maps are sent to clients on join and on map change, so custom maps need no download step.
- **Server browser**: LAN servers are found by UDP broadcast. Recent servers are pinged directly.

Test bad connections with `--lag 100 --loss 5`.

## Maps

| Map | |
|---|---|
| **Arena** (default) | big open stone arena: rune tower, sniper nest, catwalk, surf ridge, lava pit, a jump pad up to the catwalk and a teleporter from the east wall to the sniper nest |
| **Foundry** | compact and vertical: a lava channel with two bridges, jump pads up to the furnace (heavy armor on top), railgun and rocket balconies, and teleporters linking opposite corners |
| **Skyway** | floating islands over the void, linked by jump pads, with a ring of surf ridges around the outside. Fall off and you die, so knocking people off with rockets, the shotgun or the hammer is a kill (**SENT FLYING**) |
| **Overdrive** | the big one: a 300 m movement loop over the void. A **bunnyhop lane** of 29 stepping stones heads east, the gaps growing from 3 to 8 m (a rest stop with the railgun halfway); a jump pad flies you 34 m up to a sky deck; then a **surf run** of four 56-degree ridges stepping down carries you back west. Fall off a lane and you're sent back to its start. The middle is a chain of jump pads between islands and a center arena, which is where the bots fight |
| **Rampage** | a movement playground: a halfpipe in the middle, surf walls along both sides, launch ramps, a bunnyhop lane of low hurdles, jump pads up to two sniper decks and teleporters in every corner |

Pick one in *Host game*, with `--map skyway`, or set a rotation (`maps arena,foundry,skyway,rampage,overdrive` in `server.cfg`, or `--maps ...`) to switch map after every match. Bots cross lava on bridges, use jump pads to get between islands and won't walk off ledges.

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
jumppad -24.6 0 -33.6  -23.4 0.3 -32.4   0 12 -7   # touch the box: launched with this velocity
killz -15                        # falling below this height kills (default: 25 m under the map)
teleport 39 0 -1.2  39.9 2.8 1.2   -35 4.05 5 90    # touch the box: arrive at x y z facing yaw (add `hidden` for an invisible trigger)
ambient 0.26                     # environment: ambient / sunlight / sky q_sky / fog r g b density
spawn 8 0 24 -18                 # spawn for any mode
spawn -20 0 -6 90 red            # team spawns for team modes
```

Load it with `--map mymap.map`, the `map` server setting, or `map mymap.map` in the server console. Jump pads and teleporters run in the shared player simulation, so they're predicted on your screen with no delay.

## Code layout

```
src/
├── main.rs            command line: menu / host / join / dedicated
├── shared/            deterministic code used by client and server
│   ├── movement.rs    Source-style pmove
│   ├── weapons.rs     weapon table, spread patterns, hammer charge, alt-fire state machine
│   ├── ballistics.rs  bullet paths and wall penetration
│   ├── projectile.rs  projectile physics and translocator landing (shared for prediction)
│   ├── player.rs      UserCmd, PlayerState, simulate(), hitboxes
│   ├── rules.rs       teams, game modes, round phases
│   ├── protocol.rs    network messages, trick flags
│   ├── official.rs    official server certificates (Ed25519)
│   ├── demo.rs        demo recording format
│   └── map.rs         map parser
├── server/
│   ├── mod.rs         simulation, game modes, lag-compensated hits, scoring, admin console
│   ├── config.rs      server.cfg settings
│   ├── plugins.rs     Lua plugin runtime and API
│   ├── mods.rs        mod folders: maps, scripts, weapons.cfg, downloadable content
│   ├── anticheat.rs   speedhack/input checks, visibility culling, aim stats, bans
│   ├── master.rs      master server (internet server list)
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
    ├── hudmods.rs     client-side Lua HUD mods
    ├── content.rs     mod content download, cache and PNG/WAV/OBJ decoding
    ├── demo_view.rs   demo playback
    └── sounds.rs      synthesizer: filters, FM, reverb, sound banks
deploy/                server.cfg, systemd services (server, master), install script, Dockerfile
```

`cargo test` runs the movement, weapon, ballistics, map, config, bot-match, team-round, networking, modding, anticheat, official-certificate, master-server and demo tests.
