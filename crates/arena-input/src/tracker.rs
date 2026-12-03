use std::collections::BTreeMap;

/// Which finger holds which widget. A finger keeps its widget until it lifts, even if it
/// slides away; a widget stays pressed while any finger holds it.
#[derive(Default, Debug)]
pub struct Tracker {
    held: BTreeMap<u64, String>,
}

impl Tracker {
    pub fn down(&mut self, finger: u64, widget: String) {
        self.held.insert(finger, widget);
    }
    pub fn up(&mut self, finger: u64) -> Option<String> {
        self.held.remove(&finger)
    }
    pub fn holds(&self, finger: u64) -> bool {
        self.held.contains_key(&finger)
    }
    pub fn pressed(&self, widget: &str) -> bool {
        self.held.values().any(|w| w == widget)
    }
    pub fn clear(&mut self) {
        self.held.clear();
    }
    pub fn widgets(&self) -> impl Iterator<Item = &String> {
        self.held.values()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_fingers_can_hold_one_widget_until_both_lift() {
        let mut t = Tracker::default();
        t.down(1, "a".into());
        t.down(2, "a".into());
        t.up(1);
        assert!(t.pressed("a"));
        t.up(2);
        assert!(!t.pressed("a"));
    }
}
