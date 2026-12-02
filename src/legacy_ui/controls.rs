//! Reusable native controls. Geometry and bindings are supplied by screens;
//! state artwork and typography are inherited from the game's own prototypes.
use super::{assets::LegacyAssets, widgets::patch};
use ra2_formats::gib::Widget;

pub fn node(kind: &str, name: &str, rect: [f32; 4], children: Vec<Widget>) -> Widget {
    let [x, y, w, h] = rect;
    Widget {
        kind: kind.into(),
        fields: [
            ("Name".into(), vec![name.into()]),
            ("Position".into(), vec![format!("{x} 0 {y} 0")]),
            ("Size".into(), vec![format!("{w} 0 {h} 0")]),
            ("Visible".into(), vec!["true".into()]),
        ]
        .into(),
        wrapped: None,
        children,
    }
}
pub fn set(w: &mut Widget, key: &str, value: impl ToString) {
    w.fields.insert(key.into(), vec![value.to_string()]);
}
pub(super) fn decorated<'a>(w: &'a Widget, name: &str) -> Option<&'a Widget> {
    if std::iter::successors(Some(w), |w| w.wrapped.as_deref()).any(|w| w.name() == name) {
        return Some(w);
    }
    w.wrapped
        .as_deref()
        .and_then(|w| decorated(w, name))
        .or_else(|| w.children.iter().find_map(|w| decorated(w, name)))
}
pub struct Controls<'a>(pub &'a LegacyAssets);
impl Controls<'_> {
    pub fn text_field(&self, name: &str, rect: [f32; 4]) -> Result<Widget, String> {
        self.prototype("multiplayer/prematch.gib", "screen name", name, rect)
    }
    pub fn panel(&self, name: &str, rect: [f32; 4], children: Vec<Widget>) -> Widget {
        let mut panel = node("Rectangle", name, rect, children);
        set(&mut panel, "Filled", "true");
        set(&mut panel, "FillColor", "0 0 0 0.3");
        set(&mut panel, "BorderWidth", "1");
        set(&mut panel, "BorderColor", "0.6 0.6 0.6 1");
        panel
    }
    /// Data tables use explicit per-column widths, shared typography and clipping.
    pub fn table(&self, name: &str, rect: [f32; 4], widths: &[f32], heading: bool) -> Widget {
        let mut table = node("Grid", name, rect, vec![]);
        set(&mut table, "Columns", widths.len());
        set(
            &mut table,
            "ColumnWidths",
            widths
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(" "),
        );
        set(&mut table, "RowHeight", 24);
        set(&mut table, "ClipMode", 1);
        set(
            &mut table,
            "_Font",
            if heading { "fg_dcn14" } else { "fg_mcn14" },
        );
        set(
            &mut table,
            "_ForeColor",
            if heading { "1 0.75 0.15 1" } else { "1 1 1 1" },
        );
        set(&mut table, "CellWrap", false);
        table
    }
    /// Copies all decorations and interaction states, giving descendants unique names.
    pub fn prototype(
        &self,
        file: &str,
        source: &str,
        name: &str,
        rect: [f32; 4],
    ) -> Result<Widget, String> {
        let tree = self.0.widget(file)?;
        let mut w = decorated(&tree, source)
            .ok_or_else(|| format!("Missing control {source} in {file}"))?
            .clone();
        let [x, y, width, height] = rect;
        patch(&mut w, source, "Position", &format!("{x} 0 {y} 0"));
        patch(&mut w, source, "Size", &format!("{width} 0 {height} 0"));
        patch(&mut w, source, "Alignment", "0");
        super::widgets::rename(&mut w, &format!("{name}/"));
        patch(&mut w, &format!("{name}/{source}"), "Name", name);
        Ok(w)
    }
    pub fn label(&self, name: &str, caption: &str, x: f32, baseline: f32) -> Widget {
        let mut w = node("Text", name, [x, baseline, 0., 0.], vec![]);
        set(&mut w, "_Font", "fg_mcn16");
        set(&mut w, "_Text", caption);
        set(&mut w, "_ForeColor", "1 1 1 1");
        w
    }
    pub fn checkbox(&self, name: &str, rect: [f32; 4]) -> Result<Widget, String> {
        self.prototype(
            "common/video_options.gib",
            "fullscreen checkbox",
            name,
            rect,
        )
    }
    pub fn radio(&self, name: &str, rect: [f32; 4]) -> Result<Widget, String> {
        self.prototype(
            "common/video_options.gib",
            "effects on checkbox",
            name,
            rect,
        )
    }
    pub fn dropdown(&self, name: &str, rect: [f32; 4]) -> Result<Widget, String> {
        self.prototype(
            "common/video_options.gib",
            "resolution dropdown",
            name,
            rect,
        )
    }
    pub fn slider(&self, name: &str, rect: [f32; 4]) -> Result<Widget, String> {
        self.prototype(
            "common/audio_options.gib",
            "music volume slider",
            name,
            rect,
        )
    }
    pub fn button(&self, name: &str, caption: &str, rect: [f32; 4]) -> Result<Widget, String> {
        let mut w = self.prototype("common/options.gib", "ok button", name, rect)?;
        fn caption_text(w: &mut Widget, caption: &str, x: f32, baseline: f32) {
            if w.kind == "Text" {
                set(w, "_Text", caption);
                set(w, "Position", format!("{x} 0 {baseline} 0"));
            }
            if let Some(inner) = &mut w.wrapped {
                caption_text(inner, caption, x, baseline);
            }
            for child in &mut w.children {
                caption_text(child, caption, x, baseline);
            }
        }
        let width = self.0.font("fg_dcn16").map_or(30., |f| f.measure(caption));
        let baseline = self.0.font("fg_dcn16").map_or(rect[3] / 2. + 5., |f| {
            (rect[3] - (f.ascent + f.descent) as f32) / 2. + f.ascent as f32
        });
        caption_text(&mut w, caption, (rect[2] - width) / 2., baseline);
        Ok(w)
    }
}
