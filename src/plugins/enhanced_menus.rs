mod quick_import;

use bevy::prelude::App;

pub(super) const ID: &str = "enhanced-menus";

pub(super) fn add(app: &mut App) {
    quick_import::add(app);
}
