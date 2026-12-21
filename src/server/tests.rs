use super::*;
use crate::shared::map::ItemKind;
use crate::shared::movement::MoveConfig;
use crate::shared::player::buttons;

fn quiet_server(cfg: ServerConfig) -> Server {
    Server::new(ServerConfig { plugins: String::new(), ..cfg }, false).unwrap()
}

#[test]
fn bots_fight_and_score_kills() {
    let mut server = quiet_server(ServerConfig { bots: 6, bot_skill: 0.8, ..Default::default() });
    for _ in 0..TICK_RATE * 90 {
        server.tick();
    }
    let kills = server.total_kills();
    assert!(kills >= 3, "only {kills} kills in 90 s");
    for p in &server.players {
        assert!(p.state.mv.pos.y > -1.0, "{} at {:?}", p.name, p.state.mv.pos);
    }
}

#[test]
fn team_rounds_are_played_and_won() {
    let cfg = ServerConfig { bots: 6, bot_skill: 0.9, mode: GameMode::Rounds, freeze_time: 1.0, rounds_to_win: 30, ..Default::default() };
    let mut server = quiet_server(cfg);
    assert_eq!(server.team_count(Team::Red), 3);
    assert_eq!(server.team_count(Team::Blue), 3);
    let mut saw_freeze = false;
    for _ in 0..TICK_RATE * 240 {
        server.tick();
        if server.frozen() {
            saw_freeze = true;
            // Nobody moves during freeze time.
            assert!(server.players.iter().all(|p| p.state.mv.horizontal_speed() < 0.01));
        }
    }
    let decided = server.round.wins[0] + server.round.wins[1];
    assert!(saw_freeze);
    assert!(server.round.number >= 3, "only {} rounds", server.round.number);
    assert!(decided >= 2, "only {decided} rounds decided");
    // No team kills (friendly fire is off): every kill victim was an enemy, so
    // team scores add up to total kills.
    assert_eq!(server.team_scores[0] + server.team_scores[1], server.total_kills() as i32);
}

#[test]
fn team_deathmatch_counts_team_kills() {
    let cfg = ServerConfig { bots: 4, bot_skill: 0.9, mode: GameMode::TeamDeathmatch, ..Default::default() };
    let mut server = quiet_server(cfg);
    for _ in 0..TICK_RATE * 60 {
        server.tick();
    }
    assert!(server.team_scores[0] + server.team_scores[1] > 0);
}

/// Put two players on either side of the thin wallbang panel and rail them through it.
#[test]
fn railgun_wallbang_kills_through_thin_panel() {
    let mut server = quiet_server(ServerConfig::default());
    server.set_bot_count(2);
    for p in server.players.iter_mut() {
        p.protected = 0.0;
        p.bot = None; // freeze them in place
    }
    // Panel: box -12 0 -7 .. -11.8 2.6 -1
    server.players[0].state.mv.pos = Vec3::new(-16.0, 0.0, -4.0);
    server.players[1].state.mv.pos = Vec3::new(-8.0, 0.0, -4.0);
    let eye = server.players[0].state.mv.eye();
    let target = server.players[1].state.mv.eye();
    let shot = Shot { scoped: true, ..Shot::new(WeaponKind::Railgun, eye, (target - eye).normalize()) };
    server.fire(0, shot, server.tick as f32);
    assert!(!server.players[1].state.alive, "victim survived with {} hp", server.players[1].state.health);
    let wallbang = server.events.iter().any(|(_, _, e)| matches!(e, GameEvent::Kill { tricks: t, .. } if t & tricks::WALLBANG != 0));
    assert!(wallbang, "kill wasn't flagged as a wallbang");

    // The machinegun doesn't go through walls at all.
    server.players[1].state = PlayerState { alive: true, health: 100, mv: MoveState { pos: Vec3::new(-8.0, 0.0, -4.0), ..Default::default() }, ..Default::default() };
    let shot = Shot { weapon: WeaponKind::Machinegun, ..shot };
    server.fire(0, shot, server.tick as f32);
    assert_eq!(server.players[1].state.health, 100);
}

#[test]
fn no_friendly_fire_in_team_modes() {
    let mut server = quiet_server(ServerConfig { mode: GameMode::TeamDeathmatch, ..Default::default() });
    server.set_bot_count(2);
    let team = server.players[0].team;
    server.players[1].team = team;
    for p in server.players.iter_mut() {
        p.protected = 0.0;
        p.bot = None;
    }
    server.players[0].state.mv.pos = Vec3::new(20.0, 0.0, 20.0);
    server.players[1].state.mv.pos = Vec3::new(24.0, 0.0, 20.0);
    let eye = server.players[0].state.mv.eye();
    let dir = (server.players[1].state.mv.pos + Vec3::Y - eye).normalize();
    server.fire(0, Shot::new(WeaponKind::Railgun, eye, dir), server.tick as f32);
    assert_eq!(server.players[1].state.health, 100);
}

#[test]
fn lava_burns_players_to_death() {
    let mut server = quiet_server(ServerConfig::default());
    server.set_bot_count(1);
    server.players[0].bot = None;
    let (lo, hi) = server.map.lava[0];
    let mid = (lo + hi) * 0.5;
    server.players[0].state.mv.pos = Vec3::new(mid.x, lo.y, mid.z);
    for _ in 0..TICK_RATE * 2 {
        server.apply_lava();
    }
    assert!(server.players[0].state.health < 30, "health {}", server.players[0].state.health);
    for _ in 0..TICK_RATE * 2 {
        server.apply_lava();
    }
    assert!(!server.players[0].state.alive);
    assert!(server.events.iter().any(|(_, _, e)| matches!(e, GameEvent::Died { .. })));
}

/// Two frozen players on open floor (no bots thinking), for weapon tests.
fn duel() -> Server {
    let mut server = quiet_server(ServerConfig::default());
    server.set_bot_count(2);
    for p in server.players.iter_mut() {
        p.protected = 0.0;
        p.bot = None;
    }
    server.players[0].state.mv.pos = Vec3::new(-20.0, 0.0, 30.0);
    server.players[1].state.mv.pos = Vec3::new(-14.0, 0.0, 30.0);
    server
}

fn shot_at(server: &Server, from: usize, target: Vec3, weapon: WeaponKind, alt: bool) -> Shot {
    let eye = server.players[from].state.mv.eye();
    Shot { alt, ..Shot::new(weapon, eye, (target - eye).normalize()) }
}

