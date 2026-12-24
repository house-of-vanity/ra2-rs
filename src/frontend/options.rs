//! Engine preferences bound to the same native controls as HQ and the workshop.
use super::{Draft, Navigation, Page};
use crate::{
    legacy_ui::{
        self, State, UiEvent,
        assets::LegacyAssets,
        controls::{Controls, node},
        widgets::patch,
    },
    settings::EngineSettings,
};
use bevy::prelude::*;
use std::sync::Arc;

#[derive(Resource, Default)]
pub(crate) struct OptionsUi(pub State);
#[derive(Resource, Default, PartialEq, Clone, Copy)]
pub(super) enum Tab {
    #[default]
    Video,
    Audio,
}
const RESOLUTIONS: &[[u32; 2]] = &[
    [800, 600],
    [1024, 768],
    [1280, 720],
    [1280, 800],
    [1366, 768],
    [1600, 900],
    [1920, 1080],
    [2560, 1440],
    [3840, 2160],
];
fn resolutions(settings: &EngineSettings) -> Vec<[u32; 2]> {
    let mut values = RESOLUTIONS.to_vec();
    if !values.contains(&settings.resolution) {
        values.push(settings.resolution);
    }
    values.sort();
    values
}
#[allow(
    clippy::too_many_arguments,
    reason = "Preference controls bind application resources"
)]
pub(super) fn input(
    mut events: ResMut<legacy_ui::Events>,
    mut nav: ResMut<Navigation>,
    mut draft: ResMut<Draft>,
    mut applied: ResMut<EngineSettings>,
    mut tab: ResMut<Tab>,
    mut overlay: ResMut<OptionsUi>,
    mut sounds: ResMut<crate::ui_sound::Sounds>,
    assets: Res<LegacyAssets>,
    mut status: ResMut<super::ui::Status>,
) {
    if nav.page != Page::Settings {
        return;
    }
    for event in std::mem::take(&mut events.0) {
        match event {
            UiEvent::Activate { name, owner, .. } => {
                sounds.play("Sounds/button_click.wav");
                match name.as_str() {
                    "video tab" => {
                        *tab = Tab::Video;
                        overlay.0.popup = None;
                    }
                    "audio tab" => {
                        *tab = Tab::Audio;
                        overlay.0.popup = None;
                    }
                    "ok button" => {
                        super::ui::dispatch(
                            super::ui::Action::Apply,
                            &mut nav,
                            &mut draft,
                            &mut applied,
                            &mut status,
                        );
                        super::ui::dispatch(
                            super::ui::Action::Back,
                            &mut nav,
                            &mut draft,
                            &mut applied,
                            &mut status,
                        );
                    }
                    "cancel button" => {
                        super::ui::dispatch(
                            super::ui::Action::Back,
                            &mut nav,
                            &mut draft,
                            &mut applied,
                            &mut status,
                        );
                    }
                    "settings/fullscreen" => draft.0.fullscreen = !draft.0.fullscreen,
                    "settings/vsync/off" => draft.0.vsync = false,
                    "settings/vsync/on" => draft.0.vsync = true,
                    "settings/shadows/off" => draft.0.shadows = false,
                    "settings/shadows/on" => draft.0.shadows = true,
                    "settings/status_messages/off" => draft.0.status_messages = false,
                    "settings/status_messages/on" => draft.0.status_messages = true,
                    _ => {
                        if let Some(choice) = name
                            .strip_prefix("choice:")
                            .and_then(|s| s.rsplit_once(':'))
                        {
                            let index = choice.1.parse::<usize>().unwrap_or(usize::MAX);
                            match choice.0 {
                                "settings/resolution" if !draft.0.fullscreen => {
                                    if let Some(value) = resolutions(&draft.0).get(index) {
                                        draft.0.resolution = *value;
                                    }
                                }
                                "settings/msaa" => {
                                    if let Some(value) = [1, 2, 4, 8].get(index) {
                                        draft.0.msaa = *value;
                                    }
                                }
                                "settings/appearance" => {
                                    if let Some(value) = assets.appearance_ids().get(index) {
                                        draft.0.ui_appearance = value.clone();
                                    }
                                }
                                _ => (),
                            }
                            overlay.0.popup = None;
                        } else {
                            let dropdown = if owner.starts_with("settings/") {
                                owner
                            } else {
                                name
                            };
                            if overlay.0.choices.contains_key(&dropdown)
                                && !overlay.0.disabled.contains(&dropdown)
                            {
                                overlay.0.popup = if overlay.0.popup.as_ref() == Some(&dropdown) {
                                    None
                                } else {
                                    Some(dropdown)
                                };
                            } else {
                                overlay.0.popup = None;
                            }
                        }
                    }
                }
                overlay.0.revision += 1;
            }
            UiEvent::Value { name, value } => {
                let position = value.parse::<f32>().unwrap_or(0.).clamp(0., 1.) * 100.;
                match name.as_str() {
                    "settings/music" => {
                        draft.0.music_volume =
                            crate::settings::volume_gain_percent(position.round())
                    }
                    "settings/game" => {
                        draft.0.game_volume = crate::settings::volume_gain_percent(position.round())
                    }
                    _ => (),
                }
            }
            UiEvent::Release { name, .. } if name == "settings/game" => {
                sounds.play("Sounds/button_click.wav")
            }
            _ => (),
        }
    }
}

