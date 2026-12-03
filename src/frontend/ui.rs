use super::{Draft, MenuCamera, Navigation, Page};
use crate::settings::EngineSettings;
use bevy::prelude::*;

#[derive(Component)]
pub(super) struct MenuVersion;
#[derive(Resource, Default)]
pub struct Status(pub String);

#[derive(Component, Clone, Copy, Debug)]
pub enum Action {
    Workshop,
    Resume,
    Exhibition,
    Multiplayer,

    Settings,
    Back,

    Quit,
    Apply,
}
pub(super) fn setup(mut commands: Commands) {
    commands.init_resource::<Status>();
    let camera = commands
        .spawn((
            MenuCamera,
            Camera2d,
            IsDefaultUiCamera,
            Camera {
                order: 10,
                ..default()
            },
            Msaa::Off,
        ))
        .id();
    commands.spawn((
        MenuVersion,
        UiTargetCamera(camera),
        GlobalZIndex(30),
        bevy::picking::Pickable::IGNORE,
        Node {
            position_type: PositionType::Absolute,
            left: px(0),
            width: percent(100),
            bottom: percent(6.4),
            ..default()
        },
        TextLayout::justify(Justify::Center),
        Text::new(concat!("v", env!("CARGO_PKG_VERSION"))),
        TextFont {
            font_size: FontSize::Px(12.0),
            ..default()
        },
        TextColor(Color::srgb(0.82, 0.82, 0.82)),
        bevy::ui::widget::TextShadow {
            offset: Vec2::ONE,
            color: Color::BLACK,
        },
    ));
}

pub(super) fn dispatch(
    action: Action,
    nav: &mut Navigation,
    draft: &mut Draft,
    applied: &mut EngineSettings,
    status: &mut Status,
) -> bool {
    status.0.clear();
    match action {
        Action::Workshop => nav.page = Page::TeamSelect,
        Action::Exhibition => nav.page = Page::Exhibition,
        Action::Multiplayer => nav.page = Page::Multiplayer,

        Action::Resume => {
            nav.page = Page::Match;
        }
        Action::Settings => {
            nav.back = nav.page;
            nav.page = Page::Settings;
            draft.0 = applied.clone();
        }
        Action::Back => nav.page = nav.back,

        Action::Quit => return true,

        Action::Apply => {
            *applied = draft.0.clone();
            status.0 = "Settings applied.".into();
        }
    }
    false
}

pub(super) fn refresh(
    nav: Res<Navigation>,
    mut version: Single<&mut Visibility, With<MenuVersion>>,
) {
    if nav.is_changed() {
        **version = if nav.page == Page::Match {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn team_hq_opens_team_selection_before_workshop() {
        let mut nav = Navigation {
            page: Page::Main,
            back: Page::Main,
        };
        let mut applied = EngineSettings::default();
        let mut draft = Draft(applied.clone());
        dispatch(
            Action::Workshop,
            &mut nav,
            &mut draft,
            &mut applied,
            &mut Status::default(),
        );
        assert_eq!(nav.page, Page::TeamSelect);
    }
    #[test]
    fn cancelling_settings_keeps_applied_values_and_returns_to_pause() {
        let mut nav = Navigation {
            page: Page::Pause,
            back: Page::Main,
        };
        let mut applied = EngineSettings::default();
        let saved = applied.clone();
        let mut draft = Draft(applied.clone());
        let mut status = Status::default();
        dispatch(
            Action::Settings,
            &mut nav,
            &mut draft,
            &mut applied,
            &mut status,
        );
        draft.0.vsync = !draft.0.vsync;
        assert_ne!(draft.0.vsync, applied.vsync);
        dispatch(
            Action::Back,
            &mut nav,
            &mut draft,
            &mut applied,
            &mut status,
        );
        assert_eq!(nav.page, Page::Pause);
        assert_eq!(applied, saved);
        dispatch(
            Action::Settings,
            &mut nav,
            &mut draft,
            &mut applied,
            &mut status,
        );
        assert_eq!(draft.0, saved);
    }
}