#[test]
fn shotgun_shreds_up_close() {
    let mut server = duel();
    server.players[1].state.mv.pos = Vec3::new(-17.0, 0.0, 30.0);
    let target = server.players[1].state.mv.pos + Vec3::Y * 1.0;
    let shot = Shot { seed: 5, ..shot_at(&server, 0, target, WeaponKind::Shotgun, false) };
    server.fire(0, shot, server.tick as f32);
    let hp = server.players[1].state.health;
    assert!(hp <= 40, "point-blank blast left {hp} hp");
    let pellets = server.events.iter().find_map(|(_, _, e)| match e {
        GameEvent::Pellets { ends, .. } => Some(ends.len()),
        _ => None,
    });
    assert_eq!(pellets, Some(14));
}

#[test]
fn charged_hammer_smashes_and_launches() {
    let mut server = duel();
    server.players[1].state.mv.pos = Vec3::new(-18.6, 0.0, 30.0);
    let target = server.players[1].state.mv.pos + Vec3::Y * 1.0;
    let weak = Shot { power: 0.0, ..shot_at(&server, 0, target, WeaponKind::Hammer, false) };
    server.fire(0, weak, server.tick as f32);
    let hp = server.players[1].state.health;
    assert!((60..=70).contains(&hp), "tap did {hp}");
    assert!(server.players[1].state.mv.vel.length() > 3.0, "victim got knocked back");
    server.players[1].state.mv.vel = Vec3::ZERO;
    server.fire(0, shot_at(&server, 0, target, WeaponKind::Hammer, false), server.tick as f32);
    assert!(!server.players[1].state.alive, "full charge kills");
    let smashed = server.events.iter().any(|(_, _, e)| matches!(e, GameEvent::Kill { tricks: t, .. } if t & tricks::SMASH != 0));
    assert!(smashed);

    // Hammer jump: smash the floor at full charge and fly.
    let mut ps = server.players[0].state;
    ps.mv.on_ground = true;
    ps.mv.vel = Vec3::ZERO;
    assert!(crate::shared::player::hammer_jump(&mut ps, Vec3::new(0.0, -1.0, 0.0), 1.0, &server.map.world));
    assert!(ps.mv.vel.y > 8.0 && !ps.mv.on_ground, "{:?}", ps.mv.vel);
}

#[test]
fn flak_and_rocket_fan_launch_several() {
    let mut server = duel();
    let target = server.players[1].state.mv.pos + Vec3::Y * 1.0;
    server.fire(0, shot_at(&server, 0, target, WeaponKind::Flak, false), server.tick as f32);
    assert_eq!(server.projectiles.len(), 8);
    for _ in 0..TICK_RATE * 3 / 2 {
        server.step_projectiles();
    }
    let hp = server.players[1].state.health;
    assert!(hp < 60, "most flak chunks should hit at 6 m, left {hp}");
    assert!(server.projectiles.is_empty(), "chunks fizzle out");

    server.fire(0, shot_at(&server, 0, target + Vec3::Y * 5.0, WeaponKind::Rocket, true), server.tick as f32);
    assert_eq!(server.projectiles.len(), 3, "rocket fan");
    let launches = server.events.iter().filter(|(_, _, e)| matches!(e, GameEvent::Launch { .. })).count();
    assert_eq!(launches, 2, "one launch event per trigger pull");
}

#[test]
fn rocket_direct_hit_kills() {
    let mut server = duel();
    let target = server.players[1].state.mv.pos + Vec3::Y * 1.0;
    let shot = shot_at(&server, 0, target, WeaponKind::Rocket, false);
    server.fire(0, shot, server.tick as f32);
    for _ in 0..TICK_RATE {
        server.step_projectiles();
    }
    assert!(!server.players[1].state.alive, "hp {}", server.players[1].state.health);
    assert!(server.events.iter().any(|(_, _, e)| matches!(e, GameEvent::Explosion { .. })));
    assert!(server.events.iter().any(|(_, _, e)| matches!(e, GameEvent::Kill { tricks: t, .. } if t & tricks::DIRECT != 0)));
}

#[test]
fn rocket_jump_launches_the_shooter() {
    let mut server = duel();
    let feet = server.players[0].state.mv.pos;
    let shot = shot_at(&server, 0, feet + Vec3::new(0.0, 0.0, -0.3), WeaponKind::Rocket, false);
    server.fire(0, shot, server.tick as f32);
    for _ in 0..10 {
        server.step_projectiles();
    }
    let p = &server.players[0];
    assert!(p.state.alive, "rocket jump killed the shooter");
    assert!(p.state.mv.vel.y > 5.0, "upward velocity {}", p.state.mv.vel.y);
    assert!(p.state.health < 100 && p.state.health > 50, "self damage {}", p.state.health);
}

#[test]
fn translocator_teleports_and_telefrags() {
    use crate::shared::player::{buttons, UserCmd};
    let mut server = duel();
    // The thrower is a "human" sending commands; the translocator is in hand.
    server.players[0].state.weapon.current = WeaponKind::Translocator;
    let mut seq = 0;
    let mut send = |server: &mut Server, b: u8, ticks: u32| {
        for _ in 0..ticks {
            seq += 1;
            // Face the victim (+X) and look slightly down.
            let cmd = UserCmd { seq, yaw: std::f32::consts::FRAC_PI_2, pitch: -0.12, buttons: b, ..Default::default() };
            server.players[0].pending.push_back(cmd);
            server.tick();
        }
    };
    // Throw: the disc flies far (UT style) and comes to rest.
    send(&mut server, buttons::ATTACK, 1);
    send(&mut server, 0, TICK_RATE * 3);
    let disc = server.players[0].state.disc.expect("disc out");
    let thrower = server.players[0].state.mv.pos;
    let range = Vec3::new(disc.pos.x - thrower.x, 0.0, disc.pos.z - thrower.z).length();
    assert!(range > 12.0, "disc only went {range} m");
    // Left click again: recall. Then throw again.
    send(&mut server, buttons::ATTACK, 1);
    assert!(server.players[0].state.disc.is_none(), "recalled");
    send(&mut server, 0, 20);
    send(&mut server, buttons::ATTACK, 1);
    send(&mut server, 0, TICK_RATE * 3);
    let disc = server.players[0].state.disc.expect("disc out again").pos;
    // Move the victim onto the disc, then right click: teleport and telefrag.
    server.players[1].state.mv.pos = Vec3::new(disc.x, 0.0, disc.z);
    send(&mut server, buttons::ALT, 1);
    let me = server.players[0].state.mv.pos;
    assert!(Vec3::new(me.x, 0.0, me.z).distance(Vec3::new(disc.x, 0.0, disc.z)) < 0.2, "didn't teleport: {me}");
    assert!(server.players[0].state.disc.is_none());
    assert!(!server.players[1].state.alive, "no telefrag");
    assert!(server.events.iter().any(|(_, _, e)| matches!(e, GameEvent::Kill { tricks: t, .. } if t & tricks::TELEFRAG != 0)));
}

