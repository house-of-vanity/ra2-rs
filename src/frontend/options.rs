//! Engine preferences bound to the same native controls as HQ and the workshop.
use super::{Draft, Navigation, Page};
use crate::{
    legacy_ui::{
        self, Cell, State, UiEvent,
        assets::LegacyAssets,
        controls::{Controls, decorated, node, set},
        widgets::patch,
    },
    settings::EngineSettings,
};
use bevy::prelude::*;
use ra2_formats::gib::Widget;
use std::{collections::BTreeSet, sync::Arc};

#[derive(Resource, Default)]
pub(crate) struct OptionsUi(pub State);
#[derive(Resource, Default, PartialEq, Clone, Copy)]
pub(super) enum Tab {
    #[default]
    Video,
    Audio,
    Plugins,
}
#[derive(Resource, Default)]
pub(crate) struct PluginList {
    pub list: Vec<PluginItem>,
    pub this_run: BTreeSet<String>,
}
#[derive(Clone, Copy)]
pub(crate) struct PluginItem {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
}
const PLUGIN_LIST: &str = "settings/plugins";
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
                    "plugins tab" => {
                        *tab = Tab::Plugins;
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
                    "settings/diagnostics/off" => draft.0.diagnostics = false,
                    "settings/diagnostics/on" => draft.0.diagnostics = true,
                    _ if name.starts_with("plugin:") => {
                        let id = &name["plugin:".len()..];
                        if !draft.0.plugins.remove(id) {
                            draft.0.plugins.insert(id.into());
                        }
                    }
                    _ if owner == PLUGIN_LIST => {
                        let row = overlay.0.scroll.entry(owner).or_default();
                        if name.ends_with("Less") {
                            *row = row.saturating_sub(1);
                        } else if name.ends_with("Down") {
                            *row += 1;
                        }
                    }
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
    plugins: Res<PluginList>,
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
    if let Err(e) = build(&assets, &draft.0, *tab, &plugins, &mut overlay.0) {
        warn!("Options UI: {e}");
    }
}
fn build(
    assets: &LegacyAssets,
    settings: &EngineSettings,
    tab: Tab,
    plugins: &PluginList,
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
    if !plugins.list.is_empty() {
        plugins_tab(&mut frame, assets, tab == Tab::Plugins, ui);
    }
    let mut children = vec![];
    if tab == Tab::Plugins {
        children.push(plugin_list(&controls, settings, plugins, ui)?);
    } else if tab == Tab::Video {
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
            ("diagnostics", "Status Messages", settings.diagnostics, 145.),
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

fn plugins_tab(frame: &mut Widget, assets: &LegacyAssets, selected: bool, ui: &mut State) {
    let Some(mut tab) = decorated(frame, "audio tab").cloned() else {
        return;
    };
    for (name, x) in [("video tab", 4), ("audio tab", 89)] {
        patch(frame, name, "Position", &format!("{x} 0 8 0"));
    }
    set(&mut tab, "Name", "plugins tab");
    set(&mut tab, "Position", "174 0 8 0");
    for picture in &mut tab.children {
        let ink = picture.value("_ForeColor").to_string();
        let lit = picture.value("_Filename").ends_with("bc.bmp");
        let mut face = node("Rectangle", "", [0., 0., 80., 32.], vec![]);
        set(&mut face, "Filled", "true");
        let strength = ink.rsplit(' ').next().unwrap_or("1");
        let shade = if lit {
            "0.38 0.33 0.56"
        } else {
            "0.36 0.36 0.36"
        };
        set(&mut face, "FillColor", format!("{shade} {strength}"));
        set(&mut face, "BorderWidth", 1);
        set(&mut face, "BorderColor", format!("0.2 0.2 0.2 {strength}"));
        let mut gear = node("Image", "", [4., 4., 24., 24.], vec![]);
        set(&mut gear, "_Filename", "common/little_gear.tga");
        set(&mut gear, "_Alpha", "true");
        set(&mut gear, "_ForeColor", &ink);
        let mut caption = Controls(assets).label("", "Plugins", 30., 21.);
        set(&mut caption, "_Font", "fg_dcn16");
        set(&mut caption, "_ForeColor", &ink);
        *picture = node("Group", "", [0., 0., 80., 32.], vec![face, gear, caption]);
    }
    ui.checked.insert("plugins tab".into(), selected);
    fn add(w: &mut Widget, group: &str, tab: &mut Option<Widget>) {
        if w.name() == group {
            w.children.extend(tab.take());
        }
        for inner in w.wrapped.as_deref_mut().into_iter().chain(&mut w.children) {
            add(inner, group, tab);
        }
    }
    add(frame, "option category", &mut Some(tab));
}
fn plugin_list(
    controls: &Controls,
    settings: &EngineSettings,
    plugins: &PluginList,
    ui: &mut State,
) -> Result<Widget, String> {
    const SIZE: [f32; 2] = [312., 198.];
    let mut list = controls.prototype(
        "botlab/importbot.gib",
        "file list",
        PLUGIN_LIST,
        [0., 0., SIZE[0], SIZE[1]],
    )?;
    patch(&mut list, PLUGIN_LIST, "RowHeight", "33");
    patch(&mut list, PLUGIN_LIST, "BorderWidth", "0");
    let mut layer = Some(&mut list);
    while let Some(widget) = layer {
        set(widget, "Position", "0 0 0 0");
        set(widget, "Size", format!("{} 0 {} 0", SIZE[0], SIZE[1]));
        layer = widget.wrapped.as_deref_mut();
    }
    let mut rows = vec![];
    for item in &plugins.list {
        let fixed = plugins.this_run.contains(item.id);
        let switch = format!("{PLUGIN_LIST}/{}", item.id);
        ui.checked
            .insert(switch.clone(), fixed || settings.plugins.contains(item.id));
        let description = if fixed {
            "On until the game closes (--plugins)"
        } else {
            item.description
        };
        let mut small = controls.label("", description, 26., 28.);
        set(&mut small, "_Font", "fg_mcn14");
        set(&mut small, "_ForeColor", "0.75 0.75 0.75 1");
        let row = vec![
            controls.checkbox(&switch, [4., 8., 16., 16.])?,
            controls.label("", item.name, 26., 14.),
            small,
        ];
        rows.push(Cell {
            key: if fixed {
                String::new()
            } else {
                format!("plugin:{}", item.id)
            },
            template: Some(Arc::new(node("Group", "", [0., 0., 0., 0.], row))),
            ..default()
        });
    }
    ui.cells.insert(PLUGIN_LIST.into(), rows);
    Ok(list)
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
        assert_eq!(
            draft.music_volume,
            crate::settings::volume_gain_percent(50.)
        );
        click(&mut app, "ok button");
        assert_eq!(*app.world().resource::<EngineSettings>(), draft);
    }
    #[test]
    fn plugins_switch_in_the_draft_and_apply_on_ok_only() {
        let mut app = App::new();
        let saved = EngineSettings {
            plugins: ["b".into(), "from-another-build".into()].into(),
            ..default()
        };
        app.insert_resource(Navigation {
            page: Page::Settings,
            back: Page::Pause,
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
        let click = |app: &mut App, name: &str, owner: &str| {
            app.world_mut()
                .resource_mut::<legacy_ui::Events>()
                .0
                .push(UiEvent::Activate {
                    name: name.into(),
                    owner: owner.into(),
                    point: Vec2::ZERO,
                    double: false,
                });
            app.update();
        };
        let applied = |app: &App| app.world().resource::<EngineSettings>().plugins.clone();
        click(&mut app, "plugins tab", "");
        assert!(*app.world().resource::<Tab>() == Tab::Plugins);
        click(&mut app, "plugin:a", PLUGIN_LIST);
        click(&mut app, "plugin:b", PLUGIN_LIST);
        assert_eq!(applied(&app), saved.plugins);
        click(&mut app, "cancel button", "");
        assert_eq!(applied(&app), saved.plugins);

        app.world_mut().resource_mut::<Navigation>().page = Page::Settings;
        app.world_mut().resource_mut::<Draft>().0 = saved;
        click(&mut app, "plugin:a", PLUGIN_LIST);
        click(&mut app, "plugin:b", PLUGIN_LIST);
        click(&mut app, "ok button", "");
        assert!(applied(&app).iter().eq(["a", "from-another-build"]));

        let scroll = |app: &App| app.world().resource::<OptionsUi>().0.scroll[PLUGIN_LIST];
        app.world_mut().resource_mut::<Navigation>().page = Page::Settings;
        click(&mut app, "settings/plugins/Down", PLUGIN_LIST);
        assert_eq!(scroll(&app), 1);
        click(&mut app, "settings/plugins/Less", PLUGIN_LIST);
        assert_eq!(scroll(&app), 0);
    }
    #[test]
    fn the_plugins_tab_lists_what_is_installed_beside_the_original_tabs() {
        let Some(root) = std::env::var_os("RA2_GAME_DIR") else {
            return;
        };
        let assets = LegacyAssets::load(std::path::Path::new(&root)).unwrap();
        let list = ["a", "b", "c", "d", "e", "f", "g", "h"].map(|id| PluginItem {
            id,
            name: "Battle Commentary",
            description: "The announcer remarks on hits, flips and knockouts",
        });
        let plugins = PluginList {
            list: list.into(),
            this_run: ["c".to_string()].into(),
        };
        let settings = EngineSettings {
            plugins: ["b".into()].into(),
            ..default()
        };
        let mut ui = State::default();
        let show = |ui: &mut State, tab, file| {
            build(&assets, &settings, tab, &plugins, ui).unwrap();
            let frame = legacy_ui::layout::compose(&assets, ui, 800, 600);
            let hits = ["video tab", "audio tab", "plugins tab"]
                .map(|name| frame.hits.iter().find(|h| h.name == name).unwrap().rect);
            assert!(hits[0].max.x < hits[1].min.x && hits[1].max.x < hits[2].min.x);
            for hit in &frame.hits {
                let shown = hit.rect.intersect(hit.clip);
                assert_eq!(shown, hit.rect, "Clipped control {}", hit.name);
            }
            save_bmp(&frame.pixels, file);
            frame
        };
        show(&mut ui, Tab::Video, "options-video-with-plugins.bmp");
        let frame = show(&mut ui, Tab::Plugins, "options-plugins.bmp");
        let rows = |frame: &legacy_ui::layout::Frame| -> Vec<String> {
            let rows = frame.hits.iter().filter(|h| h.kind == "Cell");
            rows.map(|h| h.name.clone()).collect()
        };
        assert_eq!(
            rows(&frame),
            ["plugin:a", "plugin:b", "plugin:d", "plugin:e", "plugin:f"]
        );
        let on = |id: &str| ui.checked[&format!("{PLUGIN_LIST}/{id}")];
        assert_eq!(["a", "b", "c"].map(on), [false, true, true]);
        assert_eq!(frame.scroll_limits[PLUGIN_LIST], 2);
        ui.scroll.insert(PLUGIN_LIST.into(), 2);
        let frame = show(&mut ui, Tab::Plugins, "options-plugins-scrolled.bmp");
        assert!(rows(&frame).contains(&"plugin:h".into()));
    }
    #[test]
    fn native_options_geometry_fonts_and_resource_swap() {
        let Some(root) = std::env::var_os("RA2_GAME_DIR") else {
            return;
        };
        let mut assets = LegacyAssets::load(std::path::Path::new(&root)).unwrap();
        let mut ui = State::default();
        let settings = EngineSettings::default();
        let no_plugins = &PluginList::default();
        let main = assets.widget("mainmenu/mainmenu.gib").unwrap();
        ui.root = Some(main);
        let main = legacy_ui::layout::compose(&assets, &ui, 800, 600);
        save_bmp(&main.pixels, "main.bmp");
        for (tab, file) in [
            (Tab::Video, "options-video.bmp"),
            (Tab::Audio, "options-audio.bmp"),
        ] {
            build(&assets, &settings, tab, no_plugins, &mut ui).unwrap();
            let frame = legacy_ui::layout::compose(&assets, &ui, 800, 600);
            assert!(frame.hits.iter().any(|h| h.name == "ok button"));
            assert!(!frame.hits.iter().any(|h| h.name == "plugins tab"));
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
        build(&assets, &settings, Tab::Video, no_plugins, &mut ui).unwrap();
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
