//! Soundtrack preference retained for compatibility with existing menu.ron files.
//! All artwork and layout now come from the shared native UI asset resolver.
use crate::Options;
use bevy::prelude::*;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Theme {
    pub music: String,
}
#[derive(Resource)]
pub struct MenuAssets {
    pub theme: Theme,
}
pub fn load(mut commands: Commands, options: Res<Options>) {
    let source = std::fs::read_to_string(options.game_dir.join(".ra2-rs/menu.ron"))
        .unwrap_or_else(|_| include_str!("../../config/menu.ron").into());
    let theme = ron::from_str(&source).expect("Valid menu soundtrack configuration");
    commands.insert_resource(MenuAssets { theme });
}