#[test]
fn translocating_mid_air_keeps_momentum() {
    use crate::shared::map::{Map, DEFAULT_MAP};
    use crate::shared::player::{buttons, simulate, PlayerState, UserCmd};
    let map = Map::parse(DEFAULT_MAP).unwrap();
    let cfg = MoveConfig::default();
    let mut ps = PlayerState { alive: true, mv: MoveState { pos: Vec3::new(-20.0, 0.0, 30.0), ..Default::default() }, ..Default::default() };
    ps.weapon.current = WeaponKind::Translocator;
    let cmd = |seq, b| UserCmd { seq, yaw: std::f32::consts::FRAC_PI_2, buttons: b, ..Default::default() };
    simulate(1, &mut ps, &cmd(1, buttons::ATTACK), &cfg, &map, TICK_DT);
    for s in 2..12 {
        simulate(1, &mut ps, &cmd(s, 0), &cfg, &map, TICK_DT);
    }
    let flying = ps.disc.expect("disc");
    assert!(!flying.resting);
    // Right click while the disc is still in the air.
    ps.mv.vel = Vec3::new(5.0, -3.0, 0.0);
    let ev = simulate(1, &mut ps, &cmd(12, buttons::ALT), &cfg, &map, TICK_DT);
    let (_, to) = ev.translocated.expect("teleported mid-flight");
    assert!(to.distance(flying.pos) < 1.5 && ps.mv.vel.x > 4.0 && ps.mv.vel.y >= 0.0, "{:?}", ps.mv.vel);
}

#[test]
fn shock_combo_detonates_the_ball() {
    let mut server = duel();
    server.players[1].state.health = 100;
    // Fire a slow ball toward the victim, then beam it near them.
    let target = server.players[1].state.mv.pos + Vec3::Y * 1.0;
    let ball = shot_at(&server, 0, target, WeaponKind::Shock, true);
    server.fire(0, ball, server.tick as f32);
    for _ in 0..(TICK_RATE as f32 * 0.32) as usize {
        server.step_projectiles();
    }
    let ball_pos = server.projectiles[0].s.pos;
    let beam = shot_at(&server, 0, ball_pos, WeaponKind::Shock, false);
    server.fire(0, beam, server.tick as f32);
    assert!(server.events.iter().any(|(_, _, e)| matches!(e, GameEvent::Explosion { combo: true, .. })));
    assert!(!server.players[1].state.alive, "combo should kill, hp {}", server.players[1].state.health);
    assert!(server.events.iter().any(|(_, _, e)| matches!(e, GameEvent::Kill { tricks: t, .. } if t & tricks::COMBO != 0)));
}

#[test]
fn grenades_bounce_then_explode() {
    let mut server = duel();
    let shot = shot_at(&server, 0, server.players[0].state.mv.pos + Vec3::new(0.0, 0.5, -8.0), WeaponKind::Grenade, false);
    server.fire(0, shot, server.tick as f32);
    for _ in 0..TICK_RATE {
        server.step_projectiles();
    }
    assert_eq!(server.projectiles.len(), 1, "grenade should still be bouncing");
    for _ in 0..TICK_RATE * 2 {
        server.step_projectiles();
    }
    assert!(server.projectiles.is_empty(), "fuse should have run out");
}

#[test]
fn arena_loadout_and_weapon_pickups() {
    let mut server = duel();
    for i in 0..2 {
        server.respawn(i);
        server.players[i].protected = 0.0;
    }
    let ws = server.players[0].state.weapon;
    assert!(ws.owns(WeaponKind::Machinegun) && ws.owns(WeaponKind::Hammer) && ws.owns(WeaponKind::Translocator));
    assert!(!ws.owns(WeaponKind::Rocket), "rockets are a pickup");
    let k = server.map.items.iter().position(|it| it.kind == ItemKind::Weapon(WeaponKind::Rocket)).unwrap();
    server.players[0].state.mv.pos = server.map.items[k].pos;
    server.update_items();
    let ws = server.players[0].state.weapon;
    assert!(ws.owns(WeaponKind::Rocket) && ws.current == WeaponKind::Rocket);
    assert!(server.items[k] > 0.0, "item should be taken");
    for _ in 0..TICK_RATE * 16 {
        server.update_items();
    }
    // Back after its respawn time (player full on rockets, so it stays).
    assert_eq!(server.items[k], 0.0);
}

#[test]
fn mega_health_overheals_then_wears_off() {
    let mut server = duel();
    let k = server.map.items.iter().position(|it| it.kind == ItemKind::Mega).unwrap();
    server.players[0].state.mv.pos = server.map.items[k].pos;
    server.update_items();
    assert_eq!(server.players[0].state.health, 200);
    server.players[0].state.mv.pos = Vec3::new(-20.0, 0.0, 30.0);
    for _ in 0..TICK_RATE * 10 {
        server.update_items();
    }
    assert!((189..=191).contains(&server.players[0].state.health), "{}", server.players[0].state.health);
}

#[test]
fn plugins_hook_into_the_server() {
    let mut server = duel();
    let mut p = Plugins::new().unwrap();
    p.load_source(
        "test.lua",
        r#"
        strafe.on("damage", function(a, v, dmg, weapon) return dmg * 2 end)
        strafe.on("kill", function(k, v, weapon, tricks) strafe.add_score(k.id, 1000) end)
        strafe.on("command", function(line) if line == "hello" then return "hi from lua" end end)
        "#,
    )
    .unwrap();
    server.plugins = Some(p);
    // A 9-damage machinegun body shot becomes 18.
    let target = server.players[1].state.mv.pos + Vec3::Y * 1.0;
    let shot = shot_at(&server, 0, target, WeaponKind::Machinegun, false);
    server.fire(0, shot, server.tick as f32);
    let hp = server.players[1].state.health;
    assert_eq!(hp, 82, "damage hook didn't double");
    server.players[1].state.health = 10;
    server.fire(0, shot, server.tick as f32);
    assert!(!server.players[1].state.alive);
    assert!(server.players[0].score >= 1100, "kill hook score {}", server.players[0].score);
    assert_eq!(server.command("hello"), "hi from lua");
}

