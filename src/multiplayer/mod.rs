//! Multiplayer entry point. Exhibition remains a separate single-player workflow.
mod browser;
pub(crate) mod check;
mod contacts;
pub(crate) mod prediction;
mod service;
mod ui;
pub(crate) mod world;
use crate::{
    battle,
    editor::catalog::Catalog,
    frontend::{Navigation, Page},
    legacy_ui,
};
use arena_net::{
    lobby::{Digest, Manifest},
    session::*,
};
use arena_net_io::{
    native::{Contact, HostInvite, JoinTarget, Publication},
    session::{Notice, Request},
};
use bevy::prelude::*;
use std::{
    collections::{BTreeMap, VecDeque},
    net::SocketAddr,
    sync::Arc,
    time::Duration,
};
#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    Browse,
    Create,
    Lobby,
    Loading,
    Playing,
}
#[derive(Default)]
enum SearchState {
    #[default]
    Idle,
    Searching {
        nonce: u64,
        started: Duration,
    },
    Finished,
    Failed(String),
}
impl SearchState {
    fn accepts(&self, id: u64) -> bool {
        matches!(self, Self::Searching { nonce, .. } if *nonce == id)
    }
    fn dots(&self, now: Duration) -> usize {
        match self {
            Self::Searching { started, .. } => {
                1 + (now.saturating_sub(*started).as_millis() / 350 % 3) as usize
            }
            _ => 0,
        }
    }
}
#[derive(Clone, Copy)]
struct PendingReady {
    sent: bool,
    wanted: bool,
}

#[derive(Clone, Copy)]
enum JoinRoute {
    Lan(SocketAddr),
    Internet(JoinTarget),
}

struct ListedLobby {
    ad: arena_net_io::udp::Advertisement,
    lan: Option<SocketAddr>,
    internet: Option<Contact>,
    ping_ms: Option<u32>,
}

