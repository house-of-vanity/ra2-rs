//! Connection hub for this engine: LAN discovery, invite codes and direct IP.
//! It binds only real transport capabilities, without the obsolete GameSpy flow.
use super::*;
use crate::legacy_ui::{
    Cell, State,
    assets::LegacyAssets,
    controls::{Controls, set},
    widgets::visible,
};
const WIDTHS: [f32; 5] = [146., 56., 112., 44., 50.];
pub(super) fn build(
    net: &Multiplayer,
    assets: &LegacyAssets,
    state: &mut State,
    dots: usize,
) -> Result<(), String> {
    let c = Controls(assets);
    let mut root = (*assets.widget("multiplayer/multiplayer.gib")?).clone();
    crate::legacy_ui::widgets::remove(&mut root,"Gamespy Logo [Image]");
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
        c.label("", "Local Network", 80., 170.),
        c.button("Refresh button", "Refresh", [390., 154., 98., 24.])?,
        c.label("", "Available matches on your network", 80., 198.),
        c.table("heading grid", [80., 214., 408., 24.], &WIDTHS, true),
        c.panel("server table background", [80., 238., 408., 176.], vec![]),
        c.table("server listbox", [80., 238., 408., 176.], &WIDTHS, false),
        c.button("IP connect button", "Connect by IP", [80., 449., 138., 28.])?,
        c.button("Join game button", "Join Selected", [350., 449., 138., 28.])?,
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
        "Use a room code for Internet play, or an IP address for a direct connection.",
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
        ["Game", "Players", "Address", "Port", "Link"]
            .into_iter()
            .map(|label| Cell {
                label: label.into(),
                ..default()
            })
            .collect(),
    );
    let mut rows: Vec<Cell> = net
        .server_list
        .iter()
        .flat_map(|(addr, ad)| {
            let selected = net.selected_server == Some(*addr);
            [
                ad.name.clone(),
                format!("{}/{}", ad.occupied, ad.capacity),
                addr.ip().to_string(),
                addr.port().to_string(),
                "LAN".into(),
            ]
            .into_iter()
            .map(move |label| Cell {
                key: format!("server:{addr}"),
                label,
                selected,
                ..default()
            })
        })
        .collect();
    let progress = match &net.search {
        SearchState::Searching { .. } => Some(format!("Searching{}", ".".repeat(dots))),
        SearchState::Finished if rows.is_empty() => Some("No LAN games found".into()),
        SearchState::Failed(_) => Some("Search unavailable".into()),
        _ => None,
    };
    // Keep progress distinct from selectable rooms. A complete row also prevents
    // status text from masquerading as connection details in adjacent columns.
    if let Some(label) = progress {
        rows.push(Cell { label, ..default() });
    }
    state.cells.insert("server listbox".into(), rows);
    if net
        .selected_server
        .is_none_or(|addr| !net.server_list.contains_key(&addr))
    {
        state.disabled.insert("Join game button".into());
    }
    let status = match &net.search {
        SearchState::Failed(reason) => format!("LAN search failed: {reason}"),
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
