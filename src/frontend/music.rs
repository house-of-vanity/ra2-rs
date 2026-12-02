//! One looping original menu track. No external player or original executable.
use super::{Navigation, Page, art::MenuAssets};
use crate::{Options, frontend::AudioLevels};
use bevy::{
    audio::{AudioSinkPlayback, Volume},
    prelude::*,
};

#[derive(Component)]
pub struct MenuMusic;
#[derive(Component)]
pub struct WorkshopMusic;

pub fn setup(
    mut commands: Commands,
    mut audio: ResMut<Assets<AudioSource>>,
    assets: Res<MenuAssets>,
    options: Res<Options>,
    levels: Res<AudioLevels>,
    nav: Res<Navigation>,
) {
    for (relative, workshop) in [
        (assets.theme.music.as_str(), false),
        ("Music/Workshop/Deep inside the Bot Lab.mp3", true),
    ] {
        let path = options.game_dir.join(relative);
        match std::fs::read(&path) {
            Ok(bytes) => {
                let handle = audio.add(AudioSource {
                    bytes: bytes.into(),
                });
                let in_workshop = nav.page == Page::Workshop
                    || (nav.page == Page::Settings && nav.back == Page::Workshop);
                let mut entity = commands.spawn((
                    AudioPlayer::new(handle),
                    PlaybackSettings {
                        paused: workshop != in_workshop,
                        volume: Volume::Linear(levels.music),
                        ..PlaybackSettings::LOOP
                    },
                ));
                if workshop {
                    entity.insert(WorkshopMusic);
                } else {
                    entity.insert(MenuMusic);
                }
                info!("UI music: {}", path.display());
            }
            Err(e) => warn!("Cannot load UI music {}: {e}", path.display()),
        }
    }
}

#[allow(clippy::type_complexity, reason = "Two distinct UI music channels")]
pub fn synchronize(
    nav: Res<Navigation>,
    levels: Res<AudioLevels>,
    mut sinks: Query<
        (&mut AudioSink, Option<&WorkshopMusic>),
        Or<(With<MenuMusic>, With<WorkshopMusic>)>,
    >,
) {
    let in_workshop =
        nav.page == Page::Workshop || (nav.page == Page::Settings && nav.back == Page::Workshop);
    for (mut sink, workshop) in &mut sinks {
        let in_match = matches!(nav.page, Page::Match | Page::Results | Page::Pause)
            || (nav.page == Page::Settings && matches!(nav.back, Page::Match | Page::Pause));
        let playing = !in_match && workshop.is_some() == in_workshop;
        sink.set_volume(Volume::Linear(levels.music));
        if playing && sink.is_paused() {
            sink.play();
        }
        if !playing && !sink.is_paused() {
            sink.pause();
        }
    }
}