#[test]
fn movement_changes_are_sent_to_clients() {
    let (mut server, addr, mut sock) = local_server(ServerConfig::default());
    sock.send(addr, &ClientMsg::Connect { version: PROTOCOL_VERSION, name: "t".into(), password: String::new(), nonce: 0 }).unwrap();
    for _ in 0..10 {
        pump(&mut server, &mut sock);
    }
    server.command("set gravity 8");
    let mut got = None;
    for _ in 0..10 {
        for m in pump(&mut server, &mut sock) {
            if let ServerMsg::MoveConfig(cfg) = m {
                got = Some(cfg.gravity);
            }
        }
    }
    assert_eq!(got, Some(8.0));
}

#[test]
fn admin_commands() {
    let mut server = quiet_server(ServerConfig::default());
    assert!(server.command("bots 3").contains('3'));
    assert_eq!(server.players.len(), 3);
    assert!(server.command("status").contains("Fragbot"));
    assert!(server.command("mode rounds").contains("Rounds"));
    assert_eq!(server.cfg.mode, GameMode::Rounds);
    assert!(server.players.iter().all(|p| p.team != Team::None));
    assert!(server.command("kick Fragbot").contains("kicked"));
    assert_eq!(server.players.len(), 2);
    assert!(server.command("set airaccel 12").contains("12"));
    assert_eq!(server.cfg.move_cfg.air_accelerate, 12.0);
    assert!(server.command("map default").contains("Velocity"));
    assert!(server.command("bogus").contains("unknown"));
    server.command("quit");
    assert!(server.quit);
}

fn pump(server: &mut Server, sock: &mut NetSocket) -> Vec<ServerMsg> {
    server.tick();
    std::thread::sleep(Duration::from_millis(1));
    let mut out = Vec::new();
    while let Some((_, m)) = sock.recv::<ServerMsg>() {
        out.push(m);
    }
    out
}

fn local_server(cfg: ServerConfig) -> (Server, SocketAddr, NetSocket) {
    let server = Server::new(ServerConfig { port: 0, plugins: String::new(), ..cfg }, true).unwrap();
    let addr = SocketAddr::from(([127, 0, 0, 1], server.local_addr().unwrap().port()));
    let sock = NetSocket::bind("127.0.0.1:0", PROTOCOL_ID).unwrap();
    (server, addr, sock)
}

#[test]
fn browser_query_and_password() {
    let cfg = ServerConfig { name: "Test Server".into(), password: "hunter2".into(), bots: 2, ..Default::default() };
    let (mut server, addr, mut sock) = local_server(cfg);
    sock.send(addr, &ClientMsg::Query { nonce: 77 }).unwrap();
    sock.send(addr, &ClientMsg::Connect { version: PROTOCOL_VERSION, name: "x".into(), password: "wrong".into(), nonce: 0 }).unwrap();
    let mut info = None;
    let mut rejected = None;
    for _ in 0..20 {
        for m in pump(&mut server, &mut sock) {
            match m {
                ServerMsg::Info(i) => info = Some(i),
                ServerMsg::Reject { reason } => rejected = Some(reason),
                _ => {}
            }
        }
    }
    let info = info.expect("no info reply");
    assert_eq!((info.nonce, info.name.as_str(), info.bots, info.players, info.password), (77, "Test Server", 2, 0, true));
    assert_eq!(rejected.as_deref(), Some("wrong password"));
    assert_eq!(server.humans(), 0);
}

/// A fake client talks to a real server over localhost UDP and checks that
/// its own prediction matches the server bit-for-bit.
#[test]
fn networked_prediction_matches_server() {
    let (mut server, addr, mut sock) = local_server(ServerConfig { bots: 2, ..Default::default() });
    sock.send(addr, &ClientMsg::Connect { version: PROTOCOL_VERSION, name: "tester".into(), password: String::new(), nonce: 0 }).unwrap();

    let mut my_id = 0;
    let mut map = None;
    for _ in 0..50 {
        for m in pump(&mut server, &mut sock) {
            if let ServerMsg::Welcome { id, map: src, .. } = m {
                my_id = id;
                map = Some(Map::parse(&src).unwrap());
            }
        }
        if map.is_some() {
            break;
        }
    }
    let map = map.expect("no welcome");
    assert_eq!(server.player_count(), 3);

    let mut state = None;
    for _ in 0..50 {
        for m in pump(&mut server, &mut sock) {
            if let ServerMsg::Snapshot(s) = m {
                state = s.you.map(|y| y.state);
            }
        }
        if state.is_some() {
            break;
        }
    }
    let mut predicted = state.expect("no snapshot");
    let move_cfg = MoveConfig::default();
    let mut cmds = Vec::new();
    for seq in 1..=200u32 {
        let mut b = 0;
        if seq % 40 < 20 {
            b |= buttons::JUMP;
        }
        if seq % 30 == 0 {
            b |= buttons::ATTACK;
        }
        let cmd = UserCmd {
            seq,
            forward: 1,
            side: if seq % 50 < 25 { 1 } else { -1 },
            yaw: predicted.yaw + seq as f32 * 0.01,
            buttons: b,
            ..Default::default()
        };
        simulate(my_id, &mut predicted, &cmd, &move_cfg, &map, TICK_DT);
        cmds.push(cmd);
        let recent: Vec<UserCmd> = cmds.iter().rev().take(4).rev().copied().collect();
        sock.send(addr, &ClientMsg::Input { cmds: recent, ack_event: 0, client_time: 0.0, rtt_ms: 0 }).unwrap();
        let _ = pump(&mut server, &mut sock);
    }
    let mut last = None;
    for _ in 0..20 {
        for m in pump(&mut server, &mut sock) {
            if let ServerMsg::Snapshot(s) = m {
                last = s.you;
            }
        }
    }
    let own = last.unwrap();
    assert_eq!(own.last_cmd, 200);
    if own.state.alive {
        assert_eq!(own.state.mv, predicted.mv, "prediction diverged from server");
        assert_eq!(own.state.weapon.mags, predicted.weapon.mags);
        assert!(predicted.mv.pos.distance(state.unwrap().mv.pos) > 1.0, "didn't move");
    }
}