#[derive(Resource)]
pub(crate) struct Multiplayer {
    service: Option<service::Service>,
    screen: Screen,
    tab: usize,
    ip_dialog: bool,
    help: bool,
    join_iroh: bool,
    join_input: String,
    invite: Option<HostInvite>,
    publication: Option<Publication>,
    copied_invite: bool,
    pub host: bool,
    pub local: usize,
    pub epoch: u64,
    pub paused: bool,
    pub diagnostics: bool,
    pub tick: u64,
    pub input_generation: u64,
    pub pause_barrier_tick: u64,
    settings: Settings,
    players: Vec<Player>,
    start_available: bool,
    pending_ready: Option<PendingReady>,
    manifest: Option<Manifest>,
    selected: Option<usize>,
    picker: bool,
    picker_slot: Option<usize>,
    editing: Option<(usize, usize)>,
    picker_team: String,
    picker_bot: Option<usize>,
    bots: BTreeMap<Digest, Arc<arena_core::robot::RobotDefinition>>,
    server_list: BTreeMap<u64, ListedLobby>,
    store: Option<contacts::Store>,
    known: BTreeMap<String, Contact>,
    saved_invite: Option<HostInvite>,
    search: SearchState,
    name: String,
    ip: String,
    pub(crate) error: Option<String>,
    status: String,
    chat: VecDeque<String>,
    chat_input: String,
    revision: u64,
    pub rtt: u64,
    peers: BTreeMap<u8, service::PeerStatus>,
    pub sent: u64,
    pub received: u64,
    pub inputs: BTreeMap<u8, (Wiring, f64)>,
    pub frames: VecDeque<(Frame, f64)>,
    skins: Vec<Skin>,
    pub loaded: bool,
    loaded_sent: bool,
    shell_sent: BTreeMap<u8, u64>,
    pub last_frame_tick: u64,
}
impl Default for Multiplayer {
    fn default() -> Self {
        Self {
            service: None,
            screen: Screen::Browse,
            tab: 0,
            ip_dialog: false,
            help: false,
            join_iroh: false,
            join_input: String::new(),
            invite: None,
            publication: None,
            copied_invite: false,
            host: false,
            local: 0,
            epoch: 0,
            paused: false,
            diagnostics: false,
            tick: 0,
            input_generation: 0,
            pause_barrier_tick: 0,
            settings: Settings {
                name: "New Multiplayer Match".into(),
                arena: "combatarena".into(),
                mode: 0,
                minutes: 5,
                hazards: true,
                weight: None,
            },
            players: vec![],
            start_available: false,
            pending_ready: None,
            manifest: None,
            selected: None,
            picker: false,
            picker_slot: None,
            editing: None,
            picker_team: String::new(),
            picker_bot: None,
            bots: BTreeMap::new(),
            server_list: BTreeMap::new(),
            store: None,
            known: BTreeMap::new(),
            saved_invite: None,
            search: SearchState::Idle,
            name: "Player".into(),
            ip: "127.0.0.1".into(),
            error: None,
            status: String::new(),
            chat: VecDeque::new(),
            chat_input: String::new(),
            revision: 0,
            rtt: 0,
            peers: BTreeMap::new(),
            sent: 0,
            received: 0,
            inputs: BTreeMap::new(),
            frames: VecDeque::new(),
            skins: vec![],
            loaded: false,
            loaded_sent: false,
            shell_sent: BTreeMap::new(),
            last_frame_tick: 0,
        }
    }
}
impl Multiplayer {
    /// Robot id (1-based) driven by this machine, and whether the match is paused for it.
    pub(crate) fn local_robot(&self, session: &battle::Session) -> (usize, bool) {
        let slot = if self.host {
            session.local_slot
        } else {
            self.local
        };
        (
            slot + 1,
            self.paused || session.net_waiting || session.net_paused,
        )
    }
    pub(super) fn link_summary(&self) -> String {
        let peers: Vec<_> = self
            .peers
            .iter()
            .filter_map(|(slot, info)| {
                let path = info.path_label()?;
                Some(if self.host && self.peers.len() > 1 {
                    format!("P{} {} {}", slot + 1, info.ping(), path)
                } else {
                    format!("{} {}", info.ping(), path)
                })
            })
            .collect();
        if peers.is_empty() {
            format!("{} ms", self.rtt / 1000)
        } else {
            peers.join(" | ")
        }
    }
    fn local_ready(&self) -> bool {
        self.pending_ready.map_or_else(
            || {
                self.players
                    .iter()
                    .any(|p| p.slot as usize == self.local && p.ready)
            },
            |pending| pending.wanted,
        )
    }
    fn toggle_ready(&mut self) {
        let wanted = !self.local_ready();
        if let Some(pending) = &mut self.pending_ready {
            pending.wanted = wanted;
        } else {
            self.submit_ready(wanted);
        }
    }
    fn submit_ready(&mut self, wanted: bool) {
        let Some(service) = &self.service else { return };
        match service.send(service::Command::Game(Request::Ready(wanted))) {
            Ok(()) => {
                self.pending_ready = Some(PendingReady {
                    sent: wanted,
                    wanted,
                })
            }
            Err(error) => {
                self.pending_ready = None;
                self.error = Some(error);
            }
        }
    }
    fn update_roster(&mut self, settings: Settings, players: Vec<Player>, epoch: u64) {
        let previous = self.players.iter().find(|p| p.slot as usize == self.local);
        let local = players.iter().find(|p| p.slot as usize == self.local);
        if settings != self.settings
            || self.epoch != epoch
            || previous.map(|p| p.digest) != local.map(|p| p.digest)
        {
            self.pending_ready = None;
        } else if let Some(pending) = self.pending_ready
            && local.is_some_and(|p| p.ready == pending.sent)
        {
            self.pending_ready = None;
            if pending.wanted != pending.sent {
                self.submit_ready(pending.wanted);
            }
        }
        self.settings = settings;
        self.players = players;
        self.epoch = epoch;
    }
    fn send(&mut self, r: Request) {
        if let Some(s) = &self.service {
            if let Err(e) = s.send(service::Command::Game(r)) {
                self.error = Some(e);
            }
        }
    }
    fn choose(
        &mut self,
        session: &battle::Session,
        catalog: &Catalog,
        index: usize,
    ) -> Result<(), String> {
        let request = self.robot_request(session, catalog, index)?;
        self.pending_ready = None;
        self.send(request);
        Ok(())
    }
    fn robot_request(
        &mut self,
        session: &battle::Session,
        catalog: &Catalog,
        index: usize,
    ) -> Result<Request, String> {
        let e = session.library.get(index).ok_or("Choose a robot")?;
        let bytes = ra2_formats::bot::encode(&e.robot)?;
        let digest = *blake3::hash(&bytes).as_bytes();
        validate_bot(&e.robot, bytes.len(), catalog)?;
        self.bots.insert(digest, e.robot.clone());
        self.selected = Some(index);
        Ok(Request::Select(
            Player {
                slot: self.local as u8,
                computer: false,
                alias: if self.name.trim().is_empty() {
                    "Player".into()
                } else {
                    self.name.trim().into()
                },
                team: e.team.clone(),
                bot_name: e.robot.name.clone(),
                digest,
                size: bytes.len() as u32,
                ready: false,
            },
            bytes,
        ))
    }
    fn choose_computer(
        &mut self,
        battle: &battle::Session,
        catalog: &Catalog,
        slot: usize,
        index: usize,
    ) -> Result<(), String> {
        let entry = battle.library.get(index).ok_or("Choose a robot")?;
        let bytes = ra2_formats::bot::encode(&entry.robot)?;
        validate_bot(&entry.robot, bytes.len(), catalog)?;
        if self
            .settings
            .weight
            .is_some_and(|w| entry.robot.weight_class != w as u32)
        {
            return Err("Wrong weight class".into());
        }
        let digest = *blake3::hash(&bytes).as_bytes();
        self.bots.insert(digest, entry.robot.clone());
        self.send(Request::Computer(
            Player {
                slot: slot as u8,
                computer: true,
                alias: format!("CPU {}", slot + 1),
                team: entry.team.clone(),
                bot_name: entry.robot.name.clone(),
                digest,
                size: bytes.len() as u32,
                ready: true,
            },
            bytes,
        ));
        Ok(())
    }
    pub(crate) fn computer_slot(&self, slot: usize) -> bool {
        self.players
            .iter()
            .any(|p| p.slot as usize == slot && p.computer)
    }
    fn refresh_servers(&mut self, started: Duration) {
        self.server_list.clear();

        self.status.clear();
        let nonce = arena_net_io::ip::nonce();
        self.search = match self.service.as_ref().map(|s| {
            s.send(service::Command::Search(
                nonce,
                self.known.values().copied().collect(),
            ))
        }) {
            Some(Ok(())) => SearchState::Searching { nonce, started },
            Some(Err(e)) => SearchState::Failed(e),
            None => SearchState::Failed("Network worker unavailable".into()),
        };
        self.revision += 1;
    }
    fn join(&mut self, route: JoinRoute) -> Result<(), String> {
        let manifest = self
            .manifest
            .clone()
            .ok_or("Compatibility manifest unavailable")?;
        let settings = self.settings.clone();
        let command = match route {
            JoinRoute::Lan(addr) => service::Command::Connect(settings, manifest, addr),
            JoinRoute::Internet(target) => service::Command::JoinIroh(settings, manifest, target),
        };
        self.service
            .as_ref()
            .ok_or("Network worker unavailable")?
            .send(command)?;
        self.host = false;
        self.ip_dialog = false;
        self.join_iroh = matches!(route, JoinRoute::Internet(_));
        self.screen = Screen::Lobby;
        self.status = "Joining lobby...".into();
        self.selected = self.selected.or(Some(0));
        Ok(())
    }

