# Modding STRAFE

There are two kinds of mods:

- **Server mods** change the game for everyone on a server: maps, game modes (Lua), weapons, textures, sounds and weapon models. Players download everything automatically when they join; nobody installs anything.
- **HUD mods** are yours alone: Lua scripts that change how your HUD looks. They only see your own player, so they can't be used to cheat.

[`mods/example`](mods/example) shows every server feature at once (a Gun Game mode, a Pulse Rifle, a Cluster Launcher, a custom railgun model and a small map), and [`hud-examples/minimal.lua`](hud-examples/minimal.lua) is a HUD mod. Try them:

```bash
cargo run --release -- --host --mods example --map pit
mkdir -p ~/.config/strafe/hud && cp hud-examples/minimal.lua ~/.config/strafe/hud/
```

Official servers run without mods (see [OFFICIAL.md](OFFICIAL.md)); HUD mods work everywhere.

## Server mods

A mod is a folder in `mods/`:

```text
mods/mymod/
├── mod.cfg          name, author, version, description
├── weapons.cfg      redefine weapon slots
├── maps/*.map       extra maps (use them by file name: maps/arena2.map -> "arena2")
├── scripts/*.lua    game modes and rules (the plugin API)
├── textures/*.png   replace or add textures
├── sounds/*.wav     replace sounds
└── models/*.obj     weapon models (+ a .mtl with the same name for colors)
```

Every part is optional. Turn mods on with `mods mymod` in `server.cfg` (several: `mods a,b`; all of them: `mods all`), `--mods mymod` on the command line, or the *Mods* option under *Host game*. Later mods win when two change the same thing.

### mod.cfg

```text
name = My Mod
author = you
version = 1.0
description = What it does.
```

The name and version show up in server browsers (servers running mods are tagged `[MODS]`).

### Maps

Plain-text maps, same format as the built-in ones: see *Making maps* in the README and [`maps/foundry.map`](maps/foundry.map). Mod maps can use the mod's own textures by name (`tex mytiles 2` for `textures/mytiles.png`). Load one with `--map arena2`, `map arena2` in the server console, or put it in a rotation (`maps arena,arena2`).

### Game modes and rules (Lua)

`scripts/*.lua` load like server plugins and use the same API: hooks for joins, kills, damage, chat, spawns, pickups, rounds and more, plus functions to give weapons, set health and armor, teleport, change settings and so on. The full list is in [`plugins/README.md`](plugins/README.md). [`mods/example/scripts/gungame.lua`](mods/example/scripts/gungame.lua) is a complete game mode in 35 lines.

Scripts run sandboxed (no files, no OS access) and a script that runs too long (an infinite loop) is stopped instead of freezing the server.

### Weapons (weapons.cfg)

There are ten weapon slots (keys 1-9 and 0). `weapons.cfg` changes any of them; anything you don't mention keeps its normal value. The server sends the file to every player, so their game predicts the new weapons exactly.

```text
# Slot 2 becomes a Pulse Rifle that looks and sounds like a small shock rifle.
[machinegun]
name = Pulse Rifle
short = PULSE
damage = 14
interval = 0.14
beam = shock
look = shock
sound = sounds/pulse.wav

# Slot 6 fires three grenades in a fan.
[grenade]
fire = projectile grenade 3 0.09 fan
```

A section is a slot: `[hammer]`, `[machinegun]` (`[mg]`), `[shotgun]`, `[flak]`, `[rocket]`, `[grenade]`, `[shock]`, `[lightning]`, `[railgun]` (`[rail]`), `[translocator]`, or a slot number `[1]`-`[10]`.

