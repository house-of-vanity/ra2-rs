//! Logical resource names are the contract between layouts and their appearance.
//! Packs contain only presentation data; changing one never rebuilds game state.
use super::{assets::decode_image, canvas::Pixels};
use ra2_formats::{components::normalize, giff::BitmapFont};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    path::{Component, Path},
};

#[derive(Default)]
struct Pack {
    images: BTreeMap<String, Pixels>,
    fonts: BTreeMap<String, BitmapFont>,
}
#[derive(Default)]
pub(crate) struct Appearances {
    packs: BTreeMap<String, Pack>,
    active: String,
    pub revision: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    id: String,
    #[serde(default)]
    images: BTreeMap<String, String>,
    #[serde(default)]
    fonts: BTreeMap<String, String>,
}
fn local(root: &Path, name: &str) -> Result<std::path::PathBuf, String> {
    let path = Path::new(name);
    if path
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(format!("Appearance asset must be relative: {name}"));
    }
    Ok(root.join(path))
}
impl Appearances {
    pub fn load(root: &Path, originals: &BTreeMap<String, BitmapFont>) -> Result<Self, String> {
        let mut this = Self::default();
        let directory = root.join(".ra2-rs/ui-themes");
        let Ok(entries) = std::fs::read_dir(directory) else {
            return Ok(this);
        };
        for entry in entries.flatten().filter(|e| e.path().is_dir()) {
            let result = (|| {
                let root = entry.path();
                let manifest: Manifest = ron::from_str(
                    &std::fs::read_to_string(root.join("theme.ron")).map_err(|e| e.to_string())?,
                )
                .map_err(|e| e.to_string())?;
                if manifest.version != 1
                    || manifest.id.is_empty()
                    || manifest.id == "original"
                    || this.packs.contains_key(&manifest.id)
                {
                    return Err("Invalid or duplicate appearance id/version".into());
                }
                let mut pack = Pack::default();
                for (key, file) in manifest.images {
                    let path = local(&root, &file)?;
                    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                    pack.images.insert(
                        normalize(&key),
                        decode_image(
                            &bytes,
                            path.extension().and_then(|e| e.to_str()).unwrap_or(""),
                        )?,
                    );
                }
                for (key, file) in manifest.fonts {
                    let bytes = std::fs::read(local(&root, &file)?).map_err(|e| e.to_string())?;
                    let font = if file.ends_with(".giff") {
                        ra2_formats::giff::decode(&bytes)?
                    } else {
                        let metrics = originals
                            .get(&key)
                            .ok_or_else(|| format!("Unknown font role {key}"))?;
                        super::font::rasterize(&bytes, metrics)?
                    };
                    pack.fonts.insert(key, font);
                }
                Ok::<_, String>((manifest.id, pack))
            })();
            match result {
                Ok((id, pack)) => {
                    this.packs.insert(id, pack);
                }
                Err(e) => {
                    bevy::log::warn!("Ignoring UI appearance {}: {e}", entry.path().display())
                }
            }
        }
        Ok(this)
    }
    pub fn ids(&self) -> Vec<String> {
        std::iter::once("original".into())
            .chain(self.packs.keys().cloned())
            .collect()
    }
    pub fn select(&mut self, id: &str) -> Result<bool, String> {
        if id != "original" && !self.packs.contains_key(id) {
            return Err(format!("UI appearance {id} is not installed"));
        }
        let key = if id == "original" { "" } else { id };
        if self.active == key {
            return Ok(false);
        }
        self.active = key.into();
        self.revision = self.revision.wrapping_add(1);
        Ok(true)
    }
    pub fn image(&self, key: &str) -> Option<&Pixels> {
        self.packs.get(&self.active)?.images.get(key)
    }
    pub fn font(&self, key: &str) -> Option<&BitmapFont> {
        self.packs.get(&self.active)?.fonts.get(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacement_is_atomic_and_original_is_always_available() {
        let mut sets = Appearances::default();
        let mut pack = Pack::default();
        pack.images.insert("button.bmp".into(), Pixels::blank(2, 2));
        sets.packs.insert("test".into(), pack);
        assert!(sets.select("test").unwrap());
        assert_eq!(sets.image("button.bmp").unwrap().width, 2);
        let revision = sets.revision;
        assert!(sets.select("missing").is_err());
        assert_eq!(sets.revision, revision);
        assert!(sets.image("button.bmp").is_some());
        assert!(!sets.select("test").unwrap());
        assert!(sets.select("original").unwrap());
        assert!(sets.image("button.bmp").is_none());
    }
    #[test]
    fn renderer_resolves_replacement_pixels_and_font_metrics_without_rebuilding_state() {
        use super::super::{
            State,
            assets::LegacyAssets,
            controls::{node, set},
            layout,
        };
        use ra2_formats::giff::Glyph;
        fn font(advance: i32) -> BitmapFont {
            BitmapFont {
                line_height: 16,
                baseline: 12,
                ascent: 12,
                descent: 4,
                space: 4,
                width: 1,
                height: 1,
                rgba: vec![255; 4],
                glyphs: [(
                    'A',
                    Glyph {
                        uv: [0., 0., 1., 1.],
                        advance,
                        left: 0,
                        top: 1,
                    },
                )]
                .into(),
            }
        }
        let mut assets = LegacyAssets::default();
        assets.fonts.insert("fg_mcn16".into(), font(4));
        assets.images.insert(
            "panel.bmp".into(),
            Pixels {
                width: 1,
                height: 1,
                rgba: vec![255, 0, 0, 255],
            },
        );
        let mut alternate = Pack::default();
        alternate.fonts.insert("fg_mcn16".into(), font(8));
        alternate.images.insert(
            "panel.bmp".into(),
            Pixels {
                width: 1,
                height: 1,
                rgba: vec![0, 255, 0, 255],
            },
        );
        assets
            .appearance
            .packs
            .insert("alternate".into(), alternate);
        let mut image = node("Image", "panel", [0., 0., 32., 32.], vec![]);
        set(&mut image, "_Filename", "panel.bmp");
        set(&mut image, "_ForeColor", "1 1 1 1");
        let mut label = node("Text", "caption", [2., 12., 0., 0.], vec![]);
        set(&mut label, "_Font", "fg_mcn16");
        set(&mut label, "_Text", "AA");
        let state = State {
            root: Some(std::sync::Arc::new(node(
                "Group",
                "root",
                [0., 0., 32., 32.],
                vec![image, label],
            ))),
            focused: "name field".into(),
            popup: Some("choices".into()),
            ..Default::default()
        };
        let before = layout::compose(&assets, &state, 32, 32);
        assert_eq!(assets.font("fg_mcn16").unwrap().measure("AA"), 8.);
        assets.select_appearance("alternate").unwrap();
        assert_eq!(assets.font("fg_mcn16").unwrap().measure("AA"), 16.);
        let after = layout::compose(&assets, &state, 32, 32);
        assert_ne!(before.pixels.rgba, after.pixels.rgba);
        assert_eq!(&after.pixels.rgba[..4], &[0, 255, 0, 255]);
        assert_eq!(state.focused, "name field");
        assert_eq!(state.popup.as_deref(), Some("choices"));
        assets.select_appearance("original").unwrap();
        assert_eq!(
            layout::compose(&assets, &state, 32, 32).pixels.rgba,
            before.pixels.rgba
        );
    }
}
