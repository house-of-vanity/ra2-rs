use super::{is_on, while_on};
use crate::{
    frontend::{Navigation, Page},
    legacy_ui::{self, Events, State, UiEvent},
    team_hq::{self, Dialog, Headquarters},
    ui_sound::Sounds,
};
use bevy::prelude::*;

pub(super) const ID: &str = "quick-import";
const BUTTON: &str = "import button";

pub(super) fn add(app: &mut App) {
    app.add_systems(
        Update,
        (
            while_on(
                ID,
                choose_slot.after(legacy_ui::Input).before(team_hq::Input),
            ),
            update_button.after(team_hq::sync).before(legacy_ui::Paint),
        ),
    );
}

fn choose_slot(
    nav: Res<Navigation>,
    mut events: ResMut<Events>,
    mut hq: ResMut<Headquarters>,
    mut sounds: ResMut<Sounds>,
) {
    if nav.page != Page::TeamHQ || hq.slot_selected || hq.dialog.is_some() {
        return;
    }
    events.0.retain(|event| {
        if !matches!(event, UiEvent::Activate { name, .. } if name == BUTTON) {
            return true;
        }
        let Some(team) = hq.selected.and_then(|team| hq.teams.records.get(team)) else {
            return true;
        };
        let robots = team.robots();
        if let Some(slot) = (0..6).find(|slot| !robots.contains(slot)) {
            hq.slot = slot;
            return true;
        }
        sounds.play("Sounds/button_click.wav");
        hq.dialog = Some(Dialog::Message(
            "All six robot slots are full. Select the robot you want to replace, then choose Import Bot again.".into(),
        ));
        hq.revision += 1;
        false
    });
}

fn update_button(
    hq: Res<Headquarters>,
    nav: Res<Navigation>,
    mut ui: ResMut<State>,
    settings: Res<crate::settings::EngineSettings>,
    options: Res<crate::Options>,
    mut enabled: Local<bool>,
) {
    if nav.page != Page::TeamHQ || hq.slot_selected {
        return;
    }
    let active = is_on(ID, &settings, &options);
    let changed = if active {
        ui.disabled.remove(BUTTON)
    } else {
        *enabled && ui.disabled.insert(BUTTON.into())
    };
    *enabled = active;
    if changed {
        ui.revision += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Options, settings::EngineSettings};

    fn press(app: &mut App) {
        app.world_mut()
            .resource_mut::<Events>()
            .0
            .push(UiEvent::Activate {
                name: BUTTON.into(),
                owner: String::new(),
                point: Vec2::ZERO,
                double: false,
            });
        app.update();
    }

    #[test]
    fn auto_selection_never_replaces_a_robot_and_switching_off_restores_the_button() {
        let mut app = App::new();
        app.init_resource::<EngineSettings>()
            .init_resource::<Options>()
            .init_resource::<Events>()
            .init_resource::<State>()
            .init_resource::<Sounds>()
            .init_resource::<Headquarters>()
            .insert_resource(Navigation {
                page: Page::TeamHQ,
                back: Page::Main,
            })
            .add_plugins(crate::plugins::PluginLayer);
        app.world_mut().resource_mut::<Headquarters>().selected = Some(0);
        app.world_mut()
            .resource_mut::<State>()
            .disabled
            .insert(BUTTON.into());
        let disabled = |app: &App| app.world().resource::<State>().disabled.contains(BUTTON);
        app.update();
        assert!(disabled(&app));
        app.world_mut()
            .resource_mut::<EngineSettings>()
            .plugins
            .insert(ID.into());
        app.update();
        assert!(!disabled(&app));
        for slot in 0..6 {
            press(&mut app);
            app.world_mut().resource_mut::<Events>().0.clear();
            let mut hq = app.world_mut().resource_mut::<Headquarters>();
            assert_eq!(hq.slot, slot);
            assert!(!hq.slot_selected);
            hq.teams.records[0].set_robot(slot, true).unwrap();
        }
        press(&mut app);
        assert!(app.world().resource::<Events>().0.is_empty());
        assert!(matches!(
            app.world().resource::<Headquarters>().dialog,
            Some(Dialog::Message(_))
        ));
        app.world_mut()
            .resource_mut::<EngineSettings>()
            .plugins
            .clear();
        app.update();
        assert!(disabled(&app));
    }
}