| Setting | Meaning |
|---|---|
| `name`, `short` | full name (kill feed) and short name (status bar) |
| `damage` | per hit (per pellet for pellets, per chunk for flak) |
| `headshot` | headshot multiplier |
| `falloff` | damage multiplier per 10 m |
| `interval` | seconds between shots |
| `automatic` | `true` = hold to keep firing |
| `ammo` | ammo when picked up (0 = unlimited) |
| `deploy` | seconds to switch to it |
| `range` | meters, for hitscan and melee |
| `spread`, `move_spread`, `air_spread` | spread in radians: standing, extra at full speed, extra in the air |
| `recoil` | view kick per shot |
| `speed` | movement speed multiplier while holding it |
| `penetrates_players` | `true` = shots go through players |
| `penetration` | meters of wall shots go through |
| `zoom` | zoom levels as field-of-view degrees, e.g. `30 12`, or `none` |
| `fire` | `hitscan`, `pellets COUNT SPREAD`, `projectile KIND [COUNT SPREAD fan]`, `melee` (hold to charge), `translocate` |
| `alt` | right-click: `none`, `zoom`, `recall`, `projectile KIND [COUNT SPREAD INTERVAL AMMO fan]` |
| `beam` | how hitscan shots look: `tracer`, `shock`, `lightning`, `rail`, `none` |
| `look` | built-in weapon whose model, sounds and effects to use |
| `model` | your own model, e.g. `models/laser.obj` |
| `sound` | your own fire sound, e.g. `sounds/laser.wav` |
| `muzzle` | where shots leave your model: `x y z` |

Projectile kinds: `rocket`, `grenade`, `shockball`, `flak` (bouncing chunk), `flakshell`, `disc`. Out-of-range values are clamped to sane limits, and mistakes are reported with the line number when the server starts.

### Textures

PNG files in `textures/`. A file named after a built-in texture replaces it everywhere (`q_stone.png`, `q_brick.png`, `q_metal.png`, `q_floor.png`, `q_tech.png`, `q_wood.png`, `q_rock.png`, `q_rune.png`, `q_trim.png`, `q_crate.png`, `q_sky.png`, `lava.png`, `flame.png`, `gunmetal.png`, `grime.png`...). Any other name adds a new texture your maps can use. Images are resampled to 64x64 (pixel-art style suits the look best).

### Sounds

WAV files in `sounds/` (8/16/24/32-bit or float, any sample rate, mono or stereo; up to 60 s). A file named after a weapon replaces its fire sound (`railgun.wav`, `shotgun.wav`, ...). These names replace game sounds:

`music`, `wind`, `lava`, `torch`, `heartbeat`, `explosion`, `combo`, `jumppad`, `teleport`, `hit`, `headshot`, `kill`, `pickup_weapon`, `pickup_health`, `pickup_mega`, `pickup_armor`, `step`, `land`, `jump`, `hurt`, `spree`, `first_blood`, `hammer_charge`, `dry`, `scope`, `flak_shell`, `rocket_fan`, `shock_ball`.

Other names can be used from `weapons.cfg` (`sound = sounds/laser.wav`).

### Weapon models

Wavefront OBJ files in `models/`. `models/railgun.obj` replaces the railgun model; `model = models/x.obj` in `weapons.cfg` picks a model for any slot. Conventions: meters, the grip at the origin, the barrel pointing toward -Z, +Y up (about 0.6-1 m long). Colors come from vertex colors (`v x y z r g b`) or from a `.mtl` file with the same name (`Kd` per material), as sRGB values. Set the muzzle with `muzzle = x y z` in `weapons.cfg`.

### Limits

Content files must be PNG, WAV, OBJ or MTL with simple names (letters, digits, `- _ .`), at most 4 MB each and 32 MB in total. Players download at up to 2 MB/s, once: files are cached in `~/.cache/strafe/content/` by content hash.

## HUD mods

Put Lua files in `~/.config/strafe/hud/`. They load when the game starts.

```lua
-- Hide parts of the built-in HUD:
hud.hide("crosshair")   -- also: status, inventory, speedometer, timer, feed, hitmarker, damage

-- Draw your own, every frame:
hud.on("draw", function(v, ui)
    local w, h = ui.width(), ui.height()
    ui.rect(w / 2 - 2, h / 2 - 2, 4, 4, 0.3, 1, 0.5, 1)   -- x, y, width, height, r, g, b, a
    ui.text(20, 20, 14, v.health .. " HP", 1, 1, 1, 1)      -- x, y, size, text, r, g, b, a
end)
```

`v` has `health`, `armor`, `ammo`, `weapon` (name), `slot`, `speed` (units/s), `alive`, `kills`, `deaths`, `score`, `time_left`, `zoom`, `fps`, `ping` and `mode` (`"ffa"`, `"tdm"`, `"rounds"`).

HUD mods only get your own information, can't touch files or the OS, and are switched off if they error or run too long (with a message in the log). They work on every server, including official ones.
