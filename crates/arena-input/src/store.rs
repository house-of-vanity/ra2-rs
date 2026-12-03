//! Per-robot layout files in a client-local directory (not part of the game data).
use crate::layout::Layout;
use std::path::{Path, PathBuf};

pub fn file_name(robot: &str) -> String {
    let safe: String = robot
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    // Distinguish names that sanitize identically (FNV-1a).
    let hash = robot.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    format!("{safe}-{:08x}.ron", hash as u32)
}

pub fn path(dir: &Path, robot: &str) -> PathBuf {
    dir.join(file_name(robot))
}

pub fn load(dir: &Path, robot: &str) -> Option<Layout> {
    let text = std::fs::read_to_string(path(dir, robot)).ok()?;
    ron::from_str(&text).ok()
}

pub fn save(dir: &Path, robot: &str, layout: &Layout) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let data = ron::ser::to_string_pretty(layout, ron::ser::PrettyConfig::default())
        .map_err(|e| e.to_string())?;
    let target = path(dir, robot);
    let temporary = target.with_extension("ron.tmp");
    std::fs::write(&temporary, data).map_err(|e| e.to_string())?;
    std::fs::rename(temporary, target).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_and_distinct_names() {
        let dir = std::env::temp_dir().join(format!("ra2-touch-{}", std::process::id()));
        let layout = Layout::auto(&[], 2.0);
        save(&dir, "Sting Ray", &layout).unwrap();
        assert_eq!(load(&dir, "Sting Ray"), Some(layout));
        assert!(load(&dir, "Other").is_none());
        assert_ne!(file_name("a b"), file_name("a_b"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
