//! Original game files for the ignored tests. With only the stock game, run
//! `cargo test -- --ignored --skip anusai`: those tests need robots from the author's saves.
use std::path::{Path, PathBuf};

/// RA2_GAME_DIR, or a RobotArena2 folder beside this checkout.
pub fn game_dir() -> PathBuf {
    std::env::var_os("RA2_GAME_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../RobotArena2"),
        PathBuf::from,
    )
}