#[test]
fn rewind_interpolates_history() {
    let mut server = quiet_server(ServerConfig { bots: 1, ..Default::default() });
    server.history.clear();
    server.history.push_back((10, vec![(1, Vec3::ZERO, false, true)]));
    server.history.push_back((11, vec![(1, Vec3::new(1.0, 0.0, 0.0), false, true)]));
    server.tick = 11;
    let r = server.rewind(10.25);
    assert!((r[0].1.x - 0.25).abs() < 1e-5);
}

#[test]
fn first_blood_multi_kills_and_sprees_are_announced() {
    use crate::shared::protocol::Announcement;
    let mut server = duel();
    let target = server.players[1].state.mv.pos + Vec3::Y * 1.0;
    let rail = shot_at(&server, 0, target, WeaponKind::Railgun, false);
    for _ in 0..5 {
        server.players[1].state.alive = true;
        server.players[1].state.health = 10;
        server.players[1].protected = 0.0;
        server.fire(0, rail, server.tick as f32);
        server.tick += 1;
    }
    let me = server.players[0].id;
    let announced: Vec<Announcement> = server
        .events
        .iter()
        .filter_map(|(_, _, e)| match e {
            GameEvent::Announce { player, what } if *player == me => Some(*what),
            _ => None,
        })
        .collect();
    assert_eq!(announced[0], Announcement::FirstBlood);
    assert!(announced.contains(&Announcement::Multi(2)) && announced.contains(&Announcement::Multi(5)));
    assert!(announced.contains(&Announcement::Spree(5)));
    assert_eq!(Announcement::Multi(3).title(), "MULTI KILL");
}

#[test]
fn armor_soaks_two_thirds_and_is_picked_up() {
    let mut server = duel();
    let k = server.map.items.iter().position(|it| it.kind == ItemKind::HeavyArmor).unwrap();
    server.players[1].state.mv.pos = server.map.items[k].pos;
    server.update_items();
    assert_eq!(server.players[1].state.armor, 100);
    server.players[1].state.mv.pos = Vec3::new(-14.0, 0.0, 30.0);
    // A 90-damage hit: armor takes 60, health 30.
    assert_eq!(server.players[1].state.take_damage(90), 90);
    assert_eq!((server.players[1].state.health, server.players[1].state.armor), (70, 40));
    // Armor runs out: the rest goes to health.
    server.players[1].state.take_damage(90);
    assert_eq!((server.players[1].state.health, server.players[1].state.armor), (20, 0));
}

#[test]
fn jump_pad_and_teleporter_carry_players() {
    use crate::shared::map::{Map, DEFAULT_MAP};
    use crate::shared::player::{simulate, PlayerState, UserCmd};
    let map = Map::parse(DEFAULT_MAP).unwrap();
    let cfg = crate::shared::movement::MoveConfig::default();
    let run = |start: Vec3, ticks: u32| {
        let mut ps = PlayerState { alive: true, mv: MoveState { pos: start, ..Default::default() }, ..Default::default() };
        let mut events = Vec::new();
        for seq in 1..=ticks {
            let cmd = UserCmd { seq, ..Default::default() };
            let ev = simulate(1, &mut ps, &cmd, &cfg, &map, TICK_DT);
            events.push((ev.pad, ev.teleported));
        }
        (ps, events)
    };
    // The pad launches you onto the north catwalk (top at y = 3).
    let pad = map.pads[0];
    let (ps, events) = run((pad.min + pad.max) * 0.5 - Vec3::Y * 0.1, TICK_RATE * 2);
    assert_eq!(events.iter().filter(|e| e.0).count(), 1, "one pad event");
    assert!(ps.mv.on_ground && (ps.mv.pos.y - 3.0).abs() < 0.05, "landed at {}", ps.mv.pos);
    // Walking into the teleporter puts you on the sniper nest facing east.
    let t = map.teleports[0];
    let (ps, events) = run((t.min + t.max) * 0.5 - Vec3::Y * 1.0, 1);
    let (_, to, yaw) = events[0].1.expect("teleported");
    assert!(ps.mv.pos.distance(t.dest) < 0.1 && to == t.dest);
    assert!((yaw - 90f32.to_radians()).abs() < 1e-4);
}

#[test]
fn foundry_pads_reach_the_furnace() {
    use crate::shared::map::{map_source, Map};
    use crate::shared::player::{simulate, PlayerState, UserCmd};
    let map = Map::parse(&map_source("foundry").unwrap()).unwrap();
    let cfg = crate::shared::movement::MoveConfig::default();
    assert_eq!(map.pads.len(), 2);
    for pad in &map.pads {
        let start = Vec3::new((pad.min.x + pad.max.x) * 0.5, 0.0, (pad.min.z + pad.max.z) * 0.5);
        let mut ps = PlayerState { alive: true, mv: MoveState { pos: start, ..Default::default() }, ..Default::default() };
        for seq in 1..=TICK_RATE * 2 {
            simulate(1, &mut ps, &UserCmd { seq, ..Default::default() }, &cfg, &map, TICK_DT);
        }
        assert!(ps.mv.on_ground && (ps.mv.pos.y - 3.3).abs() < 0.05, "landed at {}", ps.mv.pos);
    }
}

#[test]
fn bots_cross_lava_on_a_bridge() {
    use crate::server::bots::lava_detour;
    use crate::shared::map::{map_source, Map};
    let map = Map::parse(&map_source("foundry").unwrap()).unwrap();
    // Straight across the channel: go via a bridge (x near +-14.5), entering from the north.
    let [near, far] = lava_detour(&map, Vec3::new(-2.0, 0.0, -12.0), Vec3::new(-3.0, 0.0, 12.0)).expect("detour");
    assert!((near.x.abs() - 14.5).abs() < 2.6 && near.z < -2.5 && far.z > 2.5, "{near} {far}");
    // Same side of the channel: no detour.
    assert!(lava_detour(&map, Vec3::new(-2.0, 0.0, -12.0), Vec3::new(10.0, 0.0, -20.0)).is_none());
}