pub(super) fn sync(
    nav: Res<Navigation>,
    draft: Res<Draft>,
    applied: Res<EngineSettings>,
    tab: Res<Tab>,
    mut assets: ResMut<LegacyAssets>,
    mut overlay: ResMut<OptionsUi>,
) {
    // Applying a resource set invalidates only presentation caches. Invalid ids fall
    // back to Original without destroying the player's saved preference.
    if applied.is_changed()
        && let Err(e) = assets.select_appearance(&applied.ui_appearance)
    {
        warn!("{e}; using Original");
        let _ = assets.select_appearance("original");
    }
    if !(nav.is_changed() || draft.is_changed() || tab.is_changed()) {
        return;
    }
    if nav.page != Page::Settings {
        overlay.0.revision += 1;
        return;
    }
    if let Err(e) = build(&assets, &draft.0, *tab, &mut overlay.0) {
        warn!("Options UI: {e}");
    }
}
pub(super) fn build(
    assets: &LegacyAssets,
    settings: &EngineSettings,
    tab: Tab,
    ui: &mut State,
) -> Result<(), String> {
    let controls = Controls(assets);
    let mut frame = (*assets.widget("common/options.gib")?).clone();
    // Both actions use the same reusable button prototype and typography.
    // Hide the imported instances and attach library instances at their native positions.
    patch(&mut frame, "ok button", "Visible", "false");
    patch(&mut frame, "cancel button", "Visible", "false");
    patch(&mut frame, "options content group", "Size", "327 0 202 0");
    ui.rebuild();
    ui.checked.insert("video tab".into(), tab == Tab::Video);
    ui.checked.insert("audio tab".into(), tab == Tab::Audio);
    let mut children = vec![];
    if tab == Tab::Video {
        children.push(controls.label("", "Screen Resolution", 4., 23.));
        children.push(controls.dropdown("settings/resolution", [157., 10., 147., 18.])?);
        ui.values.insert(
            "settings/resolution".into(),
            format!("{}x{}", settings.resolution[0], settings.resolution[1]),
        );
        ui.choices.insert(
            "settings/resolution".into(),
            resolutions(settings)
                .iter()
                .map(|r| format!("{}x{}", r[0], r[1]))
                .collect(),
        );
        if settings.fullscreen {
            ui.disabled.insert("settings/resolution".into());
        }
        children.push(controls.checkbox("settings/fullscreen", [158., 35., 16., 16.])?);
        children.push(controls.label("", "Fullscreen", 182., 48.));
        ui.checked
            .insert("settings/fullscreen".into(), settings.fullscreen);
        for (key, caption, enabled, y) in [
            ("vsync", "VSync", settings.vsync, 67.),
            ("shadows", "Shadows", settings.shadows, 119.),
            (
                "status_messages",
                "Status Messages",
                settings.status_messages,
                145.,
            ),
        ] {
            children.push(controls.label("", caption, 4., y + 13.));
            for (suffix, label, x, checked) in
                [("off", "Off", 157., !enabled), ("on", "On", 246., enabled)]
            {
                let name = format!("settings/{key}/{suffix}");
                children.push(controls.radio(&name, [x, y, 16., 16.])?);
                children.push(controls.label("", label, x + 24., y + 13.));
                ui.checked.insert(name, checked);
            }
        }
        children.push(controls.label("", "Anti-aliasing", 4., 106.));
        children.push(controls.dropdown("settings/msaa", [157., 93., 147., 18.])?);
        ui.values.insert(
            "settings/msaa".into(),
            if settings.msaa == 1 {
                "Off".into()
            } else {
                format!("MSAA {}x", settings.msaa)
            },
        );
        ui.choices.insert(
            "settings/msaa".into(),
            vec![
                "Off".into(),
                "MSAA 2x".into(),
                "MSAA 4x".into(),
                "MSAA 8x".into(),
            ],
        );
        if assets.appearance_ids().len() > 1 {
            children.push(controls.label("", "Interface", 4., 184.));
            children.push(controls.dropdown("settings/appearance", [157., 171., 147., 18.])?);
            ui.values
                .insert("settings/appearance".into(), settings.ui_appearance.clone());
            ui.choices
                .insert("settings/appearance".into(), assets.appearance_ids());
        }
    } else {
        for (key, label, gain, y) in [
            ("music", "Music Volume", settings.music_volume, 30.),
            ("game", "Sound Effects", settings.game_volume, 100.),
        ] {
            children.push(controls.label("", label, 4., y));
            let name = format!("settings/{key}");
            children.push(controls.slider(&name, [4., y + 12., 300., 22.])?);
            let position = crate::settings::volume_position(gain);
            ui.values.insert(name, (position / 100.).to_string());
            children.push(controls.label("", &format!("{position:.0}%"), 267., y));
        }
    }
    ui.slots.insert(
        "options content group".into(),
        Arc::new(node(
            "Group",
            "settings/content",
            [0., 0., 327., 202.],
            children,
        )),
    );
    frame
        .children
        .push(controls.button("ok button", "OK", [226., 268., 75., 22.])?);
    frame
        .children
        .push(controls.button("cancel button", "Cancel", [312., 268., 75., 22.])?);
    ui.dialogs.push(Arc::new(frame));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn controls_update_draft_cancel_discards_and_ok_commits() {
        let mut app = App::new();
        let saved = EngineSettings::default();
        app.insert_resource(Navigation {
            page: Page::Settings,
            back: Page::Workshop,
        })
        .insert_resource(saved.clone())
        .insert_resource(Draft(saved.clone()))
        .init_resource::<legacy_ui::Events>()
        .init_resource::<OptionsUi>()
        .init_resource::<Tab>()
        .init_resource::<LegacyAssets>()
        .init_resource::<crate::ui_sound::Sounds>()
        .init_resource::<super::super::ui::Status>()
        .add_systems(Update, input);
        let click = |app: &mut App, name: &str| {
            app.world_mut()
                .resource_mut::<legacy_ui::Events>()
                .0
                .push(UiEvent::Activate {
                    name: name.into(),
                    owner: String::new(),
                    point: Vec2::ZERO,
                    double: false,
                });
            app.update();
        };
        click(&mut app, "settings/vsync/on");
        assert!(app.world().resource::<Draft>().0.vsync);
        assert_eq!(*app.world().resource::<EngineSettings>(), saved);
        click(&mut app, "cancel button");
        assert_eq!(app.world().resource::<Navigation>().page, Page::Workshop);
        assert_eq!(*app.world().resource::<EngineSettings>(), saved);
        app.world_mut().resource_mut::<Navigation>().page = Page::Settings;
        click(&mut app, "choice:settings/msaa:3");
        click(&mut app, "settings/status_messages/off");
        app.world_mut()
            .resource_mut::<legacy_ui::Events>()
            .0
            .push(UiEvent::Value {
                name: "settings/music".into(),
                value: "0.5".into(),
            });
        app.update();
        let draft = app.world().resource::<Draft>().0.clone();
        assert_eq!(draft.msaa, 8);
        assert!(!draft.status_messages);
        assert_eq!(
            draft.music_volume,
            crate::settings::volume_gain_percent(50.)
        );
        click(&mut app, "ok button");
        assert_eq!(*app.world().resource::<EngineSettings>(), draft);
    }
    #[test]
    fn native_options_geometry_fonts_and_resource_swap() {
        let Some(root) = std::env::var_os("RA2_GAME_DIR") else {
            return;
        };
        let mut assets = LegacyAssets::load(std::path::Path::new(&root)).unwrap();
        let mut ui = State::default();
        let settings = EngineSettings::default();
        let main = assets.widget("mainmenu/mainmenu.gib").unwrap();
        ui.root = Some(main);
        let main = legacy_ui::layout::compose(&assets, &ui, 800, 600);
        save_bmp(&main.pixels, "main.bmp");
        for (tab, file) in [
            (Tab::Video, "options-video.bmp"),
            (Tab::Audio, "options-audio.bmp"),
        ] {
            build(&assets, &settings, tab, &mut ui).unwrap();
            let frame = legacy_ui::layout::compose(&assets, &ui, 800, 600);
            assert!(frame.hits.iter().any(|h| h.name == "ok button"));
            for h in &frame.hits {
                assert!(
                    !h.rect.intersect(h.clip).is_empty(),
                    "Clipped control {}",
                    h.name
                );
            }
            let expected = if tab == Tab::Video {
                "settings/resolution"
            } else {
                "settings/music"
            };
            assert!(frame.hits.iter().any(|h| h.name == expected));
            save_bmp(&frame.pixels, file);
        }
        build(&assets, &settings, Tab::Video, &mut ui).unwrap();
        ui.popup = Some("settings/msaa".into());
        ui.focused = "preserved".into();
        let old = legacy_ui::layout::compose(&assets, &ui, 800, 600);
        assert_eq!(old.hits.iter().filter(|h| h.kind == "Choice").count(), 4);
        assert!(assets.select_appearance("missing").is_err());
        assets.select_appearance("original").unwrap();
        let new = legacy_ui::layout::compose(&assets, &ui, 800, 600);
        assert_eq!(old.pixels.rgba, new.pixels.rgba);
        assert_eq!(ui.focused, "preserved");
        assert_eq!(ui.popup.as_deref(), Some("settings/msaa"));
        let cold_font = assets.font("fg_mcn16").unwrap();
        let warm = LegacyAssets::load(std::path::Path::new(&root)).unwrap();
        assert_eq!(cold_font.rgba, warm.font("fg_mcn16").unwrap().rgba);
        assert_eq!(
            cold_font.measure("Robot Workshop"),
            warm.font("fg_mcn16").unwrap().measure("Robot Workshop")
        );
    }
    fn save_bmp(p: &legacy_ui::canvas::Pixels, file: &str) {
        let row = (p.width * 3).div_ceil(4) * 4;
        let mut data = vec![0u8; 54 + row * p.height];
        data[..2].copy_from_slice(b"BM");
        let size = data.len() as u32;
        for (offset, value) in [
            (2, size),
            (10, 54),
            (14, 40),
            (18, p.width as u32),
            (22, p.height as u32),
        ] {
            data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        data[26] = 1;
        data[28] = 24;
        for y in 0..p.height {
            for x in 0..p.width {
                let src = (y * p.width + x) * 4;
                let dst = 54 + (p.height - 1 - y) * row + x * 3;
                data[dst..dst + 3].copy_from_slice(&[
                    p.rgba[src + 2],
                    p.rgba[src + 1],
                    p.rgba[src],
                ]);
            }
        }
        std::fs::create_dir_all("logs/ui-reference").unwrap();
        std::fs::write(std::path::Path::new("logs/ui-reference").join(file), data).unwrap();
    }
}
