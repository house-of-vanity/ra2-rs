//! Authenticated iroh datagrams underneath the same admission and game protocol as UDP.
mod browse;
pub use browse::{Contact, ContactSearch};
mod game_io;
mod room;
use crate::udp::{Discovery, UdpIo};
use crate::{
    ip::{Connection, SocketIo},
    session::{Node, Stage},
};
use arena_net::{
    Error, HOST, PeerId, Result,
    lobby::Manifest,
    session::Settings,
    transport::{Datagram, DatagramIo},
};
use bytes::Bytes;
use game_io::{Address, GameIo};
use iroh::{
    Endpoint, EndpointAddr, EndpointId, SecretKey,
    endpoint::{Builder, Connection as Quic, presets},
};
use room::Directory;
pub use room::{Publication, RoomCode};
use std::{collections::BTreeMap, io, str::FromStr, sync::Arc, time::Duration};
use tokio::{
    runtime::Runtime,
    sync::{Semaphore, mpsc},
    time::timeout,
};

const ALPN: &[u8] = b"ra2-rs/game/2";
// Leave room for the QUIC DATAGRAM frame and encryption even on a 1200-byte path.
const GAME_MTU: usize = 1100;

#[derive(Clone)]
pub struct HostInvite {
    pub code: RoomCode,
    secret: SecretKey,
}
impl HostInvite {
    pub fn generate() -> Self {
        Self {
            code: RoomCode::generate(),
            secret: SecretKey::generate(),
        }
    }
    pub fn regenerate_code(&mut self) {
        let previous = self.code;
        while self.code == previous {
            self.code = RoomCode::generate();
        }
    }
    pub fn from_secret(code: RoomCode, secret: &[u8; 32]) -> Self {
        Self {
            code,
            secret: SecretKey::from_bytes(secret),
        }
    }
    pub fn secret_bytes(&self) -> [u8; 32] {
        self.secret.to_bytes()
    }