#[test]
fn bots_fight_on_foundry_without_drowning_in_lava() {
    let cfg = ServerConfig { map_source: crate::shared::map::map_source("foundry").unwrap(), bots: 6, ..Default::default() };
    let mut server = quiet_server(cfg);
    server.set_bot_count(6);
    for _ in 0..TICK_RATE * 120 {
        server.tick();
    }
    let kills: u32 = server.players.iter().map(|p| p.kills as u32).sum();
    let lava = server.events.iter().filter(|(_, _, e)| matches!(e, GameEvent::Died { .. })).count();
    println!("foundry: {kills} kills, {lava} lava deaths");
    assert!(kills >= 5, "bots should fight: {kills} kills");
    assert!(lava * 3 <= kills as usize + 3, "too many lava deaths: {lava} vs {kills} kills");
}

#[test]
fn modded_server_sends_weapons_and_content() {
    let cfg = ServerConfig { mods: vec!["example".into()], map_name: Some("pit".into()), ..Default::default() };
    let (mut server, addr, mut sock) = local_server(cfg);
    assert_eq!(server.map.name, "The Pit");
    // The server thread uses the mod's weapons.
    assert_eq!(WeaponKind::Machinegun.def().name, "Pulse Rifle");
    sock.send(addr, &ClientMsg::Query { nonce: 1 }).unwrap();
    sock.send(addr, &ClientMsg::Connect { version: PROTOCOL_VERSION, name: "modder".into(), password: String::new(), nonce: 0 }).unwrap();
    let (mut weapons, mut content, mut mods) = (String::new(), Vec::new(), Vec::new());
    for _ in 0..20 {
        for m in pump(&mut server, &mut sock) {
            match m {
                ServerMsg::Welcome { weapons: w, content: c, .. } => (weapons, content) = (w, c),
                ServerMsg::Info(i) => mods = i.mods,
                _ => {}
            }
        }
    }
    assert!(weapons.contains("Pulse Rifle") && !content.is_empty());
    assert_eq!(mods, vec!["Example Mod 1.0".to_string()]);
    // Download every file and check it matches.
    let mut files: Vec<Vec<u8>> = content.iter().map(|c| vec![0; c.size as usize]).collect();
    for (i, c) in content.iter().enumerate() {
        for chunk in 0..(c.size as usize).div_ceil(1024) as u32 {
            sock.send(addr, &ClientMsg::Download { index: i as u16, chunk }).unwrap();
        }
        for _ in 0..10 {
            for m in pump(&mut server, &mut sock) {
                if let ServerMsg::Chunk { index, chunk, data } = m {
                    let start = chunk as usize * 1024;
                    files[index as usize][start..start + data.len()].copy_from_slice(&data);
                }
            }
        }
    }
    for (c, f) in content.iter().zip(&files) {
        assert_eq!(super::mods::content_hash(f), c.hash, "{} arrived intact", c.name);
    }
}

#[test]
fn mod_weapons_change_damage_and_fire_modes() {
    // Runs on its own thread so the modded table doesn't leak into other tests.
    std::thread::spawn(|| {
        let mut server = quiet_server(ServerConfig { mods: vec!["example".into()], ..Default::default() });
        server.set_bot_count(2);
        for p in server.players.iter_mut() {
            p.protected = 0.0;
            p.bot = None;
        }
        server.players[0].state.mv.pos = Vec3::new(-20.0, 0.0, 30.0);
        server.players[1].state.mv.pos = Vec3::new(-14.0, 0.0, 30.0);
        let target = server.players[1].state.mv.pos + Vec3::Y * 1.0;
        server.fire(0, shot_at(&server, 0, target, WeaponKind::Machinegun, false), server.tick as f32);
        assert_eq!(server.players[1].state.health, 86, "Pulse Rifle does 14");
        server.fire(0, shot_at(&server, 0, target + Vec3::Y * 4.0, WeaponKind::Grenade, false), server.tick as f32);
        assert_eq!(server.projectiles.len(), 3, "Cluster Launcher fires three");
    })
    .join()
    .unwrap();
    // This thread still has vanilla weapons.
    assert_eq!(WeaponKind::Machinegun.def().name, "Machinegun");
}

#[test]
fn speedhack_floods_are_throttled() {
    let mut server = duel();
    server.players[0].addr = Some("127.0.0.1:9".parse().unwrap()); // pretend human
    let start = server.players[0].state.mv.pos;
    // 200 commands of running forward arrive in one go.
    let cmds: Vec<UserCmd> = (1..=200).map(|seq| UserCmd { seq, forward: 1, yaw: std::f32::consts::FRAC_PI_2, ..Default::default() }).collect();
    server.players[0].pending.extend(cmds);
    server.tick();
    let moved = server.players[0].state.mv.pos.distance(start);
    // At most 32 queued and 8 run this tick: far less than 200 ticks of running.
    assert!(server.players[0].last_cmd <= 200 && moved < 1.0, "moved {moved} m in one tick");
    assert!(server.players[0].aim.overflow >= 168);
    // Garbage input is ignored.
    server.players[0].pending.push_back(UserCmd { seq: 999, yaw: f32::NAN, ..Default::default() });
    for _ in 0..40 {
        server.tick();
    }
    assert!(server.players[0].aim.invalid >= 1 && server.players[0].state.mv.pos.is_finite());
}

#[test]
fn enemies_behind_walls_are_not_sent() {
    let mut server = duel();
    server.players[0].addr = Some("127.0.0.1:9".parse().unwrap());
    // South of the north lane's wall vs. inside the lane: no line of sight, 15 m apart.
    server.players[0].state.mv.pos = Vec3::new(-20.0, 0.0, -20.0);
    server.players[1].state.mv.pos = Vec3::new(-20.0, 0.0, -35.0);
    assert!(server.visibility()[0][1], "enemy behind the wall should be hidden");
    // In the open: sent.
    server.players[1].state.mv.pos = Vec3::new(-20.0, 0.0, -2.0);
    assert!(!server.visibility()[0][1]);
    // Just seen: stays sent for a moment after ducking behind the wall (no flicker).
    server.players[1].state.mv.pos = Vec3::new(-20.0, 0.0, -35.0);
    assert!(!server.visibility()[0][1]);
    server.tick += anticheat::VISIBLE_HOLD_TICKS + 1;
    assert!(server.visibility()[0][1]);
    // Close enough to hear: always sent.
    server.players[1].state.mv.pos = Vec3::new(-20.0, 0.0, -29.5);
    assert!(!server.visibility()[0][1]);
}

