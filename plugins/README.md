# STRAFE server plugins

Every `*.lua` file in this folder is loaded when the server starts (set the folder with `plugins <dir>` in `server.cfg`; `plugins ""` disables them). Type `plugins` in the server console to list them, `plugins reload` to reload after editing.

Files in `examples/` are not loaded. Copy one up a level to turn it on:

| File | What it does |
|---|---|
| `welcome.lua` | greets players, adds `!help !stats !time !top` chat commands |
| `killstreaks.lua` | bonus points for ending someone's killing spree |
| `examples/lowgravity.lua` | low gravity, higher jumps |
| `examples/instagib.lua` | shock rifle only, one hit kills |
| `examples/vampire.lua` | damage you deal heals you |

Plugins run in a sandbox: no files, OS, network or `require`. Only Lua's `table`, `string`, `math`, `utf8` and `coroutine` libraries are available.

## Hooks

```lua
strafe.on("event", function(...) ... end)
```

| Event | Arguments | Return |
|---|---|---|
| `join` | player | |
| `leave` | player | |
| `spawn` | player | |
| `kill` | killer, victim, weapon name, list of trick names | |
| `death` | victim, cause (`"lava"`, ...) for deaths without a killer | |
| `damage` | attacker id, victim id, damage, weapon name | a number replaces the damage |
| `chat` | player, text, team-only | `false` hides the message (use for commands) |
| `pickup` | player, item name | |
| `round_start` | round number | |
| `round_end` | winning team (`"RED"`, `"BLUE"`, `"NONE"`) | |
| `match_end` | best player's name, winning team | |
| `second` | (none), every second | |
| `command` | console line the server didn't recognize | a string is printed as the reply |

A **player** is a table: `id, name, team ("red"/"blue"/"none"), score, kills, deaths, health, armor, alive, bot, weapon, pos {x,y,z}, vel {x,y,z}`.

## Functions

| Function | |
|---|---|
| `strafe.say(text)` | message everyone |
| `strafe.tell(id, text)` | message one player |
| `strafe.banner(text)` | big centered message |
| `strafe.players()` / `strafe.player(id)` | player tables (`player` returns nil if gone) |
| `strafe.set_health(id, hp)` / `strafe.set_armor(id, armor)` | |
| `strafe.add_score(id, points)` | |
| `strafe.kill(id)` | |
| `strafe.teleport(id, x, y, z)` / `strafe.set_velocity(id, x, y, z)` | |
| `strafe.give_weapon(id, name [, ammo])` / `strafe.set_weapon(id, name)` / `strafe.strip_weapons(id)` | names like `"Railgun"`, `"Flak Cannon"`, `"rocket"`, `"shotgun"`, `"hammer"` |
| `strafe.kick(id [, reason])` | |
| `strafe.set(key, value)` | any `server.cfg` setting, e.g. `strafe.set("gravity", "8")` |
| `strafe.command(line)` | run an admin console command |
| `strafe.after(seconds, fn)` | run `fn` later |
| `strafe.map()`, `strafe.mode()`, `strafe.time()` | map name, `"ffa"/"tdm"/"rounds"`, seconds since start |
| `strafe.log(text)` / `print(...)` | write to the server log |

Changes to movement settings (`gravity`, `airaccel`, `jumpspeed`, `maxspeed`, `autobhop`) are sent to every client automatically, so prediction stays smooth.
