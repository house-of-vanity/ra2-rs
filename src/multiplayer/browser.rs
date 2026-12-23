//! Connection hub for this engine: LAN discovery, invite codes and direct IP.
//! It binds only real transport capabilities, without the obsolete GameSpy flow.
use super::*;
use crate::legacy_ui::{
    Cell, State,
    assets::LegacyAssets,
    controls::{Controls, set},
    widgets::visible,
};
pub(super) const WIDTHS: [f32; 5] = [136., 98., 56., 70., 48.];
pub(super) fn build(
    net: &Multiplayer,
    assets: &LegacyAssets,
    state: &mut State,
    dots: usize,
) -> Result<(), String> {
    let c = Controls(assets);
    let mut root = (*assets.widget("multiplayer/multiplayer.gib")?).clone();
    crate::legacy_ui::widgets::remove(&mut root, "Gamespy Logo [Image]");
    for name in [
        "LAN Internet grp",
        "list grp",
        "buttons grp",
        "Gamespy grp",
        "status group",
    ] {
        visible(&mut root, name, false);
    }
    let mut children = vec![
        c.label("", "Player name", 64., 112.),
        c.text_field("screen name", [160., 96., 264., 24.])?,
        c.label("", "Used in every multiplayer match", 444., 112.),
        c.panel("LAN panel", [64., 144., 440., 352.], vec![]),
        c.label("", "Available matches", 80., 170.),
        c.button("Refresh button", "Refresh", [390., 154., 98., 24.])?,
        c.label("", "Click a lobby to join", 80., 198.),
        c.table("heading grid", [80., 214., 408., 24.], &WIDTHS, true),
        c.panel("server table background", [80., 238., 408., 176.], vec![]),
        c.table("server listbox", [80., 238., 408., 176.], &WIDTHS, false),
        c.button("IP connect button", "Connect by IP", [80., 449., 138., 28.])?,
        c.panel("invite panel", [520., 144., 216., 160.], vec![]),
        c.label("", "Join a friend", 536., 170.),
        c.label("", "Have a room code?", 536., 201.),
        c.label("", "Connect over the Internet.", 536., 225.),
        c.button("IROH button", "Join by Code", [536., 254., 184., 28.])?,
        c.panel("host panel", [520., 320., 216., 176.], vec![]),
        c.label("", "Host a match", 536., 347.),
        c.label("", "Choose your arena and rules.", 536., 378.),
        c.label("", "Play on LAN or invite friends.", 536., 402.),
        c.button(
            "Create Game button",
            "Create Match",
            [536., 449., 184., 28.],
        )?,
    ];
    let mut hint = c.label(
        "",
        "Hosts you have joined by invitation appear here when their lobby is open.",
        64.,
        527.,
    );
    set(&mut hint, "_Font", "fg_mcn14");
    children.push(hint);
    for mut child in children {
        set(&mut child, "ChildOrder", 100);
        root.children.push(child);
    }
    state.root = Some(Arc::new(root));
    state.values.insert("screen name".into(), net.name.clone());
    state.cells.insert(
        "heading grid".into(),
        ["Lobby", "Host", "Players", "Link", "Ping"]
            .into_iter()
            .map(|label| Cell {
                label: label.into(),
                ..default()
            })
            .collect(),
    );
    let mut listings: Vec<_> = net.server_list.values().collect();
    listings.sort_by_key(|l| (l.ad.name.to_lowercase(), l.ad.lobby_id));
    let mut rows = Vec::new();
    for group in listings.chunk_by(|a, b| a.ad.name.eq_ignore_ascii_case(&b.ad.name)) {
        for (index, lobby) in group.iter().enumerate() {
            let ad = &lobby.ad;
            let name = if group.len() == 1 {
                ad.name.clone()
            } else {
                format!("{} #{}", ad.name, index + 1)
            };
            let link = match (lobby.lan, lobby.internet) {
                (Some(_), Some(_)) => "LAN / iroh",
                (Some(_), None) => "LAN",
                _ => "iroh",
            };
            let labels = [
                name,
                ad.host.clone(),
                format!("{}/{}", ad.occupied, ad.capacity),
                link.into(),
                lobby
                    .ping_ms
                    .map_or_else(|| "-".into(), |ms| format!("{ms} ms")),
            ];
            rows.extend(labels.into_iter().map(|label| Cell {
                key: format!("server:{}", ad.lobby_id),
                label,
                ..default()
            }));
        }
    }
    let progress = match &net.search {
        SearchState::Searching { .. } => Some(format!("Searching{}", ".".repeat(dots))),
        SearchState::Finished if rows.is_empty() => Some("No open lobbies found".into()),
        SearchState::Failed(_) => Some("Search unavailable".into()),
        _ => None,
    };
    // Keep progress distinct from selectable rooms. A complete row also prevents
    // status text from masquerading as connection details in adjacent columns.
    if let Some(label) = progress {
        rows.push(Cell { label, ..default() });
    }
    state.cells.insert("server listbox".into(), rows);
    let status = match &net.search {
        SearchState::Failed(reason) => format!("Search failed: {reason}"),
        _ => net.status.clone(),
    };
    let mut status_widget = c.label("status", &status, 80., 435.);
    set(&mut status_widget, "_Font", "fg_mcn14");
    set(&mut status_widget, "_ForeColor", "1 0.65 0.2 1");
    set(&mut status_widget, "ChildOrder", 101);
    Arc::make_mut(state.root.as_mut().unwrap())
        .children
        .push(status_widget);
    Ok(())
}