    fn invite_to_publish(&self) -> Result<HostInvite, String> {
        if let Some(store) = &self.store {
            return store.invite().map_err(|e| e.to_string());
        }
        Ok(self
            .saved_invite
            .clone()
            .unwrap_or_else(HostInvite::generate))
    }

    fn save_invite(&mut self, invite: HostInvite) {
        if let Some(store) = &self.store
            && let Err(e) = store.update_invite(&invite)
        {
            warn!("Cannot save multiplayer invitation: {e}");
        }
        self.saved_invite = Some(invite);
    }

    fn start_host(&mut self, battle: &battle::Session, catalog: &Catalog) -> Result<(), String> {
        let manifest = self
            .manifest
            .clone()
            .ok_or("Compatibility manifest unavailable")?;
        self.local = 0;
        self.settings.name = Settings::lobby_name(&self.name);
        let settings = self.settings.clone();
        let command = service::Command::Host(settings, manifest, GAME_PORT);
        let service = self.service.as_ref().ok_or("Network worker unavailable")?;
        service.send(command)?;
        self.host = true;
        self.screen = Screen::Lobby;
        self.status = "Hosting on LAN".into();
        // Like a guest, a host whose robot is refused stays in the lobby to choose another.
        let robot = self.robot_request(battle, catalog, self.selected.unwrap_or(0))?;
        let service = self.service.as_ref().ok_or("Network worker unavailable")?;
        let sent = service.send(service::Command::Game(robot));
        if sent.is_err() {
            self.disconnect();
        }
        sent
    }
    fn disconnect(&mut self) {
        self.service = None;
        self.host = false;
        self.search = SearchState::Idle;
        self.status.clear();
        self.ip_dialog = false;
        self.help = false;
        self.join_iroh = false;
        self.invite = None;
        self.publication = None;
        self.copied_invite = false;
        self.players.clear();
        self.peers.clear();
        self.start_available = false;
        self.pending_ready = None;
        self.screen = Screen::Browse;
        self.loaded = false;
        self.loaded_sent = false;
        self.frames.clear();
        self.inputs.clear();
        self.skins.clear();
        self.shell_sent.clear();
        self.tick = 0;
        self.input_generation = 0;
        self.pause_barrier_tick = 0;
        self.last_frame_tick = 0;
        self.paused = false;
        self.revision += 1;
    }
}
fn thumbnail(p: &Player) -> String {
    format!(
        "multiplayer/bot-{}-{}.tga",
        p.slot,
        blake3::Hash::from_bytes(p.digest).to_hex()
    )
}
fn validate_bot(
    r: &arena_core::robot::RobotDefinition,
    size: usize,
    catalog: &Catalog,
) -> Result<(), String> {
    if r.components.is_empty()
        || r.components.len() > 256
        || r.controllers.iter().map(|c| c.keys.len()).sum::<usize>() > 128
        || r.chassis.model.is_none()
    {
        return Err("Robot exceeds network component/input limits or has no chassis".into());
    }
    if size > arena_net::lobby::MAX_BOT_BYTES {
        // Only fan-made paint takes this much room.
        return Err("Robot's paint is too large for multiplayer".into());
    }
    for component in r.components.iter().skip(1) {
        catalog.component(&component.definition)?;
    }
    Ok(())
}
pub(crate) struct MultiplayerPlugin;
impl Plugin for MultiplayerPlugin {
    fn build(&self, app: &mut App) {
        app.world_mut()
            .insert_non_send(prediction::Prediction::default());
        app.init_resource::<world::AuthoritativeInputs>()
            .init_resource::<prediction::Stats>()
            .init_resource::<Multiplayer>()
            .add_systems(
                Update,
                (
                    poll,
                    ui::input,
                    persist_name,
                    world::prepare,
                    world::apply,
                    prediction::reconcile,
                    prediction::send_input,
                    ui::bind,
                )
                    .chain()
                    .after(legacy_ui::Input)
                    .after(battle::lifecycle)
                    .before(crate::battle::Presentation)
                    .before(crate::battle::ui::bind)
                    .before(legacy_ui::Paint),
            )
            .add_systems(
                FixedUpdate,
                (prediction::tick, world::controls)
                    .chain()
                    .before(crate::gameplay::drive::motors),
            )
            .add_systems(
                FixedUpdate,
                world::capture
                    .after(bevy_rapier3d::prelude::PhysicsSet::Writeback)
                    .after(battle::step),
            );
        let name = app
            .world()
            .get_resource::<crate::settings::EngineSettings>()
            .map(|s| s.multiplayer_name.trim())
            .filter(|name| !name.is_empty())
            .unwrap_or("Player")
            .to_owned();
        app.world_mut().resource_mut::<Multiplayer>().name = name;
    }
}

