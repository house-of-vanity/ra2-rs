use super::*;
use crate::session::{Notice, Request};
use arena_net::session::Player;
use iroh::address_lookup::memory::MemoryLookup;
use std::{net::Ipv4Addr, thread, time::Instant};

fn settings() -> Settings {
    Settings {
        name: "Iroh room".into(),
        arena: "box".into(),
        mode: 3,
        minutes: 5,
        hazards: false,
        weight: None,
    }
}
fn manifest() -> Manifest {
    Manifest {
        protocol: arena_net::PROTOCOL,
        build: [1; 32],
        assets: [2; 32],
        physics: [3; 32],
    }
}
fn loopback() -> Builder {
    Endpoint::builder(presets::Minimal)
        .clear_ip_transports()
        .bind_addr((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .relay_mode(iroh::RelayMode::Disabled)
}
fn directory(net: &mainline::Testnet) -> Directory {
    let node = mainline::Dht::builder()
        .bootstrap(&net.bootstrap)
        .bind_address(Ipv4Addr::LOCALHOST)
        .port(0)
        .build()
        .unwrap();
    Directory::Test(node.as_async())
}

fn select_robot(game: &mut NativeGame, size: usize) {
    let slot = game.session.node.local.0 as u8;
    game.node()
        .request(Request::Select(
            Player {
                slot,
                computer: false,
                alias: format!("Player{slot}"),
                team: "Team".into(),
                bot_name: format!("BOT{slot}"),
                digest: [0; 32],
                size: 0,
                ready: false,
            },
            vec![slot + 1; size],
        ))
        .unwrap();
}

fn until(
    origin: Instant,
    games: &mut [&mut NativeGame],
    wait: Duration,
    done: impl Fn(&[&mut NativeGame]) -> bool,
) {
    let deadline = Instant::now() + wait;
    loop {
        let now = origin.elapsed().as_micros() as u64;
        for game in games.iter_mut() {
            game.poll(now).unwrap();
        }
        if done(games) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "session timed out: {:?}",
            games
                .iter()
                .map(|g| (
                    g.session.node.local,
                    g.session.node.stage,
                    g.session.node.players.len(),
                    g.publication
                ))
                .collect::<Vec<_>>()
        );
        thread::sleep(Duration::from_millis(3));
    }
}

#[test]
fn code_and_endpoint_join_same_match_and_a_collision_preserves_the_first_host() {
    let net = mainline::Testnet::builder(6).build().unwrap();
    let invite = HostInvite::generate();
    let id = invite.endpoint_id();
    let code = invite.code;
    let origin = Instant::now();
    let wait = Duration::from_secs(35);
    let mut host = NativeGame::start(
        settings(),
        manifest(),
        Role::Host(invite),
        loopback(),
        directory(&net),
    )
    .unwrap();
    // Start dialing before the host has finished its first DHT publication.
    let mut guest = NativeGame::start(
        settings(),
        manifest(),
        Role::Guest(JoinTarget::Code(code)),
        loopback(),
        directory(&net),
    )
    .unwrap();
    until(origin, &mut [&mut host, &mut guest], wait, |g| {
        g[0].publication == Some(Publication::Ready(code)) && g[1].session.node.players.len() == 2
    });
    assert!(guest.session.io.iroh.links.contains_key(&id));

    let mut collision = HostInvite::generate();
    collision.code = code;
    let mut other = NativeGame::start(
        settings(),
        manifest(),
        Role::Host(collision),
        loopback(),
        directory(&net),
    )
    .unwrap();
    until(
        origin,
        &mut [&mut host, &mut guest, &mut other],
        wait,
        |g| matches!(g[2].publication, Some(Publication::Ready(new)) if new != code),
    );
    let original = host
        .runtime
        .as_ref()
        .unwrap()
        .block_on(async { room::resolve(&directory(&net).open().await?, code).await })
        .unwrap();
    assert_eq!(original.id, id);
    let lookup = MemoryLookup::new();
    lookup.add_endpoint_info(original);

    // Full-ID dialing goes through iroh address lookup. No room code is available to this guest.
    let mut guest_id = NativeGame::start(
        settings(),
        manifest(),
        Role::Guest(JoinTarget::Endpoint(id)),
        loopback().address_lookup(lookup),
        directory(&net),
    )
    .unwrap();
    let mut games = [&mut host, &mut guest, &mut guest_id];
    until(origin, &mut games, wait, |g| {
        g.iter().all(|g| g.session.node.players.len() == 3)
    });
    for game in &mut games {
        select_robot(game, 16_000);
        // Guests can click as soon as they select a robot, before the host has its bytes.
        game.node().request(Request::Ready(true)).unwrap();
    }
    until(origin, &mut games, wait, |g| {
        g.iter()
            .all(|g| g.session.node.players.values().all(|p| p.ready))
            && g[0].session.node.can_start()
    });
    let slot = games[1].session.node.local.0 as u8;
    games[1].node().request(Request::Ready(false)).unwrap();
    until(origin, &mut games, wait, |g| {
        g.iter().all(|g| {
            g.session
                .node
                .players
                .values()
                .all(|p| p.ready == (p.slot != slot))
        })
    });
    assert!(!games[0].session.node.can_start());
    games[1].node().request(Request::Ready(true)).unwrap();
    until(origin, &mut games, wait, |g| {
        g.iter().all(|g| g.session.node.players[&slot].ready) && g[0].session.node.can_start()
    });
    games[0].node().request(Request::Start).unwrap();
    until(origin, &mut games, wait, |g| {
        g.iter().all(|g| g.session.node.stage == Stage::Loading)
    });
    let epoch = games[0].session.node.epoch;
    for game in &mut games {
        game.node().request(Request::Loaded(epoch)).unwrap();
    }
    until(origin, &mut games, wait, |g| {
        g.iter().all(|g| g.session.node.stage == Stage::Playing)
    });

    games[1]
        .node()
        .request(Request::Wiring(arena_net::session::Wiring {
            epoch,
            generation: 0,
            sequence: 1,
            levels: vec![255],
            edges: vec![1],
            redundant: vec![],
        }))
        .unwrap();
    let slot = games[1].session.node.local.0 as u8;
    until(origin, &mut games, wait, |g| {
        g[0].session.node.inputs.contains_key(&slot)
    });
}

#[test]
fn regenerating_a_live_room_preserves_connected_peers_and_endpoint_identity() {
    let net = mainline::Testnet::builder(6).build().unwrap();
    let mut invite = HostInvite::generate();
    let id = invite.endpoint_id();
    let origin = Instant::now();
    let wait = Duration::from_secs(35);
    let mut host = NativeGame::start(
        settings(),
        manifest(),
        Role::Host(invite.clone()),
        loopback(),
        directory(&net),
    )
    .unwrap();
    let mut guest = NativeGame::start(
        settings(),
        manifest(),
        Role::Guest(JoinTarget::Code(invite.code)),
        loopback(),
        directory(&net),
    )
    .unwrap();
    until(origin, &mut [&mut host, &mut guest], wait, |g| {
        g[0].session.node.players.len() == 2
    });
    until(origin, &mut [&mut host, &mut guest], wait, |g| {
        g[1].session.io.iroh.route(HOST).is_some()
    });
    let contact = guest.take_joined_contact().unwrap();
    assert_eq!(
        contact,
        Contact {
            id,
            code: invite.code
        }
    );
    let runtime = host.runtime.as_ref().unwrap();
    let lookup = runtime.block_on(async {
        let addr = room::resolve(&directory(&net).open().await.unwrap(), invite.code)
            .await
            .unwrap();
        let lookup = MemoryLookup::new();
        lookup.add_endpoint_info(addr);
        lookup
    });
    let probe_endpoint = runtime
        .block_on(loopback().address_lookup(lookup.clone()).bind())
        .unwrap();
    let probe = |host: &NativeGame, contact| {
        host.runtime.as_ref().unwrap().block_on(async {
            timeout(
                Duration::from_secs(5),
                browse::probe(probe_endpoint.clone(), contact),
            )
            .await
            .unwrap()
        })
    };
    // The browser receives the same lobby ID and host as LAN without consuming a slot.
    until(origin, &mut [&mut host, &mut guest], wait, |g| {
        g[0].listing.as_ref().unwrap().borrow().ad == g[0].session.advertisement()
    });
    assert_eq!(probe(&host, contact), host.session.advertisement());
    let previous = invite.code;
    invite.regenerate_code();
    assert_ne!(invite.code, previous);
    assert_eq!(invite.endpoint_id(), id);
    host.regenerate_code(invite.code).unwrap();
    until(origin, &mut [&mut host, &mut guest], wait, |g| {
        g[0].publication == Some(Publication::Ready(invite.code))
    });
    assert_eq!(guest.session.node.players.len(), 2);
    assert!(probe(&host, contact).is_none());
    let new_contact = Contact {
        id,
        code: invite.code,
    };
    assert!(probe(&host, new_contact).is_some());
    assert_eq!(
        invite.share_text().parse(),
        Ok(JoinTarget::Known(new_contact))
    );
    assert_eq!(guest.selected_path(HOST), IrohPath::Direct);
    assert_eq!(
        host.selected_path(guest.session.node.local),
        IrohPath::Direct
    );
    let mut newcomer = NativeGame::start(
        settings(),
        manifest(),
        Role::Guest(JoinTarget::Known(new_contact)),
        loopback().address_lookup(lookup),
        directory(&net),
    )
    .unwrap();
    until(
        origin,
        &mut [&mut host, &mut guest, &mut newcomer],
        wait,
        |g| g.iter().all(|g| g.session.node.players.len() == 3),
    );
    assert!(newcomer.session.io.iroh.links.contains_key(&id));
    let old_lobby = host.session.advertisement().unwrap().lobby_id;
    drop(newcomer);
    drop(guest);
    drop(probe_endpoint);
    drop(host);

    // Reopen a new lobby on a different socket with the same persisted invitation.
    let mut reopened = NativeGame::start(
        settings(),
        manifest(),
        Role::Host(invite.clone()),
        loopback(),
        directory(&net),
    )
    .unwrap();
    until(origin, &mut [&mut reopened], wait, |g| {
        g[0].publication == Some(Publication::Ready(invite.code))
    });
    let ad = reopened.runtime.as_ref().unwrap().block_on(async {
        let addr = room::resolve(&directory(&net).open().await.unwrap(), invite.code)
            .await
            .unwrap();
        let lookup = MemoryLookup::new();
        lookup.add_endpoint_info(addr);
        let browser = loopback().address_lookup(lookup).bind().await.unwrap();
        timeout(Duration::from_secs(8), browse::probe(browser, new_contact))
            .await
            .unwrap()
            .unwrap()
    });
    assert_eq!(ad.occupied, 1);
    assert_ne!(ad.lobby_id, old_lobby);
}

#[test]
#[ignore = "uses public Mainline DHT and the public iroh infrastructure"]
fn public_room_code_and_endpoint_id() {
    let invite = HostInvite::generate();
    let (code, id) = (invite.code, invite.endpoint_id());
    let origin = Instant::now();
    // Keep Mainline UDP enabled but remove all direct paths for game traffic.
    let start = |role| {
        NativeGame::start(
            settings(),
            manifest(),
            role,
            Endpoint::builder(presets::N0).clear_ip_transports(),
            Directory::Public,
        )
        .unwrap()
    };
    let mut host = start(Role::Host(invite));
    let mut by_code = start(Role::Guest(JoinTarget::Code(code)));
    let mut by_id = start(Role::Guest(JoinTarget::Endpoint(id)));
    let mut games = [&mut host, &mut by_code, &mut by_id];
    until(origin, &mut games, Duration::from_secs(115), |g| {
        g.iter().all(|g| g.session.node.players.len() == 3)
    });
    for guest in &games[1..] {
        assert_eq!(guest.selected_path(HOST), IrohPath::Relay);
        assert_eq!(
            games[0].selected_path(guest.session.node.local),
            IrohPath::Relay
        );
    }
    games[1]
        .node()
        .request(Request::Chat("Connected by code".into()))
        .unwrap();
    until(origin, &mut games, Duration::from_secs(10), |g| {
        g[2].session
            .node
            .notices
            .iter()
            .any(|n| matches!(n, Notice::Chat(_, text) if text == "Connected by code"))
    });
    // Only the guest joining by code changes its readiness. Each other lobby observes both edges.
    let slot = games[1].session.node.local.0 as u8;
    select_robot(games[1], 512);
    for ready in [true, false] {
        games[1].node().request(Request::Ready(ready)).unwrap();
        until(origin, &mut games, Duration::from_secs(15), |g| {
            g.iter().all(|g| {
                let p = &g.session.node.players[&slot];
                p.size == 512 && p.ready == ready
            })
        });
    }
}

#[test]
fn live_lan_lobby_accepts_iroh_guest_and_starts_one_match() {
    let origin = Instant::now();
    let wait = Duration::from_secs(35);
    let mut host = NativeGame::lan_host(settings(), manifest(), 0).unwrap();
    assert!(host.runtime.is_none());
    let port = host
        .session
        .io
        .lan
        .as_ref()
        .unwrap()
        .address()
        .unwrap()
        .port();
    let udp = UdpIo::bind(PeerId(1), (Ipv4Addr::LOCALHOST, 0).into()).unwrap();
    let mut lan = NativeGame::new(settings(), manifest(), PeerId(1), Some(udp)).unwrap();
    lan.session
        .set_remote(Address::Lan((Ipv4Addr::LOCALHOST, port).into()));
    until(origin, &mut [&mut host, &mut lan], wait, |games| {
        games
            .iter()
            .all(|game| game.session.node.players.len() == 2)
    });
    let slot = lan.session.node.local;
    assert!(host.uses_lan(slot));
    let net = mainline::Testnet::builder(6).build().unwrap();
    let invite = HostInvite::generate();
    let code = invite.code;
    host.start_transport(Role::Host(invite), loopback(), directory(&net))
        .unwrap();
    let mut guest = NativeGame::start(
        settings(),
        manifest(),
        Role::Guest(JoinTarget::Code(code)),
        loopback(),
        directory(&net),
    )
    .unwrap();
    let mut games = [&mut host, &mut lan, &mut guest];
    until(origin, &mut games, wait, |games| {
        games.iter().all(|g| g.session.node.players.len() == 3)
    });
    assert_eq!(games[1].session.node.local, slot);
    assert!(!games[0].uses_lan(games[2].session.node.local));
    for game in &mut games {
        select_robot(game, 16_000);
        game.node().request(Request::Ready(true)).unwrap();
    }
    until(origin, &mut games, wait, |g| g[0].session.node.can_start());
    games[0].node().request(Request::Start).unwrap();
    until(origin, &mut games, wait, |g| {
        g.iter()
            .all(|game| game.session.node.stage == Stage::Loading)
    });
    let epoch = games[0].session.node.epoch;
    for game in &mut games {
        game.node().request(Request::Loaded(epoch)).unwrap();
    }
    until(origin, &mut games, wait, |g| {
        g.iter()
            .all(|game| game.session.node.stage == Stage::Playing)
    });
}