    pub fn share_text(&self) -> String {
        format!("{}@{}", self.code, self.endpoint_id())
    }
    pub fn endpoint_id(&self) -> EndpointId {
        self.secret.public()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinTarget {
    Code(RoomCode),
    Endpoint(EndpointId),
    Known(Contact),
}
impl FromStr for JoinTarget {
    type Err = String;
    fn from_str(input: &str) -> std::result::Result<Self, String> {
        let s = input.trim();
        if let Some((code, id)) = s.split_once('@') {
            return Ok(Self::Known(Contact {
                code: code.parse()?,
                id: id.parse().map_err(|_| "Invalid invitation")?,
            }));
        }
        if let Ok(code) = s.parse() {
            return Ok(Self::Code(code));
        }
        s.parse()
            .map(Self::Endpoint)
            .map_err(|_| "Enter the eight-digit code or paste the invitation".into())
    }
}

enum Role {
    Host(HostInvite),
    Guest(JoinTarget),
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IrohPath {
    #[default]
    Pending,
    Direct,
    Relay,
}
enum Signal {
    Open(Quic),
    Contact(Contact),
    Packet(EndpointId, usize, Bytes),
    Closed(EndpointId, usize),
    Publication(RoomCode, Publication),
    Failed(String),
}
type Signals = mpsc::Sender<Signal>;

/// The runtime and directory tasks live exactly as long as this game.
pub struct NativeGame {
    session: Connection<GameIo>,
    events: Option<mpsc::Receiver<Signal>>,
    invite_error: Option<String>,
    publication: Option<Publication>,
    contact: Option<Contact>,
    listing: Option<tokio::sync::watch::Sender<browse::Listing>>,
    last_listing: u64,
    room_code: Option<tokio::sync::watch::Sender<RoomCode>>,
    runtime: Option<Runtime>,
}
impl NativeGame {
    pub fn host(settings: Settings, manifest: Manifest, invite: HostInvite) -> Result<Self> {
        Self::start(
            settings,
            manifest,
            Role::Host(invite),
            Endpoint::builder(presets::N0),
            Directory::Public,
        )
    }
    pub fn join(settings: Settings, manifest: Manifest, target: JoinTarget) -> Result<Self> {
        Self::start(
            settings,
            manifest,
            Role::Guest(target),
            Endpoint::builder(presets::N0),
            Directory::Public,
        )
    }
    fn start(
        settings: Settings,
        manifest: Manifest,
        role: Role,
        builder: Builder,
        directory: Directory,
    ) -> Result<Self> {
        let local = if matches!(role, Role::Host(_)) {
            HOST
        } else {
            PeerId(1)
        };
        let mut game = Self::new(settings, manifest, local, None)?;
        game.start_transport(role, builder, directory)?;
        Ok(game)
    }
    fn new(
        settings: Settings,
        manifest: Manifest,
        local: PeerId,
        lan: Option<UdpIo>,
    ) -> Result<Self> {
        let io = GameIo {
            lan,
            iroh: IrohIo::new(local),
        };
        Ok(Self {
            session: Connection::new(settings, manifest, io, local, None)?,
            events: None,
            room_code: None,
            runtime: None,
            publication: None,
            listing: None,
            contact: None,
            last_listing: 0,
            invite_error: None,
        })
    }
    pub fn lan_host(settings: Settings, manifest: Manifest, port: u16) -> Result<Self> {
        let io_err = |e: io::Error| Error::Io(e.to_string());
        let lan =
            UdpIo::bind(HOST, (std::net::Ipv4Addr::UNSPECIFIED, port).into()).map_err(io_err)?;
        let port = lan.address().map_err(io_err)?.port();
        let mut game = Self::new(settings, manifest, HOST, Some(lan))?;
        game.session.discovery = Some((
            Discovery::bind(arena_net::session::DISCOVERY_PORT).map_err(io_err)?,
            port,
        ));
        Ok(game)
    }
    pub fn publish(&mut self, invite: HostInvite) -> Result<()> {
        if self.session.node.local != HOST
            || self.session.node.stage != Stage::Lobby
            || self.runtime.is_some()
        {
            return Err(Error::Phase);
        }
        self.start_transport(
            Role::Host(invite),
            Endpoint::builder(presets::N0),
            Directory::Public,
        )
    }
    fn start_transport(
        &mut self,
        role: Role,
        builder: Builder,
        directory: Directory,
    ) -> Result<()> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("ra2-iroh")
            .build()
            .map_err(|e| Error::Io(e.to_string()))?;
        let (tx, events) = mpsc::channel(1024);
        let initial_code = match &role {
            Role::Host(invite) => invite.code,
            Role::Guest(_) => RoomCode::generate(),
        };
        let (room_code, codes) = tokio::sync::watch::channel(initial_code);
        let (listing, live) = tokio::sync::watch::channel(browse::Listing {
            code: initial_code,
            ad: self.session.advertisement(),
        });
        if matches!(role, Role::Host(_)) {
            self.listing = Some(listing);
        }
        runtime.spawn(async move {
            if let Err(e) = run(builder, directory, role, tx.clone(), codes, live).await {
                let _ = tx.send(Signal::Failed(e)).await;
            }
        });
        self.runtime = Some(runtime);
        self.events = Some(events);
        self.room_code = Some(room_code);
        Ok(())
    }
    pub fn take_invite_error(&mut self) -> Option<String> {
        self.invite_error.take()
    }
    pub fn uses_lan(&self, peer: PeerId) -> bool {
        matches!(self.session.io.route(peer), Some(Address::Lan(_)))
    }
    pub fn node(&mut self) -> &mut Node {
        &mut self.session.node
    }
    pub fn selected_path(&self, peer: PeerId) -> IrohPath {
        let Some(link) = self
            .session
            .io
            .iroh
            .route(peer)
            .and_then(|id| self.session.io.iroh.links.get(&id))
        else {
            return IrohPath::Pending;
        };
        let paths = link.paths();
        match paths.iter().find(|p| p.is_selected()) {
            Some(p) if p.is_ip() => IrohPath::Direct,
            Some(p) if p.is_relay() => IrohPath::Relay,
            _ => IrohPath::Pending,
        }
    }
    pub fn regenerate_code(&mut self, code: RoomCode) -> Result<()> {
        if self.session.node.local != HOST || self.session.node.stage != Stage::Lobby {
            return Err(Error::Unauthorized);
        }
        self.room_code
            .as_ref()
            .ok_or(Error::Phase)?
            .send(code)
            .map_err(|e| Error::Io(e.to_string()))?;
        if let Some(listing) = &self.listing {
            listing.send_modify(|info| info.code = code);
        }
        self.publication = Some(Publication::Publishing(code));
        Ok(())
    }
    /// Only an admitted client has a route to the host.
    pub fn take_joined_contact(&mut self) -> Option<Contact> {
        self.session.io.iroh.route(HOST)?;
        self.contact.take()
    }
    pub fn take_publication(&mut self) -> Option<Publication> {
        self.publication.take()
    }
    pub fn poll(&mut self, now: u64) -> Result<()> {
        for _ in 0..512 {
            let Some(event) = self
                .events
                .as_mut()
                .and_then(|events| events.try_recv().ok())
            else {
                break;
            };
            match event {
                Signal::Contact(contact) => self.contact = Some(contact),
                Signal::Open(link) => {
                    let id = link.remote_id();
                    if self.session.io.iroh.links.contains_key(&id) {
                        link.close(0u32.into(), b"Already connected");
                        continue;
                    }
                    if self.session.node.local != HOST {
                        self.session.set_remote(Address::Iroh(id));
                    }
                    self.session.io.iroh.links.insert(id, link);
                }
                Signal::Packet(id, connection, bytes) => {
                    if self.session.io.iroh.current(id, connection) {
                        self.session.io.iroh.inbox.push((id, bytes));
                    }
                }
                Signal::Closed(id, connection) => {
                    if self.session.io.iroh.current(id, connection) {
                        self.session.io.iroh.links.remove(&id);
                        if self.session.node.stage != Stage::Closed {
                            if let Some(peer) = self.session.io.iroh.peer(id) {
                                self.session
                                    .node
                                    .drop_peer(peer, "Iroh connection closed")?;
                            } else if self.session.node.local != HOST {
                                return Err(Error::Io(
                                    "The host closed the iroh connection".into(),
                                ));
                            }
                        }
                    }
                }
                Signal::Failed(e) if self.session.io.lan.is_some() => {
                    self.invite_error = Some(e);
                    self.room_code = None;
                    self.events = None;
                    if let Some(runtime) = self.runtime.take() {
                        runtime.shutdown_background();
                    }
                    break;
                }
                Signal::Failed(e) => return Err(Error::Io(e)),
                Signal::Publication(requested, p) => {
                    if self
                        .room_code
                        .as_ref()
                        .is_some_and(|codes| requested == *codes.borrow())
                    {
                        if let Some(listing) = &self.listing {
                            let (Publication::Ready(code)
                            | Publication::Retrying(code)
                            | Publication::Publishing(code)) = p;
                            listing.send_modify(|info| info.code = code);
                        }
                        self.publication = Some(p);
                    }
                }
            }
        }
        self.session.poll(now)?;
        if let Some(listing) = &self.listing
            && now.saturating_sub(self.last_listing) >= 50_000
        {
            self.last_listing = now;
            let ad = self.session.advertisement();
            listing.send_if_modified(|info| {
                if info.ad == ad {
                    return false;
                }
                info.ad = ad;
                true
            });
        }
        Ok(())
    }
}
impl Drop for NativeGame {
    fn drop(&mut self) {
        for link in self.session.io.iroh.links.values() {
            link.close(0u32.into(), b"Left game");
        }
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

async fn run(
    builder: Builder,
    directory: Directory,
    role: Role,
    tx: Signals,
    codes: tokio::sync::watch::Receiver<RoomCode>,
    live: tokio::sync::watch::Receiver<browse::Listing>,
) -> std::result::Result<(), String> {
    let mut builder = builder.alpns(vec![ALPN.to_vec(), browse::ALPN.to_vec()]);
    if let Role::Host(invite) = &role {
        builder = builder.secret_key(invite.secret.clone());
    }
    let endpoint = builder
        .bind()
        .await
        .map_err(|e| format!("Cannot start iroh: {e}"))?;
    match role {
        Role::Host(invite) => {
            tokio::spawn(room::publish(
                directory,
                endpoint.clone(),
                invite.code,
                tx.clone(),
                codes,
            ));
            let permits = Arc::new(Semaphore::new(12));
            while let Some(incoming) = endpoint.accept().await {
                let Ok(permit) = permits.clone().try_acquire_owned() else {
                    incoming.refuse();
                    continue;
                };
                let events = tx.clone();
                let live = live.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    if let Ok(Ok(link)) =
                        timeout(Duration::from_secs(15), async { incoming.await }).await
                    {
                        if link.alpn() == browse::ALPN {
                            let _ =
                                timeout(Duration::from_secs(5), browse::answer(link, live)).await;
                        } else {
                            let code = live.borrow().code;
                            if let Ok(Ok(())) =
                                timeout(Duration::from_secs(5), browse::send_code(&link, code))
                                    .await
                            {
                                let _ = read_peer(link, events).await;
                            }
                        }
                    }
                });
            }
        }
        Role::Guest(target) => {
            let link = dial(&endpoint, &directory, target).await?;
            let code = timeout(Duration::from_secs(8), browse::read_code(&link))
                .await
                .map_err(|_| "Host did not send its invitation")??;
            let expected = match target {
                JoinTarget::Code(code) | JoinTarget::Known(Contact { code, .. }) => Some(code),
                JoinTarget::Endpoint(_) => None,
            };
            if expected.is_some_and(|expected| expected != code) {
                return Err("This invitation has changed. Ask the host for the new code.".into());
            }
            tx.send(Signal::Contact(Contact {
                id: link.remote_id(),
                code,
            }))
            .await
            .map_err(|e| e.to_string())?;
            read_peer(link, tx).await?;
        }
    }
    Ok(())
}

async fn dial(
    endpoint: &Endpoint,
    directory: &Directory,
    target: JoinTarget,
) -> std::result::Result<Quic, String> {
    let (mut addr, room) = match target {
        JoinTarget::Code(code) => {
            let dht = directory.open().await?;
            (room::resolve(&dht, code).await?, Some((dht, code)))
        }
        JoinTarget::Endpoint(id) | JoinTarget::Known(Contact { id, .. }) => {
            (EndpointAddr::new(id), None)
        }
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    let mut delay = Duration::from_secs(1);
    loop {
        let attempt = deadline.min(tokio::time::Instant::now() + Duration::from_secs(16));
        let reason =
            match tokio::time::timeout_at(attempt, endpoint.connect(addr.clone(), ALPN)).await {
                Ok(Ok(link)) => return Ok(link),
                Ok(Err(e)) => e.to_string(),
                Err(_) => "connection timed out".into(),
            };
        if tokio::time::Instant::now() + delay >= deadline {
            return Err(format!(
                "Cannot reach the iroh host: {reason}. Check that the lobby is still open."
            ));
        }
        // A friend can paste a freshly generated ID before its relay address has propagated.
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(Duration::from_secs(5));
        if let Some((dht, code)) = &room
            && let Ok(Ok(updated)) =
                timeout(Duration::from_secs(4), room::resolve(dht, *code)).await
            && updated.id == addr.id
        {
            addr = updated;
        }
    }
}

async fn read_peer(link: Quic, tx: Signals) -> std::result::Result<(), String> {
    if link.max_datagram_size().is_none_or(|size| size < GAME_MTU) {
        link.close(0u32.into(), b"Game datagrams not supported");
        return Err("The peer does not support the required game datagram size".into());
    }
    let id = link.remote_id();
    let connection = link.stable_id();
    if tx.send(Signal::Open(link.clone())).await.is_err() {
        return Ok(());
    }
    while let Ok(Ok(bytes)) = timeout(Duration::from_secs(25), link.read_datagram()).await {
        if bytes.len() <= GAME_MTU {
            // Congestion drops unreliable packets. Lightyear retransmits reliable lanes.
            if let Err(mpsc::error::TrySendError::Closed(_)) =
                tx.try_send(Signal::Packet(id, connection, bytes))
            {
                return Ok(());
            }
        }
    }
    link.close(0u32.into(), b"Session ended");
    let _ = tx.send(Signal::Closed(id, connection)).await;
    Ok(())
}

struct IrohIo {
    local: PeerId,
    links: BTreeMap<EndpointId, Quic>,
    routes: BTreeMap<PeerId, EndpointId>,
    inbox: Vec<(EndpointId, Bytes)>,
    admission: Vec<(EndpointId, Vec<u8>)>,
}
impl IrohIo {
    fn new(local: PeerId) -> Self {
        Self {
            local,
            links: BTreeMap::new(),
            routes: BTreeMap::new(),
            inbox: vec![],
            admission: vec![],
        }
    }
    fn peer(&self, id: EndpointId) -> Option<PeerId> {
        self.routes
            .iter()
            .find_map(|(peer, route)| (*route == id).then_some(*peer))
    }
    fn current(&self, id: EndpointId, connection: usize) -> bool {
        self.links
            .get(&id)
            .is_some_and(|link| link.stable_id() == connection)
    }
}
impl SocketIo for IrohIo {
    type Address = EndpointId;
    const MTU: usize = GAME_MTU;
    fn raw_send(&self, address: EndpointId, bytes: &[u8]) -> io::Result<usize> {
        if let Some(link) = self.links.get(&address) {
            if bytes.len() > GAME_MTU {
                return Err(io::Error::other("Iroh packet exceeds game MTU"));
            }
            // A peer can close between polls. Its close event handles that peer independently.
            if link.send_datagram(Bytes::copy_from_slice(bytes)).is_err() {
                link.close(1u32.into(), b"Datagram route unavailable");
            }
        }
        Ok(bytes.len())
    }
    fn take_unadmitted(&mut self) -> Vec<(EndpointId, Vec<u8>)> {
        std::mem::take(&mut self.admission)
    }
    fn set_local(&mut self, local: PeerId) {
        self.local = local;
    }
    fn add_route(&mut self, peer: PeerId, address: EndpointId) -> Result<()> {
        if peer == self.local || self.peer(address).is_some() || !self.links.contains_key(&address)
        {
            return Err(Error::Conflict);
        }
        self.routes.insert(peer, address);
        Ok(())
    }
    fn remove_route(&mut self, peer: PeerId) {
        if let Some(id) = self.routes.remove(&peer)
            && let Some(link) = self.links.remove(&id)
        {
            link.close(0u32.into(), b"Left lobby");
        }
    }
    fn route(&self, peer: PeerId) -> Option<EndpointId> {
        self.routes.get(&peer).copied()
    }
}
impl DatagramIo for IrohIo {
    fn send(&mut self, _: u64, packet: Datagram) -> Result<()> {
        if packet.from != self.local {
            return Err(Error::Unauthorized);
        }
        let id = self.route(packet.to).ok_or(Error::Unauthorized)?;
        self.raw_send(id, &packet.bytes)
            .map_err(|e| Error::Io(e.to_string()))?;
        Ok(())
    }
    fn receive(&mut self, _: u64, local: PeerId) -> Vec<Datagram> {
        let mut delivered = Vec::new();
        for (id, bytes) in std::mem::take(&mut self.inbox) {
            if !self.links.contains_key(&id) {
                continue;
            }
            if bytes.starts_with(b"OAH2") {
                if self.admission.len() < 32 {
                    self.admission.push((id, bytes.to_vec()));
                }
            } else if let Some(from) = self.peer(id) {
                delivered.push(Datagram {
                    from,
                    to: local,
                    bytes: bytes.to_vec(),
                });
            }
        }
        delivered
    }
}

#[cfg(all(test, feature = "real-sockets"))]
mod tests;
