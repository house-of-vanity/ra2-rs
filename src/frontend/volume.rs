use super::{Draft, Navigation, Page};
use crate::settings::EngineSettings;
use bevy::prelude::*;

#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(super) enum Channel {
    Music,
    Game,
}

#[cfg(test)]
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
