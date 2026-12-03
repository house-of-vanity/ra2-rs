//! Layout editing: drag to move, corner handle to resize arbitrarily, hold-zone to toggle.
use crate::{
    hit::Px,
    layout::{Layout, MAX_SIZE, MIN_SIZE},
};

/// Square handle in the bottom-right corner of every widget while editing (logical px).
pub const HANDLE: f32 = 30.0;

pub const HOLD_SECONDS: f32 = 0.9;

/// A zone that must be held for a while (top-right corner) to toggle edit mode.
#[derive(Default, Debug)]
pub struct HoldZone {
    held: f32,
    fired: bool,
}

impl HoldZone {
    /// Advances by `dt`; returns `true` exactly once per hold.
    pub fn update(&mut self, down: bool, dt: f32) -> bool {
        if !down {
            *self = Self::default();
            return false;
        }
        self.held += dt;
        if self.held >= HOLD_SECONDS && !self.fired {
            self.fired = true;
            return true;
        }
        false
    }
    /// 0..1 for the progress ring.
    pub fn progress(&self) -> f32 {
        (self.held / HOLD_SECONDS).min(1.0)
    }
}

#[derive(Debug, Clone)]
enum Grab {
    Move { id: String, offset: [f32; 2] },
    Resize { id: String, anchor: [f32; 2] },
}

/// One finger at a time edits the layout.
#[derive(Default, Debug)]
pub struct Editor {
    finger: Option<u64>,
    grab: Option<Grab>,
}

impl Editor {
    pub fn owns(&self, finger: u64) -> bool {
        self.finger == Some(finger)
    }

    /// Starts a grab; handles win over bodies, the topmost (last) widget wins.
    pub fn begin(&mut self, finger: u64, p: [f32; 2], layout: &Layout, window: [f32; 2]) -> bool {
        if self.finger.is_some() {
            return false;
        }
        let rects: Vec<_> = layout
            .items
            .iter()
            .map(|i| (i.id.clone(), Px::from_rect(i.rect, window)))
            .collect();
        let grab = rects
            .iter()
            .rev()
            .find(|(_, r)| {
                (p[0] - (r.cx + r.w / 2.0)).abs() <= HANDLE / 2.0 + 6.0
                    && (p[1] - (r.cy + r.h / 2.0)).abs() <= HANDLE / 2.0 + 6.0
            })
            .map(|(id, r)| Grab::Resize {
                id: id.clone(),
                anchor: [r.cx - r.w / 2.0, r.cy - r.h / 2.0],
            })
            .or_else(|| {
                rects
                    .iter()
                    .rev()
                    .find(|(_, r)| r.contains(p))
                    .map(|(id, r)| Grab::Move {
                        id: id.clone(),
                        offset: [r.cx - p[0], r.cy - p[1]],
                    })
            });
        self.grab = grab;
        if self.grab.is_some() {
            self.finger = Some(finger);
        }
        self.grab.is_some()
    }

    pub fn drag(&mut self, finger: u64, p: [f32; 2], layout: &mut Layout, window: [f32; 2]) {
        if self.finger != Some(finger) {
            return;
        }
        let Some(grab) = self.grab.clone() else {
            return;
        };
        match grab {
            Grab::Move { id, offset } => {
                if let Some(item) = layout.items.iter_mut().find(|i| i.id == id) {
                    let r = Px::from_rect(item.rect, window);
                    let cx = (p[0] + offset[0]).clamp(r.w / 2.0, window[0] - r.w / 2.0);
                    let cy = (p[1] + offset[1]).clamp(r.h / 2.0, window[1] - r.h / 2.0);
                    item.rect.cx = cx / window[0];
                    item.rect.cy = cy / window[1];
                }
            }
            Grab::Resize { id, anchor } => {
                if let Some(item) = layout.items.iter_mut().find(|i| i.id == id) {
                    let lo = MIN_SIZE * window[1];
                    let hi = MAX_SIZE * window[1];
                    let w = (p[0] - anchor[0]).clamp(lo, hi);
                    let h = (p[1] - anchor[1]).clamp(lo, hi);
                    let r = Px {
                        cx: anchor[0] + w / 2.0,
                        cy: anchor[1] + h / 2.0,
                        w,
                        h,
                    };
                    item.rect = r.to_rect(window);
                }
            }
        }
    }

    /// Returns `true` when a grab ended (the caller persists the layout).
    pub fn end(&mut self, finger: u64) -> bool {
        if self.finger == Some(finger) {
            self.finger = None;
            return self.grab.take().is_some();
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Placement, Rect};
    const WINDOW: [f32; 2] = [2000.0, 1000.0];
    fn layout() -> Layout {
        Layout {
            version: 1,
            items: vec![Placement {
                id: "a".into(),
                rect: Rect {
                    cx: 0.5,
                    cy: 0.5,
                    w: 0.2,
                    h: 0.2,
                },
            }],
        }
    }
    #[test]
    fn hold_zone_fires_once_after_a_short_hold_and_resets() {
        let mut z = HoldZone::default();
        assert!(!z.update(true, 0.5));
        assert!(z.update(true, 0.5));
        assert!(!z.update(true, 1.0));
        assert!(!z.update(false, 0.1));
        assert!(!z.update(true, 0.5));
    }
    #[test]
    fn drag_moves_and_clamps_to_the_window() {
        let mut layout = layout();
        let mut e = Editor::default();
        assert!(e.begin(1, [1000.0, 500.0], &layout, WINDOW));
        e.drag(1, [5000.0, -50.0], &mut layout, WINDOW);
        let r = layout.items[0].rect;
        assert!(r.cx <= 1.0 && r.cy >= 0.0);
        assert!(e.end(1));
    }
    #[test]
    fn corner_handle_resizes_width_and_height_independently() {
        let mut layout = layout();
        let mut e = Editor::default();
        // Bottom-right corner of the 200x200 px widget centred at (1000, 500).
        assert!(e.begin(1, [1100.0, 600.0], &layout, WINDOW));
        e.drag(1, [1300.0, 700.0], &mut layout, WINDOW);
        let r = layout.items[0].rect;
        assert!((r.w - 0.4).abs() < 1e-3 && (r.h - 0.3).abs() < 1e-3);
        e.drag(1, [905.0, 405.0], &mut layout, WINDOW);
        assert!(layout.items[0].rect.w >= MIN_SIZE);
    }
}