#[test]
fn flagged_cheaters_are_kicked_and_banned() {
    let bans = std::env::temp_dir().join(format!("strafe-test-bans-{}.txt", std::process::id())).to_string_lossy().to_string();
    let mut server = quiet_server(ServerConfig { anticheat_kick: true, bans: bans.clone(), anticheat_log: String::new(), ..Default::default() });
    server.set_bot_count(2);
    let addr: SocketAddr = "10.1.2.3:27015".parse().unwrap();
    server.players[0].bot = None;
    server.players[0].addr = Some(addr);
    for k in 0..12 {
        for _ in 0..3 {
            server.players[0].aim.record_view(Vec3::NEG_Z);
        }
        server.players[0].aim.record_view(if k % 2 == 0 { Vec3::X } else { Vec3::NEG_X });
        server.players[0].aim.record_kill(true);
    }
    server.check_cheaters();
    assert!(server.players.iter().all(|p| p.addr != Some(addr)), "cheater removed");
    assert!(server.bans.check(addr.ip()).is_some_and(|b| b.reason.contains("anticheat")));
    let _ = std::fs::remove_file(bans);
}

#[test]
fn banned_players_cant_connect() {
    let bans = std::env::temp_dir().join(format!("strafe-test-bans2-{}.txt", std::process::id())).to_string_lossy().to_string();
    let (mut server, addr, mut sock) = local_server(ServerConfig { bans: bans.clone(), ..Default::default() });
    server.bans.add("127.0.0.1".parse().unwrap(), 30, "griefer", "griefing");
    sock.send(addr, &ClientMsg::Connect { version: PROTOCOL_VERSION, name: "griefer".into(), password: String::new(), nonce: 0 }).unwrap();
    let mut rejected = None;
    for _ in 0..20 {
        for m in pump(&mut server, &mut sock) {
            if let ServerMsg::Reject { reason } = m {
                rejected = Some(reason);
            }
        }
    }
    assert!(rejected.is_some_and(|r| r.contains("banned") && r.contains("griefing")));
    assert_eq!(server.command("unban 127.0.0.1"), "unbanned 127.0.0.1");
    let _ = std::fs::remove_file(bans);
}