/// Persist valid edits through the same local settings store as graphics/audio.
/// A temporarily empty field while typing does not erase the last saved identity.
fn persist_name(
    net: Res<Multiplayer>,
    mut settings: ResMut<crate::settings::EngineSettings>,
    mut draft: ResMut<crate::frontend::Draft>,
    options: Option<Res<crate::Options>>,
) {
    if !net.is_changed() || options.is_some_and(|o| o.multiplayer_check) {
        return;
    }
    let name = net.name.trim();
    if !name.is_empty() && settings.multiplayer_name != name {
        settings.multiplayer_name = name.into();
        draft.0.multiplayer_name = name.into();
    }
}
fn manifest(options: &crate::Options, config: &crate::config::Config) -> Result<Manifest, String> {
    let mut assets = blake3::Hasher::new();
    // Native files affecting geometry, motors, arena rules and collision must agree.
    let mut files = vec![];
    for path in [
        options.game_dir.join("Components.cfz"),
        options.game_dir.join("RA2.cfz"),
    ] {
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        assets.update(&bytes);
    }
    for dir in ["Components", "Arenas"] {
        crate::content::scan(&options.game_dir.join(dir), &mut files)?;
    }
    let mut relative_files = Vec::new();
    for path in files {
        if path.extension().and_then(|s| s.to_str()).is_some_and(|e| {
            ["txt", "gmf", "gmi", "gma", "py"].contains(&e.to_ascii_lowercase().as_str())
        }) {
            let name = path
                .strip_prefix(&options.game_dir)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            relative_files.push((name, path));
        }
    }
    relative_files.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    for (name, path) in relative_files {
        assets.update(name.as_bytes());
        assets.update(&std::fs::read(path).map_err(|e| e.to_string())?);
    }
    let mut physics = blake3::Hasher::new();
    physics.update(format!("{:?}", config.garage).as_bytes());
    for code in [
        include_str!("../gameplay/drive.rs"),
        include_str!("../gameplay/tyres.rs"),
        include_str!("../gameplay/damage.rs"),
        include_str!("../gameplay/spawn.rs"),
        include_str!("../../crates/arena-core/src/mechanism.rs"),
    ] {
        physics.update(code.replace("\r\n", "\n").as_bytes());
    }
    let hex = |d: [u8; 32]| {
        d.iter()
            .take(6)
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let m = Manifest {
        protocol: arena_net::PROTOCOL,
        build: {
            let mut h = blake3::Hasher::new();
            for code in [
                concat!(env!("CARGO_PKG_VERSION"), "/native-network-v2"),
                include_str!("../../crates/arena-net/src/session.rs"),
                include_str!("../../crates/arena-net-io/src/session.rs"),
                include_str!("world.rs"),
            ] {
                h.update(code.replace("\r\n", "\n").as_bytes());
            }
            h.finalize().into()
        },
        assets: assets.finalize().into(),
        physics: physics.finalize().into(),
    };
    info!(
        "ra2 manifest: protocol {} build {} assets {} physics {}",
        m.protocol,
        hex(m.build),
        hex(m.assets),
        hex(m.physics)
    );
    Ok(m)
}
#[allow(clippy::too_many_arguments)]
fn poll(
    mut net: ResMut<Multiplayer>,
    mut s: ResMut<battle::Session>,
    mut nav: ResMut<Navigation>,
    options: Res<crate::Options>,
    config: Res<crate::config::Config>,
    time: Res<Time<Real>>,
    catalog: Res<Catalog>,
    mut art: ResMut<legacy_ui::assets::LegacyAssets>,
    keys: Res<ButtonInput<KeyCode>>,
) {
    if s.network && keys.just_pressed(KeyCode::F4) {
        net.diagnostics = !net.diagnostics;
    }
    if !options.multiplayer_check && nav.page == Page::Multiplayer && net.service.is_none() {
        battle::refresh_library(&mut s, &options, &catalog, &mut art);
        if net.manifest.is_none() {
            match manifest(&options, &config) {
                Ok(m) => net.manifest = Some(m),
                Err(e) => net.error = Some(e),
            }
        }
        if let Some(arena) = s.arenas.first() {
            net.settings.arena = arena.key.clone();
        }
        if net.store.is_none() {
            match contacts::Store::user() {
                Ok(store) => {
                    match store.contacts() {
                        Ok(contacts) => {
                            for contact in contacts {
                                net.known.insert(contact.id.to_string(), contact);
                            }
                        }
                        Err(e) => warn!("Cannot load multiplayer contacts: {e}"),
                    }
                    net.store = Some(store);
                }
                Err(e) => warn!("Cannot open multiplayer contact database: {e}"),
            }
        }
        net.service = Some(service::Service::spawn());
        net.refresh_servers(time.elapsed());
    }
    let staying = matches!(
        nav.page,
        Page::Multiplayer | Page::Match | Page::Pause | Page::Results
    ) || nav.page == Page::Settings
        && matches!(nav.back, Page::Multiplayer | Page::Match | Page::Pause);
    let staying = staying
        || (net.editing.is_some()
            && (nav.page == Page::Workshop
                || (nav.page == Page::Settings && nav.back == Page::Workshop)));
    if !staying && net.service.is_some() {
        net.disconnect();
        s.network = false;
    }
    let events = net
        .service
        .as_ref()
        .map(|service| {
            service
                .rx
                .lock()
                .unwrap()
                .try_iter()
                .take(512)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for event in events {
        match event {
            service::Event::Found(route, ad) if net.search.accepts(ad.nonce) => {
                let listing = net
                    .server_list
                    .entry(ad.lobby_id)
                    .or_insert_with(|| ListedLobby {
                        ad: ad.clone(),
                        lan: None,
                        internet: None,
                        ping_ms: None,
                    });
                let changed = match route {
                    service::Route::Lan(addr) => listing.lan.replace(addr) != Some(addr),
                    service::Route::Internet(contact) => {
                        listing.internet.replace(contact) != Some(contact)
                    }
                };
                if changed || listing.ad != ad {
                    listing.ad = ad;
                    net.revision += 1;
                }
            }
            service::Event::Found(..) => {}
            service::Event::Ping(id, ms) => {
                if let Some(listing) = net.server_list.get_mut(&id)
                    && listing.ping_ms != Some(ms)
                {
                    listing.ping_ms = Some(ms);
                    net.revision += 1;
                }
            }
            service::Event::Remember(contact) => {
                net.known.insert(contact.id.to_string(), contact);
                if let Some(store) = &net.store
                    && let Err(e) = store.remember(contact)
                {
                    warn!("Cannot save multiplayer contact: {e}");
                }
            }
            service::Event::SearchFinished(nonce, error) => {
                if net.search.accepts(nonce) {
                    net.search = error.map_or(SearchState::Finished, SearchState::Failed);
                    net.revision += 1;
                }
            }
            service::Event::Error(e) => {
                if net.error.is_none() {
                    net.error = Some(e);
                }
                net.revision += 1;
            }
            service::Event::InviteFailed(reason) => {
                net.invite = None;
                net.publication = None;
                net.error = Some(format!("Could not enable Internet invites: {reason}"));
                net.revision += 1;
            }
            service::Event::Publication(p) => {
                let code = match p {
                    Publication::Ready(code)
                    | Publication::Retrying(code)
                    | Publication::Publishing(code) => code,
                };
                if let Some(invite) = &mut net.invite
                    && invite.code != code
                {
                    let previous = invite.code;
                    invite.code = code;
                    net.error = Some(format!(
                        "Room code {previous} was already in use. Your new code is {code}."
                    ));
                }
                if let Some(invite) = net.invite.clone()
                    && net
                        .saved_invite
                        .as_ref()
                        .is_none_or(|old| old.code != invite.code)
                {
                    net.save_invite(invite);
                }
                net.publication = Some(p);
                net.revision += 1;
            }
            service::Event::Input(slot, w) => {
                net.inputs.insert(slot, (w, time.elapsed_secs_f64()));
            }
            service::Event::Peers(peers) if peers != net.peers => {
                net.peers = peers;
                net.revision += 1;
            }
            service::Event::Peers(_) => {}
            service::Event::Stats(rtt, sent, received) => {
                net.rtt = rtt;
                net.sent = sent;
                net.received = received;
            }
            service::Event::Game(notice) => {
                match notice {
                    Notice::Lobby => {
                        net.screen = Screen::Lobby;
                        net.loaded = false;
                        net.loaded_sent = false;
                        net.inputs.clear();
                        net.frames.clear();
                        s.network = false;
                        nav.page = Page::Multiplayer;
                    }
                    Notice::Connected(slot) => {
                        net.local = slot as usize;
                        let alias = net.name.trim().to_owned();
                        if !alias.is_empty() {
                            net.send(Request::Alias(alias));
                        }
                        net.status = "Connected".into();
                        if let Some(index) = net.selected {
                            if let Err(e) = net.choose(&s, &catalog, index) {
                                net.error = Some(e);
                            }
                        }
                    }
                    Notice::Roster(settings, players, epoch) => {
                        net.update_roster(settings, players, epoch);
                        if net.screen != Screen::Playing && net.screen != Screen::Loading {
                            net.screen = Screen::Lobby;
                        }
                    }
                    Notice::StartAvailable(available) => net.start_available = available,
                    Notice::Bot(digest, bytes) => {
                        match ra2_formats::bot::decode(&bytes)
                            .and_then(|bot| validate_bot(&bot, bytes.len(), &catalog).map(|_| bot))
                        {
                            Ok(bot) => {
                                net.bots.insert(digest, Arc::new(bot));
                            }
                            Err(e) => {
                                net.error = Some(format!("Invalid received BOT: {e}"));
                                net.send(Request::Leave);
                            }
                        }
                    }
                    Notice::Prepare(epoch) => {
                        net.epoch = epoch;
                        net.screen = Screen::Loading;
                        net.loaded = false;
                        net.loaded_sent = false;
                        net.frames.clear();
                        net.skins.clear();
                        net.tick = 0;
                        net.input_generation = 0;
                        net.pause_barrier_tick = 0;
                        net.last_frame_tick = 0;
                        net.shell_sent.clear();
                        net.status = "Loading arena and robots...".into();
                    }
                    Notice::Begin(epoch) => {
                        if epoch == net.epoch {
                            net.screen = Screen::Playing;
                            s.net_waiting = false;
                            if net.host {
                                s.begin_countdown();
                            }
                            nav.page = Page::Match;
                        }
                    }
                    Notice::Frame(f) => {
                        if f.epoch == net.epoch
                            && net.frames.back().is_none_or(|(last, _)| f.tick > last.tick)
                        {
                            net.frames.push_back((f, time.elapsed_secs_f64()));
                            while net.frames.len() > 32 {
                                net.frames.pop_front();
                            }
                        }
                    }
                    Notice::Sounds(events) => {
                        s.sound_events
                            .extend(events.into_iter().map(|(p, v)| (p, Vec3::from_array(v))));
                    }
                    Notice::Skin(skin) => net.skins.push(skin),
                    Notice::Pause(tick, paused) => {
                        net.pause_barrier_tick = tick;
                        if net.host && net.paused != paused {
                            net.input_generation += 1;
                        }
                        net.paused = paused;
                        s.net_paused = paused;
                    }
                    Notice::Chat(alias, text) => {
                        net.chat.push_back(format!("{alias}: {text}"));
                        while net.chat.len() > 32 {
                            net.chat.pop_front();
                        }
                    }
                    Notice::Disconnected(reason) => {
                        net.disconnect();
                        s.network = false;
                        nav.page = Page::Multiplayer;
                        net.error = Some(reason);
                    }
                }
                net.revision += 1;
            }
        }
    }
}

#[cfg(test)]
mod readiness_tests {
    use super::*;

    #[test]
    fn nickname_autosaves_and_restores_after_restart_without_changing_graphics() {
        use crate::{
            frontend::Draft,
            settings::{EngineSettings, SettingsStore},
        };
        let path = std::env::temp_dir().join(format!(
            "ra2-player-settings-{}-{}.ron",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let preferences = EngineSettings {
            msaa: 8,
            resolution: [1920, 1080],
            ..Default::default()
        };
        let mut app = App::new();
        app.insert_resource(preferences.clone())
            .insert_resource(Draft(preferences.clone()))
            .insert_resource(SettingsStore(path.clone()))
            .init_resource::<Multiplayer>()
            .add_systems(Update, (persist_name, crate::settings::apply).chain());
        app.update();
        app.world_mut().resource_mut::<Multiplayer>().name = "  Варяг 7  ".into();
        app.update();
        let restored = SettingsStore(path.clone()).load();
        assert_eq!(restored.multiplayer_name, "Варяг 7");
        assert_eq!(restored.msaa, preferences.msaa);
        assert_eq!(restored.resolution, preferences.resolution);
        assert_eq!(
            app.world().resource::<Draft>().0.multiplayer_name,
            "Варяг 7"
        );
        let mut restarted = App::new();
        restarted
            .insert_resource(restored)
            .add_plugins(MultiplayerPlugin);
        assert_eq!(restarted.world().resource::<Multiplayer>().name, "Варяг 7");
        // Selecting all and deleting the field while editing keeps the last
        // valid name on disk, until the player types a new nonempty one.
        app.world_mut().resource_mut::<Multiplayer>().name.clear();
        app.update();
        assert_eq!(
            SettingsStore(path.clone()).load().multiplayer_name,
            "Варяг 7"
        );
        std::fs::remove_file(path).unwrap();
    }
    use std::sync::{Mutex, mpsc};

    fn chassis_entry() -> crate::content::robots::Entry {
        use arena_core::editor::{Workshop, chassis};
        let mut robot = Workshop::new().robot;
        robot.chassis.bottom = chassis::rectangle(500., 500.);
        robot.chassis.top = robot.chassis.bottom.clone();
        chassis::rebuild(&mut robot.chassis).unwrap();
        crate::content::robots::Entry {
            path: default(),
            team: "Team".into(),
            team_key: "team0".into(),
            logo: String::new(),
            motto: String::new(),
            robot: Arc::new(robot),
        }
    }

    #[test]
    fn missing_parts_are_refused_without_replacing_a_valid_robot() {
        let valid = chassis_entry();
        let mut broken = valid.clone();
        let robot = Arc::make_mut(&mut broken.robot);
        let mut part = robot.components[0].clone();
        part.parent = Some(0);
        part.class = "Motor".into();
        part.definition = r"Components\AbsentPack\Motor.txt".into();
        let error = format!("Missing component {}", part.definition);
        robot.components.push(part);
        let session = battle::Session {
            library: vec![valid, broken],
            ..default()
        };
        let catalog = Catalog::default();
        let mut net = Multiplayer::default();
        net.robot_request(&session, &catalog, 0).unwrap();
        assert_eq!(net.choose(&session, &catalog, 1), Err(error.clone()));
        assert_eq!(net.choose_computer(&session, &catalog, 1, 1), Err(error));
        assert_eq!(net.selected, Some(0));
        assert_eq!(net.bots.len(), 1);
    }

    #[test]
    fn a_robot_with_paint_too_large_for_a_match_is_refused_but_its_host_gets_into_the_lobby() {
        use arena_core::editor::paint;
        let host = |paint_size| {
            let mut entry = chassis_entry();
            Arc::make_mut(&mut entry.robot).chassis.texture =
                Some(paint::solid_tga(paint_size, paint_size, [90; 4]));
            let session = battle::Session {
                library: vec![entry],
                ..default()
            };
            let (tx, commands) = mpsc::sync_channel(4);
            let (_, rx) = mpsc::sync_channel(4);
            let mut net = Multiplayer {
                manifest: Some(Manifest {
                    protocol: arena_net::PROTOCOL,
                    build: [0; 32],
                    assets: [0; 32],
                    physics: [0; 32],
                }),
                service: Some(service::Service {
                    tx,
                    rx: Mutex::new(rx),
                }),
                ..default()
            };
            let result = net.start_host(&session, &Catalog::default());
            assert!(net.screen == Screen::Lobby);
            assert!(matches!(
                commands.try_recv(),
                Ok(service::Command::Host(..))
            ));
            (result, commands.try_recv().is_ok())
        };
        assert_eq!(host(512), (Ok(()), true));
        let refused = "Robot's paint is too large for multiplayer";
        assert_eq!(host(1024), (Err(refused.into()), false));
    }

    #[test]
    fn two_clicks_before_the_host_replies_keep_the_last_choice() {
        let (tx, commands) = mpsc::sync_channel(4);
        let (_, rx) = mpsc::sync_channel(4);
        let mut net = Multiplayer {
            service: Some(service::Service {
                tx,
                rx: Mutex::new(rx),
            }),
            players: vec![Player {
                slot: 0,
                computer: false,
                alias: "Host".into(),
                team: "Team".into(),
                bot_name: "Bot".into(),
                digest: [1; 32],
                size: 100,
                ready: false,
            }],
            ..Default::default()
        };
        net.toggle_ready();
        net.toggle_ready();
        assert!(!net.local_ready());
        assert!(matches!(
            commands.try_recv(),
            Ok(service::Command::Game(Request::Ready(true)))
        ));
        assert!(commands.try_recv().is_err());
        let mut players = net.players.clone();
        players[0].ready = true;
        net.update_roster(net.settings.clone(), players.clone(), 0);
        assert!(!net.local_ready());
        assert!(matches!(
            commands.try_recv(),
            Ok(service::Command::Game(Request::Ready(false)))
        ));
        players[0].ready = false;
        net.update_roster(net.settings.clone(), players, 0);
        assert!(!net.local_ready() && net.pending_ready.is_none());
        assert!(commands.try_recv().is_err());
    }
}
