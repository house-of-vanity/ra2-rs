//! Shared interaction colors for selection contours and subtle material tint.
use super::Editor;
pub(super) fn color(editor: &Editor) -> [u8; 4] {
    if editor.auto_position_focus && editor.move_grab.is_none() {
        [115, 188, 239, 255]
    } else if editor.pending.is_some() {
        if editor.ghost_valid {
            [160, 224, 179, 255]
        } else {
            [242, 147, 145, 255]
        }
    } else {
        [131, 222, 210, 255]
    }
}
