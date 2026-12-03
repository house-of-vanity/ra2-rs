//! Touch to widget resolution with generous but non-overlapping catch zones.
use crate::layout::Rect;

/// Rectangle in logical pixels (centre + size).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Px {
    pub cx: f32,
    pub cy: f32,
    pub w: f32,
    pub h: f32,
}

impl Px {
    pub fn from_rect(rect: Rect, window: [f32; 2]) -> Self {
        Self {
            cx: rect.cx * window[0],
            cy: rect.cy * window[1],
            w: rect.w * window[1],
            h: rect.h * window[1],
        }
    }
    pub fn to_rect(self, window: [f32; 2]) -> Rect {
        Rect {
            cx: self.cx / window[0],
            cy: self.cy / window[1],
            w: self.w / window[1],
            h: self.h / window[1],
        }
    }
    /// Distance from `p` to the rectangle (0 inside).
    pub fn distance(&self, p: [f32; 2]) -> f32 {
        let dx = ((p[0] - self.cx).abs() - self.w / 2.0).max(0.0);
        let dy = ((p[1] - self.cy).abs() - self.h / 2.0).max(0.0);
        dx.hypot(dy)
    }
    pub fn contains(&self, p: [f32; 2]) -> bool {
        self.distance(p) == 0.0
    }
    fn centre_distance(&self, p: [f32; 2]) -> f32 {
        (p[0] - self.cx).hypot(p[1] - self.cy)
    }
}

/// Smallest comfortable touch target (logical px, ~48 dp).
pub const MIN_TARGET: f32 = 48.0;
/// Extra catch margin around a widget on top of the minimum target.
pub const EXTRA_REACH: f32 = 10.0;

/// Maximum distance at which a widget still catches a touch. A small widget placed as a
/// deliberate touch centre keeps a [`MIN_TARGET`]-sized zone; between neighbours the zone
/// ends where the other widget becomes closer, so zones never overlap.
pub fn reach(rect: &Px) -> f32 {
    ((MIN_TARGET - rect.w.min(rect.h)) / 2.0).max(0.0) + EXTRA_REACH
}

/// Index of the widget caught by `p`: the smaller distance wins (inside is distance 0), ties go
/// to the nearer centre, and a widget only catches within its [`reach`].
pub fn resolve(p: [f32; 2], rects: &[Px]) -> Option<usize> {
    let mut best: Option<(usize, f32, f32)> = None;
    for (i, rect) in rects.iter().enumerate() {
        let d = rect.distance(p);
        if d > reach(rect) {
            continue;
        }
        let c = rect.centre_distance(p);
        if best.is_none_or(|(_, bd, bc)| d < bd || (d == bd && c < bc)) {
            best = Some((i, d, c));
        }
    }
    best.map(|b| b.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn px(cx: f32, cy: f32, size: f32) -> Px {
        Px {
            cx,
            cy,
            w: size,
            h: size,
        }
    }
    #[test]
    fn small_widget_catches_a_minimum_sized_zone() {
        let rects = [px(100.0, 100.0, 20.0)];
        assert_eq!(resolve([100.0, 100.0], &rects), Some(0));
        assert_eq!(resolve([100.0, 100.0 + 10.0 + 14.0], &rects), Some(0));
        assert_eq!(resolve([100.0, 100.0 + 10.0 + 40.0], &rects), None);
    }
    #[test]
    fn zones_split_between_neighbours_without_overlap() {
        let rects = [px(100.0, 100.0, 20.0), px(150.0, 100.0, 20.0)];
        assert_eq!(resolve([118.0, 100.0], &rects), Some(0));
        assert_eq!(resolve([132.0, 100.0], &rects), Some(1));
        assert!(resolve([125.0, 100.0], &rects).is_some());
    }
    #[test]
    fn inside_beats_near() {
        let rects = [px(100.0, 100.0, 80.0), px(160.0, 100.0, 20.0)];
        assert_eq!(resolve([135.0, 100.0], &rects), Some(0));
        assert_eq!(resolve([160.0, 100.0], &rects), Some(1));
    }
}
