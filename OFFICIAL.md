# Official servers and anticheat

This guide is for the game's owner: how to run **official servers** that show an `[OFFICIAL]` badge in everyone's server browser, a **master server** so players find internet servers, and how the **anticheat** works.

## How "official" works

You have a **master key**. Its public half is built into the game you ship. For each official server you sign a **certificate** with the master key ("the server with this server key may call itself *STRAFE Official EU #1* until next December").

When the browser asks a server for its info, it sends a random number. An official server answers with its certificate and a signature over that number made with its own server key. The game shows the badge only if:

- the certificate is signed by a master key built into the game,
- it hasn't expired,
- it names the server exactly, and
- the signature over the random number checks out.

So a certificate copied to another machine is useless without that server's secret key, and nobody can fake the badge without your master key. The check happens again when you join (the HUD says *OFFICIAL*).

## Running the commands

`strafe` in this guide means the game's program. It isn't on your `PATH` until you install it, so either install it once:

```bash
cargo install --path .          # from the Strafe folder; puts `strafe` in ~/.cargo/bin
```

or run it from the Strafe folder with `cargo run --release --` in front, e.g. `cargo run --release -- keygen master.key`, or call the built binary directly: `./target/release/strafe keygen master.key`.

## 1. Make your master key (once)

```bash
strafe keygen master.key
# wrote secret key to master.key (keep it private)
# public key: 3f9a...c41e
```

Keep `master.key` **offline and backed up** (a password manager, an encrypted USB stick). Anyone with it can make official servers. You only need it to sign certificates.

## 2. Build the game with your public key

Either put the public key in [`src/shared/official.rs`](src/shared/official.rs):

```rust
pub const OFFICIAL_KEYS: &[&str] = &["3f9a...c41e"];
```

or set it when building releases (several keys: comma-separated, handy when rotating keys):

```bash
STRAFE_OFFICIAL_KEYS=3f9a...c41e STRAFE_MASTER=master.example.com:27950 cargo build --release
```

`STRAFE_MASTER` (optional) bakes in your master server's address so the browser lists internet servers out of the box (see step 5). Players can also set `master=host:port` in `~/.config/strafe/settings.cfg`.

## 3. Make a key and certificate for each official server

```bash
strafe keygen eu1.key                       # on your machine or on the server
strafe sign-server --master master.key --server-key eu1.key \
    --name "STRAFE Official EU #1" --days 365 --out eu1.cert
```

The name is what the browser shows (1-40 characters). Renew before it expires (just sign a new certificate; the server key can stay the same). If a server is compromised, stop signing for its key: its certificate dies when it expires (keep certificates short, e.g. `--days 90`, if you want faster cutoff).

## 4. Run the official server

Copy `eu1.key` and `eu1.cert` to the server (not the master key!) and add to its `server.cfg`:

```text
official_cert  eu1.cert
official_key   eu1.key
master         master.example.com:27950
```

Official servers enforce vanilla rules: no mods and no plugins, default movement settings, the arena loadout, the anticheat on (and kicking), and demos of every match recorded into `demos/`. In the console, only match settings (`timelimit`, `bots`, `password`, `maxplayers`, ...) can change; map and mode changes still work. The server's name always comes from the certificate.

`./deploy/install-server.sh` sets it up as a systemd service; put the files in `/opt/strafe` next to `server.cfg`.

## 5. Run a master server (internet server list)

Any small VPS works (it uses almost no CPU or bandwidth):

```bash
strafe --master                  # UDP 27950
# or as a service: deploy/strafe-master.service
```

Game servers with `master host:port` in their config send a heartbeat every minute. The master **queries each server back** before listing it, so only real, reachable STRAFE servers appear, and nobody can list someone else's address. Servers drop off three minutes after their last heartbeat. Clients get the list from the master and ping every server themselves, which is also when official badges are checked. Community servers can use your master too: they just won't get the badge.

## The anticheat

Clients only ever send inputs; the server simulates everything, so things like teleporting, flying, infinite ammo or firing faster than the gun allows aren't possible to begin with. On top of that, every server runs:

| Check | What it does |
|---|---|
| **Speedhack** | One command per server tick per player (with a few banked for network hiccups). Sending commands faster does nothing; a flood is counted and flagged. |
| **Bad input** | Commands with NaN or absurd values are dropped and counted. |
| **Wallhack** | Enemies you can't see (line of sight from your eyes, with a little lead for movement and latency) and aren't close enough to hear (14 m) are sent *without a position*. A wallhack has nothing to show. Dead players in team rounds see what their living teammates see. |
| **Aimbot** | Kills right after the view snaps 40+ degrees in three commands (~47 ms), and implausible headshot ratios (88%+ over 25 hitscan kills), are tracked per player. |
| **Bans** | `ban <name \| #id \| ip> [minutes] [reason]`, `unban <ip>`, `bans`. Stored in `bans.txt` (by IP). Banned players are refused with the reason and time left. |
| **Demos** | Every match is recorded (positions and aim ~21 times a second, plus every shot, hit and kill) for review. |

Flagged players are written to `anticheat.log` (and the server log); `flags` in the console lists them. With `anticheat_kick 1` (always on for official servers) a flagged player is removed and banned for an hour. Thresholds are deliberately conservative: false positives are worse than a cheater lasting a few more minutes, and demos let you decide on permanent bans yourself.

Settings: `anticheat 0/1` (default 1), `anticheat_kick 0/1`, `anticheat_log FILE`, `bans FILE`, `demos FOLDER`.

## Reviewing demos

```bash
strafe --demo demos/1796234207_velocity.dem
```

Tab / Q cycles through players and shows the match **through their eyes** (where they aimed, when they turned). F switches to a free camera (right-click to look, WASD + E/C to fly, Shift for speed). Space pauses, Left/Right seek 5 seconds, Up/Down change speed. The kill feed shows each kill with the weapon.

A demo is about 4 MB per 10-minute match with 8 players. Old demos aren't deleted automatically; a cron job like `find /opt/strafe/demos -mtime +14 -delete` keeps two weeks.

## What this can't do

No anticheat stops everything. Server-side checks can't see a player's screen, so subtle aim assistance that looks human, or a second person calling out positions, won't be caught automatically. That's what demos and bans are for. A client-side scanner would be easy to bypass in an open game and was left out on purpose.
