use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    Button,
    Switch,
    /// Positive and negative halves of an analog control are two independent widgets.
    Plus,
    Minus,
}

/// What the game asks for: one widget per bound key.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    /// Stable identifier inside one robot (survives renames).
    pub id: String,
    /// Widgets of the same control share a group (colour and adjacency).
    pub group: u32,
    /// Key index within the controller, before filtering out unsupported bindings.
    pub slot: usize,
    pub role: Role,
    /// Control name.
    pub name: String,
    /// Short key caption, e.g. `W`.
    pub key: String,
    /// Native key code the widget presses.
    pub code: i32,
}

/// Centre in window fractions, size in fractions of the window height.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub cx: f32,
    pub cy: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    pub id: String,
    pub rect: Rect,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub version: u32,
    pub items: Vec<Placement>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            version: 1,
            items: Vec::new(),
        }
    }
}

pub const DEFAULT_SIZE: f32 = 0.15;
pub const MIN_SIZE: f32 = 0.055;
pub const MAX_SIZE: f32 = 0.45;
const GAP: f32 = 0.02;
const PER_COLUMN: usize = 3;

impl Layout {
    /// Same-size buttons flowing from the bottom-right corner leftwards, then upwards.
    pub fn auto(specs: &[Spec], aspect: f32) -> Self {
        let mut layout = Layout::default();
        layout.reconcile(specs, aspect);
        layout
    }

    /// Keeps known placements, drops obsolete ones and places new widgets in free slots.
    pub fn reconcile(&mut self, specs: &[Spec], aspect: f32) {
        self.items.retain(|p| specs.iter().any(|s| s.id == p.id));
        let mut slot = 0usize;
        for spec in specs {
            if self.items.iter().any(|p| p.id == spec.id) {
                continue;
            }
            let rect = loop {
                let column = slot / PER_COLUMN;
                let row = slot % PER_COLUMN;
                slot += 1;
                let step = DEFAULT_SIZE + GAP;
                let rect = Rect {
                    cx: 1.0 - ((column as f32 + 0.5) * step + GAP) / aspect,
                    cy: 1.0 - (row as f32 + 0.5) * step - 0.08,
                    w: DEFAULT_SIZE,
                    h: DEFAULT_SIZE,
                };
                if !self.items.iter().any(|p| overlap(&p.rect, &rect, aspect)) {
                    break rect;
                }
            };
            self.items.push(Placement {
                id: spec.id.clone(),
                rect,
            });
        }
    }

    pub fn rect(&self, id: &str) -> Option<Rect> {
        self.items.iter().find(|p| p.id == id).map(|p| p.rect)
    }
}

pub(crate) fn overlap(a: &Rect, b: &Rect, aspect: f32) -> bool {
    (a.cx - b.cx).abs() * aspect < (a.w + b.w) / 2.0 && (a.cy - b.cy).abs() < (a.h + b.h) / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(crate) fn spec(id: &str) -> Spec {
        Spec {
            id: id.into(),
            group: 0,
            slot: 0,
            role: Role::Button,
            name: id.into(),
            key: "A".into(),
            code: 30,
        }
    }
    #[test]
    fn auto_layout_has_no_overlaps_and_stays_on_screen() {
        let specs: Vec<_> = (0..9).map(|i| spec(&i.to_string())).collect();
        let layout = Layout::auto(&specs, 2.2);
        for (i, a) in layout.items.iter().enumerate() {
            assert!((0.0..=1.0).contains(&a.rect.cx) && (0.0..=1.0).contains(&a.rect.cy));
            for b in &layout.items[i + 1..] {
                assert!(!overlap(&a.rect, &b.rect, 2.2));
            }
        }
    }
    #[test]
    fn reconcile_keeps_known_and_adds_new_without_moving_others() {
        let mut layout = Layout::auto(&[spec("a"), spec("b")], 2.0);
        layout.items[0].rect.cx = 0.3;
        layout.reconcile(&[spec("a"), spec("c")], 2.0);
        assert_eq!(layout.items.len(), 2);
        assert_eq!(layout.rect("a").unwrap().cx, 0.3);
        assert!(layout.rect("b").is_none() && layout.rect("c").is_some());
    }
}
