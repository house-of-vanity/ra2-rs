//! Networking runs in real time on its own thread; loading arenas or pausing gameplay
//! cannot stop packet acknowledgements, discovery, heartbeat or connection timeouts.
use arena_net::{lobby::Manifest, session::*, *};
use arena_net_io::{
    ip::Connection,
    native::{Contact, ContactSearch, HostInvite, IrohPath, JoinTarget, NativeGame, Publication},
    session::{Node, Notice, Request},
    udp::{Advertisement, Discovery},
};
use std::{
    collections::BTreeMap,
    net::{Ipv4Addr, SocketAddr},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
pub enum Command {
    Host(Settings, Manifest, u16),
    Connect(Settings, Manifest, SocketAddr),
    PublishInvite(HostInvite),
    JoinIroh(Settings, Manifest, JoinTarget),
    Search(u64, Vec<Contact>),
    Game(Request),
    Stop,
    Regenerate(arena_net_io::native::RoomCode),
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct PeerStatus {
    pub rtt: Option<u64>,
    pub stale: bool,
    pub path: Option<IrohPath>,
}
impl PeerStatus {
    pub fn path_label(self) -> Option<&'static str> {
        self.path.map(|p| match p {
            IrohPath::Pending => "PATH ...",
            IrohPath::Direct => "DIRECT",
            IrohPath::Relay => "RELAY",
        })
    }
    pub fn ping(self) -> String {
        if self.stale {
            return "...".into();
        }
        self.rtt
            .map_or_else(|| "-- ms".into(), |us| format!("{} ms", us.div_ceil(1000)))
    }
}
pub(super) fn peer_status(
    latencies: Vec<(u8, Option<u64>, bool)>,
    path: impl Fn(PeerId) -> Option<IrohPath>,
) -> BTreeMap<u8, PeerStatus> {
    latencies
        .into_iter()
        .map(|(slot, rtt, stale)| {
            (
                slot,
                PeerStatus {
                    rtt,
                    stale,
                    path: path(PeerId(slot.into())),
                },
            )
        })
        .collect()
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Route {
    Lan(SocketAddr),
    Internet(Contact),
}

pub(super) enum Event {
    Game(Notice),
    Found(Route, Advertisement),
    /// Round trip of a LAN answer, in milliseconds, for the lobby with this id.
    Ping(u64, u32),
    Remember(Contact),
    SearchFinished(u64, Option<String>),
    Input(u8, Wiring),
    Stats(u64, u64, u64),
    Peers(BTreeMap<u8, PeerStatus>),
    Error(String),
    Publication(Publication),
    InviteFailed(String),
}
struct LanSearch {
    socket: Discovery,
    nonce: u64,
    started: Instant,
    next_probe: Duration,
    last_probe: Duration,
}
impl LanSearch {
    fn start(nonce: u64) -> std::io::Result<Self> {
        let socket = Discovery::bind(0)?;
        socket.search(DISCOVERY_PORT, nonce)?;
        Ok(Self {
            socket,
            nonce,
            started: Instant::now(),
            next_probe: Duration::from_secs(1),
            last_probe: Duration::ZERO,
        })
    }
    fn poll(&mut self, out: &mpsc::SyncSender<Event>) -> bool {
        let age = self.started.elapsed();
        for (addr, ad) in self.socket.results(self.nonce) {
            // Answers come back within milliseconds, so they belong to the latest probe.
            let ms = (age.saturating_sub(self.last_probe).as_secs_f32() * 1000.0).ceil() as u32;
            let _ = out.try_send(Event::Ping(ad.lobby_id, ms.max(1)));
            let _ = out.try_send(Event::Found(Route::Lan(addr), ad));
        }
        if age >= Duration::from_secs(3) {
            return true;
        }
        if age >= self.next_probe {
            // Repeat the broadcast so one lost UDP packet does not hide a lobby.
            let _ = self.socket.search(DISCOVERY_PORT, self.nonce);
            self.next_probe = age + Duration::from_secs(1);
            self.last_probe = age;
        }
        false
    }
}
struct Search {
    nonce: u64,
    lan: Option<LanSearch>,
    internet: Option<ContactSearch>,
    error: Option<String>,
}
impl Search {
    fn start(nonce: u64, contacts: Vec<Contact>) -> Self {
        let lan = LanSearch::start(nonce);
        let internet = if contacts.is_empty() {
            Ok(None)
        } else {
            ContactSearch::start(contacts).map(Some)
        };
        let error = match (&lan, &internet) {
            (Err(e), Err(_) | Ok(None)) => Some(e.to_string()),
            _ => None,
        };
        Self {
            nonce,
            lan: lan.ok(),
            internet: internet.ok().flatten(),
            error,
        }
    }
    fn poll(&mut self, out: &mpsc::SyncSender<Event>) -> bool {
        if self.lan.as_mut().is_some_and(|s| s.poll(out)) {
            self.lan = None;
        }
        if let Some(search) = &self.internet {
            loop {
                match search.results.try_recv() {
                    Ok((contact, mut ad)) => {
                        ad.nonce = self.nonce;
                        let _ = out.send(Event::Found(Route::Internet(contact), ad));
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.internet = None;
                        break;
                    }
                }
            }
        }
        if self.lan.is_none() && self.internet.is_none() {
            let _ = out.send(Event::SearchFinished(self.nonce, self.error.take()));
            return true;
        }
        false
    }
}

enum Game {
    Ip(Connection),
    Native(NativeGame),
}
impl Game {
    fn node(&mut self) -> &mut Node {
        match self {
            Self::Ip(c) => &mut c.node,
            Self::Native(c) => c.node(),
        }
    }
    fn poll(&mut self, now: u64) -> Result<()> {
        match self {
            Self::Ip(c) => c.poll(now),
            Self::Native(c) => c.poll(now),
        }
    }
}
pub struct Service {
    pub tx: mpsc::SyncSender<Command>,
    pub rx: std::sync::Mutex<mpsc::Receiver<Event>>,
}
impl Service {
    pub fn spawn() -> Self {
        let (tx, rx) = mpsc::sync_channel(256);
        let (out, events) = mpsc::sync_channel(512);
        thread::Builder::new()
            .name("arena-network".into())
            .spawn(move || {
                let origin = Instant::now();
                let mut connection: Option<Game> = None;
                let mut browser: Option<Search> = None;
                let mut last_stats = 0;
                let mut publication = None;
                loop {
                    let now = origin.elapsed().as_micros() as u64;
                    let mut stop = false;
                    for _ in 0..64 {
                        let command = match rx.try_recv() {
                            Ok(c) => c,
                            Err(mpsc::TryRecvError::Empty) => break,
                            Err(mpsc::TryRecvError::Disconnected) => {
                                stop = true;
                                break;
                            }
                        };
                        let opening = matches!(
                            &command,
                            Command::Host(..) | Command::Connect(..) | Command::JoinIroh(..)
                        );
                        let result: Result<()> = match command {
                            Command::Host(s, m, port) => {
                                browser = None;
                                NativeGame::lan_host(s, m, port)
                                    .map(|c| connection = Some(Game::Native(c)))
                            }
                            Command::Connect(s, m, a) => {
                                browser = None;
                                Connection::connect(s, m, a).map(|c| connection = Some(Game::Ip(c)))
                            }
                            Command::PublishInvite(invite) => {
                                let result = match &mut connection {
                                    Some(Game::Native(game)) => game.publish(invite),
                                    _ => Err(Error::Phase),
                                };
                                if let Err(e) = result {
                                    let _ = out.send(Event::InviteFailed(format!("{e:?}")));
                                }
                                Ok(())
                            }
                            Command::JoinIroh(s, m, target) => {
                                browser = None;
                                NativeGame::join(s, m, target)
                                    .map(|c| connection = Some(Game::Native(c)))
                            }
                            Command::Search(nonce, contacts) => {
                                browser = Some(Search::start(nonce, contacts));
                                Ok(())
                            }
                            Command::Game(r) => connection
                                .as_mut()
                                .ok_or(Error::Phase)
                                .and_then(|c| c.node().request(r)),
                            Command::Regenerate(code) => match &mut connection {
                                Some(Game::Native(game)) => game.regenerate_code(code),
                                _ => Err(Error::Phase),
                            },
                            Command::Stop => {
                                if let Some(c) = &mut connection {
                                    let _ = c.node().request(Request::Leave);
                                    let _ = c.poll(now);
                                }
                                stop = true;
                                Ok(())
                            }
                        };
                        if let Err(e) = result {
                            let reason = match e {
                                Error::Io(message) => message,
                                other => format!("{other:?}"),
                            };
                            let event = if opening {
                                Event::Game(Notice::Disconnected(reason))
                            } else {
                                Event::Error(reason)
                            };
                            let _ = out.try_send(event);
                        }
                    }
                    if stop {
                        break;
                    }
                    if browser.as_mut().is_some_and(|search| search.poll(&out)) {
                        browser = None;
                    }
                    if let Some(c) = &mut connection {
                        if let Err(e) = c.poll(now) {
                            let reason = match e {
                                Error::Io(message) => message,
                                other => format!("{other:?}"),
                            };
                            let _ = out.try_send(Event::Game(Notice::Disconnected(reason)));
                            connection = None;
                            continue;
                        }
                        if let Game::Native(game) = c
                            && let Some(p) = game.take_publication()
                        {
                            publication = Some(p);
                        }
                        if let Some(p) = publication
                            && out.try_send(Event::Publication(p)).is_ok()
                        {
                            publication = None;
                        }
                        if let Game::Native(game) = c
                            && let Some(reason) = game.take_invite_error()
                        {
                            let _ = out.send(Event::InviteFailed(reason));
                        }
                        if let Game::Native(game) = c
                            && let Some(contact) = game.take_joined_contact()
                        {
                            let _ = out.send(Event::Remember(contact));
                        }
                        let node = c.node();
                        for (slot, input) in std::mem::take(&mut node.inputs) {
                            let _ = out.try_send(Event::Input(slot, input));
                        }
                        for notice in node.notices.drain(..) {
                            if let Err(mpsc::TrySendError::Full(_)) =
                                out.try_send(Event::Game(notice))
                            {
                                let _ = out.try_send(Event::Error(
                                    "Game stopped consuming network messages".into(),
                                ));
                                stop = true;
                                break;
                            }
                        }
                        if now - last_stats >= 500_000 {
                            last_stats = now;
                            let _ = out.try_send(Event::Stats(
                                node.rtt_us,
                                node.links.values().map(|l| l.sent_bytes).sum(),
                                node.links.values().map(|l| l.received_bytes).sum(),
                            ));
                            let peers = peer_status(node.peer_latencies(now), |peer| match &*c {
                                Game::Ip(_) => None,
                                Game::Native(game) if !game.uses_lan(peer) => {
                                    Some(game.selected_path(peer))
                                }
                                Game::Native(_) => None,
                            });
                            let _ = out.try_send(Event::Peers(peers));
                        }
                    }
                    if stop {
                        break;
                    }
                    // The worker never touches Bevy's world or GPU.
                    thread::sleep(Duration::from_millis(2));
                }
            })
            .expect("network worker thread");
        Self {
            tx,
            rx: std::sync::Mutex::new(events),
        }
    }
    pub fn send(&self, c: Command) -> std::result::Result<(), String> {
        self.tx.try_send(c).map_err(|e| e.to_string())
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.tx.try_send(Command::Stop);
    }
}
pub fn address(text: &str) -> std::result::Result<SocketAddr, String> {
    if let Ok(a) = text.trim().parse::<SocketAddr>() {
        return Ok(a);
    }
    if let Ok(ip) = text.trim().parse::<std::net::IpAddr>() {
        return Ok(SocketAddr::new(ip, GAME_PORT));
    }
    if text.trim() == "localhost" {
        return Ok((Ipv4Addr::LOCALHOST, GAME_PORT).into());
    }
    Err("Enter an IP address, optionally followed by :port".into())
}
