use super::{Draft, Navigation, Page};
use crate::settings::EngineSettings;
use bevy::{
    prelude::*,
    ui_widgets::{
        Slider, SliderPrecision, SliderRange, SliderStep, SliderThumb, SliderValue, TrackClick,
        ValueChange,
    },
};

#[derive(Component, Clone, Copy, Debug)]
pub(super) enum Channel {
    Music,
    Game,
}

impl Channel {
    fn gain_percent(self, s: &EngineSettings) -> f32 {
        match self {
            Self::Music => s.music_volume,
            Self::Game => s.game_volume,
        }
    }
    pub fn position(self, s: &EngineSettings) -> f32 {
        crate::settings::volume_position(self.gain_percent(s))
    }
    fn set_position(self, s: &mut EngineSettings, position: f32) {
        let value = crate::settings::volume_gain_percent(position.round());
        match self {
            Self::Music => s.music_volume = value,
            Self::Game => s.game_volume = value,
        }
    }
}

#[derive(Resource, Clone, Copy, PartialEq)]
pub(crate) struct AudioLevels {
    pub music: f32,
    pub game: f32,
}
impl From<&EngineSettings> for AudioLevels {
    fn from(s: &EngineSettings) -> Self {
        Self {
            music: s.music_volume / 100.,
            game: s.game_volume / 100.,
        }
    }
}
pub(super) fn preview(
    nav: Res<Navigation>,
    draft: Res<Draft>,
    applied: Res<EngineSettings>,
    mut levels: ResMut<AudioLevels>,
) {
    let active = if nav.page == Page::Settings {
        &draft.0
    } else {
        &*applied
    };
    levels.set_if_neq(active.into());
}

#[derive(Component)]
pub(super) struct Fill(Entity);
#[derive(Component)]
pub(super) struct Thumb(Entity);
pub(super) fn spawn(commands: &mut Commands, parent: Entity, channel: Channel) {
    let slider = commands
        .spawn((
            channel,
            Slider {
                track_click: TrackClick::Snap,
                ..default()
            },
            SliderRange::new(0., 100.),
            SliderStep(1.),
            SliderPrecision(0),
            SliderValue(0.),
            Node {
                width: px(246),
                height: px(30),
                align_items: AlignItems::Center,
                ..default()
            },
            ChildOf(parent),
        ))
        .id();
    let track = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: px(6),
                right: px(6),
                height: px(5),
                border_radius: BorderRadius::MAX,
                ..default()
            },
            BackgroundColor(Color::srgb(0.22, 0.26, 0.30)),
            Pickable::IGNORE,
            ChildOf(slider),
        ))
        .id();
    commands.spawn((
        Fill(slider),
        Node {
            width: percent(0),
            height: percent(100),
            border_radius: BorderRadius::MAX,
            ..default()
        },
        BackgroundColor(Color::srgb(0.88, 0.52, 0.18)),
        Pickable::IGNORE,
        ChildOf(track),
    ));
    commands.spawn((
        Thumb(slider),
        SliderThumb,
        Node {
            position_type: PositionType::Absolute,
            width: px(12),
            height: px(18),
            left: percent(0),
            top: px(-6.5),
            margin: UiRect::left(px(-6)),
            border_radius: BorderRadius::all(px(3)),
            ..default()
        },
        BackgroundColor(Color::srgb(1., 0.78, 0.42)),
        Pickable::IGNORE,
        ChildOf(track),
    ));
}

pub(super) fn change(
    event: On<ValueChange<f32>>,
    controls: Query<&Channel>,
    nav: Res<Navigation>,
    mut draft: ResMut<Draft>,
    mut sounds: ResMut<crate::ui_sound::Sounds>,
) {
    if nav.page == Page::Settings
        && event.value.is_finite()
        && let Ok(channel) = controls.get(event.source)
    {
        channel.set_position(&mut draft.0, event.value);
        if matches!(channel, Channel::Game) && event.is_final {
            sounds.play("Sounds/button_click.wav");
        }
    }
}
pub(super) fn sync(
    mut commands: Commands,
    draft: Res<Draft>,
    controls: Query<(Entity, &Channel, &SliderValue)>,
    mut fills: Query<(&Fill, &mut Node)>,
    mut thumbs: Query<(&Thumb, &mut Node), Without<Fill>>,
) {
    if !draft.is_changed() {
        return;
    }
    for (entity, channel, value) in &controls {
        let next = channel.position(&draft.0);
        if value.0 != next {
            commands.entity(entity).insert(SliderValue(next));
        }
    }
    for (fill, mut node) in &mut fills {
        if let Ok((_, channel, _)) = controls.get(fill.0) {
            node.width = percent(channel.position(&draft.0));
        }
    }
    for (thumb, mut node) in &mut thumbs {
        if let Ok((_, channel, _)) = controls.get(thumb.0) {
            node.left = percent(channel.position(&draft.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_audio_tapers_roundtrip_each_position() {
        for channel in [Channel::Music, Channel::Game] {
            let mut s = EngineSettings::default();
            let mut last = 0.;
            let mut previous_step = 0.;
            for position in 0..=100 {
                channel.set_position(&mut s, position as f32);
                let gain = channel.gain_percent(&s);
                assert_eq!(channel.position(&s), position as f32);
                assert!(gain - last >= previous_step);
                previous_step = gain - last;
                last = gain;
            }
            assert!((last - 100.).abs() < 0.001);
        }
    }
}
