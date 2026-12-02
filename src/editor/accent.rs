//! Shared interaction colors for selection contours and subtle material tint.
use super::Editor;
pub(super) fn color(editor: &Editor) -> [u8; 4] {
    if editor.auto_position_focus {
        [115, 188, 239, 255]
    } else if editor.moving.is_some() {
        [187, 165, 245, 255]
    } else if editor.pending.is_some() {
        [115, 188, 239, 255]
    } else {
        [131, 222, 210, 255]
    }
}
