//! Main menu bindings; its visual tree uses the same asset resolver as workshop.
use super::{
    Draft, Navigation, Page,
    ui::{self, Action, Status},
};
use crate::{
    legacy_ui::{Events, State, UiEvent, assets::LegacyAssets},
    settings::EngineSettings,
};
use bevy::prelude::*;

#[allow(
    clippy::too_many_arguments,
    reason = "Native menu bindings and application resources"
)]
pub(super) fn input(
    mut events: ResMut<Events>,
    mut nav: ResMut<Navigation>,
    mut draft: ResMut<Draft>,
    mut settings: ResMut<EngineSettings>,
    mut ui: ResMut<State>,
    assets: Res<LegacyAssets>,
    mut exit: MessageWriter<crate::shutdown::ExitRequest>,
    mut sounds: ResMut<crate::ui_sound::Sounds>,
    mut status: ResMut<Status>,
) {
    if nav.page != Page::Main {
        return;
    }
    for event in std::mem::take(&mut events.0) {
        if let UiEvent::Activate { name, .. } = event {
            sounds.play("Sounds/button_click.wav");
            let action = match name.as_str() {
                "Team HQ button" => Some(Action::Workshop),
                "exhibition button" => Some(Action::Exhibition),
                "Multiplayer button" => Some(Action::Multiplayer),
                "Options button" => Some(Action::Settings),
                "Quit button" => Some(Action::Quit),
                _ => None,
            };
            if let Some(action) = action {
                if ui::dispatch(action, &mut nav, &mut draft, &mut settings, &mut status) {
                    exit.write(crate::shutdown::ExitRequest);
                }
                continue;
            }
            match name.as_str() {
                "credits button" => {
                    if let Ok(credits) = assets.widget("common/credits.gib") {
                        ui.dialogs.push(credits);
                        ui.revision += 1;
                    }
                }
                _ if !ui.dialogs.is_empty() => {
                    ui.dialogs.clear();
                    ui.revision += 1;
                }
                _ => (),
            }
        }
    }
}
pub(super) fn sync(
    nav: Res<Navigation>,
    assets: Res<LegacyAssets>,
    mut ui: ResMut<State>,
    mut visible: Local<bool>,
) {
    let active = nav.page == Page::Main || (nav.page == Page::Settings && nav.back == Page::Main);
    if active && !*visible {
        ui.rebuild();
        ui.root = assets.widget("mainmenu/mainmenu.gib").ok();
    }
    *visible = active;
}
