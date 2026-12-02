//! Native modal presentation; match and network state remain in their runtimes.
use super::{
    Draft, Navigation, Page,
    ui::{self, Action, Status},
};
use crate::{
    legacy_ui::{
        Events, State, UiEvent,
        assets::LegacyAssets,
        controls::Controls,
        widgets::{patch, text},
    },
    settings::EngineSettings,
};
use bevy::prelude::*;
use std::sync::Arc;
#[derive(Resource, Default)]
pub(crate) struct PauseUi(pub State);

#[allow(
    clippy::too_many_arguments,
    reason = "Pause actions bind existing match and network services"
)]
pub(super) fn input(
    mut events: ResMut<Events>,
    mut nav: ResMut<Navigation>,
    mut draft: ResMut<Draft>,
    mut settings: ResMut<EngineSettings>,
    mut status: ResMut<Status>,
    mut net: ResMut<crate::multiplayer::Multiplayer>,
    battle: Res<crate::battle::Session>,
    mut exit: MessageWriter<crate::shutdown::ExitRequest>,
    mut sounds: ResMut<crate::ui_sound::Sounds>,
) {
    if nav.page != Page::Pause {
        return;
    }
    for event in std::mem::take(&mut events.0) {
        if let UiEvent::Activate { name, .. } = event {
            let action = match name.as_str() {
                "resume button" => Action::Resume,
                "options button" => Action::Settings,
                "quit button" => Action::Quit,
                "end match button" => {
                    if battle.network {
                        net.return_lobby();
                        nav.page = Page::Multiplayer;
                    } else {
                        nav.page = Page::Exhibition;
                    }
                    sounds.play("Sounds/button_click.wav");
                    continue;
                }
                "pause match button" if battle.network && battle.authority && net.host => {
                    let tick = net.tick;
                    let paused = !net.paused;
                    net.pause(tick, paused);
                    continue;
                }
                _ => continue,
            };
            sounds.play("Sounds/button_click.wav");
            if ui::dispatch(action, &mut nav, &mut draft, &mut settings, &mut status) {
                exit.write(crate::shutdown::ExitRequest);
            }
        }
    }
}
pub(super) fn sync(
    nav: Res<Navigation>,
    battle: Res<crate::battle::Session>,
    net: Res<crate::multiplayer::Multiplayer>,
    assets: Res<LegacyAssets>,
    mut modal: ResMut<PauseUi>,
    mut last: Local<Option<(bool, bool)>>,
) {
    let active = nav.page == Page::Pause || (nav.page == Page::Settings && nav.back == Page::Pause);
    if !active {
        *last = None;
        return;
    }
    let stamp = (battle.network && battle.authority, net.paused);
    if *last == Some(stamp) {
        return;
    }
    *last = Some(stamp);
    modal.0.rebuild();
    let Ok(dialog) = assets.widget("common/ingame_dialog.gib") else {
        return;
    };
    let mut dialog = (*dialog).clone();
    if battle.network {
        text(&mut dialog, "end match button", "Leave Match");
    }
    if stamp.0 {
        patch(&mut dialog, "in game popup win", "Size", "160 0 246 0");
        patch(&mut dialog, "background group", "Size", "159 0 245 0");
        patch(&mut dialog, "quit button", "Position", "26 0 208 0");
        if let Ok(button) = Controls(&assets).button(
            "pause match button",
            if net.paused {
                "Unpause Match"
            } else {
                "Pause Match"
            },
            [26., 170., 110., 24.],
        ) {
            dialog.children.push(button);
        }
    }
    modal.0.dialogs.push(Arc::new(dialog));
}