#[test]
fn official_servers_prove_themselves_and_stay_vanilla() {
    use crate::shared::official::{generate_key, save_key, Certificate};
    let dir = std::env::temp_dir().join(format!("strafe-official-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let p = |f: &str| dir.join(f).to_string_lossy().to_string();
    let master = generate_key().unwrap();
    let server_key = generate_key().unwrap();
    save_key(&p("server.key"), &server_key).unwrap();
    let cert = Certificate::issue(&master, server_key.verifying_key().to_bytes(), "STRAFE Official #1", anticheat::now_unix() + 86_400);
    std::fs::write(p("server.cert"), cert.to_text()).unwrap();
    let official = ServerConfig { official_cert: p("server.cert"), official_key: p("server.key"), name: "whatever".into(), demos: p("demos"), ..Default::default() };

    let (mut server, addr, mut sock) = local_server(official.clone());
    assert_eq!(server.cfg.name, "STRAFE Official #1", "the certificate names the server");
    assert!(server.cfg.anticheat && server.cfg.anticheat_kick);
    sock.send(addr, &ClientMsg::Query { nonce: 31337 }).unwrap();
    let mut info = None;
    for _ in 0..20 {
        for m in pump(&mut server, &mut sock) {
            if let ServerMsg::Info(i) = m {
                info = Some(i);
            }
        }
    }
    let info = info.expect("info");
    let proof = info.official.expect("official proof");
    let trusted = [master.verifying_key().to_bytes()];
    assert!(proof.verify(&trusted, 31337, &info.name, anticheat::now_unix()));
    assert!(!proof.verify(&trusted, 31338, &info.name, anticheat::now_unix()), "can't be replayed for another nonce");

    // Locked to vanilla.
    assert!(server.command("set gravity 5").contains("locked"));
    assert!(server.command("set timelimit 300").contains("300"));
    assert!(Server::new(ServerConfig { mods: vec!["example".into()], port: 0, ..official.clone() }, false).is_err());
    // A certificate with someone else's key is refused.
    let other = generate_key().unwrap();
    std::fs::write(p("other.key"), format!("{}\n", crate::shared::official::to_hex(&other.to_bytes()))).unwrap();
    assert!(Server::new(ServerConfig { official_key: p("other.key"), port: 0, ..official }, false).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn master_server_lists_only_real_servers() {
    use super::master::Master;
    let mut master = Master::bind(0).unwrap();
    let maddr = SocketAddr::from(([127, 0, 0, 1], master.local_addr().unwrap().port()));
    // A real server registers itself.
    let (mut server, saddr, mut client) = local_server(ServerConfig { masters: vec![maddr.to_string()], ..Default::default() });
    server.cfg.port = saddr.port();
    for _ in 0..30 {
        server.tick(); // heartbeat on the first tick, then answers the master's probe
        master.poll();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(master.servers(), vec![saddr]);
    // A fake heartbeat for an address with no server never gets listed.
    let mut liar = NetSocket::bind("127.0.0.1:0", PROTOCOL_ID).unwrap();
    liar.send(maddr, &ClientMsg::Heartbeat { port: 1 }).unwrap();
    for _ in 0..20 {
        master.poll();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(master.servers().len(), 1);
    // Clients get the list.
    client.send(maddr, &ClientMsg::ListServers { nonce: 5 }).unwrap();
    let mut got = None;
    for _ in 0..20 {
        master.poll();
        std::thread::sleep(Duration::from_millis(2));
        while let Some((_, m)) = client.recv::<ServerMsg>() {
            if let ServerMsg::ServerList { nonce: 5, servers, .. } = m {
                got = Some(servers);
            }
        }
    }
    assert_eq!(got, Some(vec![saddr]));
}

#[test]
fn matches_are_recorded_as_demos() {
    let dir = std::env::temp_dir().join(format!("strafe-demos-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut server = quiet_server(ServerConfig { demos: dir.to_string_lossy().to_string(), bots: 4, ..Default::default() });
    server.set_bot_count(4);
    for _ in 0..TICK_RATE * 30 {
        server.tick();
    }
    assert!(server.command("demo").starts_with("recording"));
    let path = server.demo.as_ref().unwrap().path.clone();
    drop(server); // flushes
    let recs = crate::shared::demo::read_demo(&std::fs::read(&path).unwrap()).unwrap();
    use crate::shared::demo::DemoRecord;
    assert!(matches!(recs[0], DemoRecord::Header { .. }));
    let frames = recs.iter().filter(|r| matches!(r, DemoRecord::Frame { .. })).count();
    assert!((620..=650).contains(&frames), "{frames} frames for 30 s");
    assert!(recs.iter().any(|r| matches!(r, DemoRecord::Names(n) if n.len() == 4)));
    assert!(recs.iter().any(|r| matches!(r, DemoRecord::Event { event: GameEvent::Shot { .. } | GameEvent::Launch { .. }, .. })), "shots recorded");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bots_bunnyhop_to_get_around() {
    // A lone bot traveling should go faster than running speed by hopping.
    let mut server = quiet_server(ServerConfig { bot_skill: 0.8, ..Default::default() });
    server.set_bot_count(1);
    let max = server.cfg.move_cfg.max_speed;
    let (mut fast, mut total) = (0, 0);
    for _ in 0..TICK_RATE * 30 {
        server.tick();
        let p = &server.players[0];
        if p.state.alive {
            total += 1;
            if p.state.mv.horizontal_speed() > max * 1.05 {
                fast += 1;
            }
        }
    }
    assert!(fast * 5 > total, "faster than running {fast} of {total} ticks");
}

#[test]
fn hurt_bots_go_for_health_and_turn_on_attackers() {
    let mut server = duel();
    let bot_idx = 1;
    server.players[bot_idx].bot = Some(super::bots::Bot::new(7, 0.8));
    server.players[bot_idx].state.health = 20;
    let start = server.players[bot_idx].state.mv.pos;
    let health: Vec<Vec3> = server.map.items.iter().filter(|it| it.kind == ItemKind::Health || it.kind == ItemKind::Mega).map(|it| it.pos).collect();
    let nearest = |p: Vec3| health.iter().map(|h| h.distance(p)).fold(f32::INFINITY, f32::min);
    for _ in 0..TICK_RATE * 4 {
        server.tick();
    }
    let now = server.players[bot_idx].state.mv.pos;
    assert!(nearest(now) < nearest(start) - 3.0 || server.players[bot_idx].state.health > 20, "hurt bot didn't head for health");
    // Shot from behind a wall: it turns toward the shooter's position.
    let mut bot = super::bots::Bot::new(3, 0.8);
    bot.on_hurt(9, Vec3::new(10.0, 0.0, 0.0));
    let me = crate::shared::player::PlayerState { alive: true, health: 100, mv: MoveState { pos: Vec3::ZERO, ..Default::default() }, ..Default::default() };
    let mut cmd = Default::default();
    for _ in 0..40 {
        cmd = bot.think(1, crate::shared::rules::Team::None, &me, &[], &server.map, &server.cfg.move_cfg, &[]);
    }
    let cmd: UserCmd = cmd;
    let facing = crate::shared::weapons::view_dir(cmd.yaw, 0.0);
    assert!(facing.dot(Vec3::X) > 0.7, "should face the attacker, facing {facing}");
}

#[test]
#[ignore = "benchmark: cargo test --release bot_match_stats -- --ignored --nocapture"]
fn bot_match_stats() {
    for map in ["arena", "foundry", "skyway", "rampage", "overdrive"] {
        let mut server = quiet_server(ServerConfig { map_source: crate::shared::map::map_source(map).unwrap(), bots: 8, bot_skill: 0.5, ..Default::default() });
        server.set_bot_count(8);
        let (mut fast, mut alive) = (0u64, 0u64);
        for _ in 0..TICK_RATE * 120 {
            server.tick();
            for p in &server.players {
                if p.state.alive {
                    alive += 1;
                    fast += (p.state.mv.horizontal_speed() > server.cfg.move_cfg.max_speed * 1.05) as u64;
                }
            }
        }
        let kills: u32 = server.players.iter().map(|p| p.kills as u32).sum();
        let deaths: u32 = server.players.iter().map(|p| p.deaths as u32).sum();
        println!("{map}: {kills} kills, {} world deaths in 2 min, {:.0}% of the time faster than running", deaths.saturating_sub(kills), fast as f64 * 100.0 / alive as f64);
    }
}

#[test]
fn every_jump_pad_lands_somewhere_safe() {
    use crate::shared::map::{Map, BUILTIN_MAPS};
    use crate::shared::player::{simulate, PlayerState, UserCmd};
    let cfg = MoveConfig::default();
    for (name, src) in BUILTIN_MAPS {
        let map = Map::parse(src).unwrap();
        for pad in &map.pads {
            let start = Vec3::new((pad.min.x + pad.max.x) * 0.5, pad.min.y, (pad.min.z + pad.max.z) * 0.5);
            let mut ps = PlayerState { alive: true, mv: MoveState { pos: start, ..Default::default() }, ..Default::default() };
            let mut launched = false;
            for seq in 1..=TICK_RATE * 4 {
                let ev = simulate(1, &mut ps, &UserCmd { seq, ..Default::default() }, &cfg, &map, TICK_DT);
                launched |= ev.pad;
                if launched && seq > 20 && ps.mv.on_ground {
                    break;
                }
            }
            let p = ps.mv.pos;
            assert!(launched && ps.mv.on_ground, "{name}: pad at {start} never landed (at {p})");
            assert!(p.y > map.kill_y + 5.0, "{name}: pad at {start} throws you into the void ({p})");
            assert!(!map.in_lava(p), "{name}: pad at {start} lands in lava");
            let on_pad = map.pads.iter().any(|q| p.x > q.min.x - 0.4 && p.x < q.max.x + 0.4 && p.z > q.min.z - 0.4 && p.z < q.max.z + 0.4 && (p.y - q.min.y).abs() < 1.0);
            assert!(!on_pad, "{name}: pad at {start} lands on another pad at {p}");
            assert!(p.distance(start) > 3.0, "{name}: pad at {start} goes nowhere");
            if *name == "rampage" {
                assert!(p.y > 4.5, "rampage: deck pad at {start} lands at {p}, not on the deck");
            }
            if *name == "overdrive" {
                // Every Overdrive pad aims at a platform top: never at the void catchers below.
                assert!(p.y > -0.5, "overdrive: pad at {start} misses its platform and falls to {p}");
            }
        }
    }
    let rampage = Map::parse(&crate::shared::map::map_source("rampage").unwrap()).unwrap();
    assert_eq!(rampage.pads.len(), 2);
}
