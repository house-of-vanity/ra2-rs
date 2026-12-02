//! Small mutations of original widget trees, shared by single-player and multiplayer menus.
use super::assets::LegacyAssets;
use ra2_formats::gib::Widget;
pub(crate) enum Choice {
    Toggled,
    Selected { field: String, value: String },
}
/// Shared popup routing also handles decorated/namespaced arrow buttons.
pub(crate) fn dropdown(state: &mut super::State, name: &str, owner: &str) -> Option<Choice> {
    if let Some((field, index)) = name
        .strip_prefix("choice:")
        .and_then(|s| s.rsplit_once(':'))
    {
        if state.disabled.contains(field) {
            return None;
        }
        let value = state
            .choices
            .get(field)?
            .get(index.parse::<usize>().ok()?)?
            .clone();
        state.popup = None;
        state.revision += 1;
        return Some(Choice::Selected {
            field: field.into(),
            value,
        });
    }
    let field = if state.choices.contains_key(name) {
        name
    } else {
        owner
    };
    if !state.choices.contains_key(field) || state.disabled.contains(field) {
        return None;
    }
    state.popup = if state.popup.as_deref() == Some(field) {
        None
    } else {
        Some(field.into())
    };
    state.revision += 1;
    Some(Choice::Toggled)
}
/// Presentation-only tree operations belong here, independent of the workshop.
pub(crate) fn patch(w: &mut Widget, name: &str, key: &str, value: &str) {
    if w.name() == name {
        w.fields.insert(key.into(), vec![value.into()]);
    }
    if let Some(inner) = &mut w.wrapped {
        patch(inner, name, key, value);
    }
    for child in &mut w.children {
        patch(child, name, key, value);
    }
}
pub(crate) fn rename(w: &mut Widget, prefix: &str) {
    if let Some(names) = w.fields.get_mut("Name") {
        for n in names.iter_mut().filter(|n| !n.is_empty()) {
            *n = format!("{prefix}{n}");
        }
    }
    if let Some(c) = &mut w.wrapped {
        rename(c, prefix);
    }
    for c in &mut w.children {
        rename(c, prefix);
    }
}
pub(crate) fn image(w: &mut Widget, name: &str, path: &str) {
    patch(w, name, "_Filename", path);
}
pub(crate) fn visible(w: &mut Widget, name: &str, value: bool) {
    patch(w, name, "Visible", if value { "true" } else { "false" });
}
pub(crate) fn remove(w: &mut Widget, name: &str) {
    w.children.retain(|child| {
        !std::iter::successors(Some(child), |w| w.wrapped.as_deref()).any(|w| w.name() == name)
    });
    if let Some(inner) = &mut w.wrapped {
        remove(inner, name);
    }
    for child in &mut w.children {
        remove(child, name);
    }
}
pub(crate) fn widget(a: &LegacyAssets, path: &str) -> Option<Widget> {
    a.widget(path).ok().map(|w| (*w).clone())
}

pub(crate) fn help(state: &mut super::State, assets: &LegacyAssets, title: &str, content: &str) {
    if let (Ok(frame), Ok(page)) = (assets.widget("help/helpframe.gib"), assets.widget(content)) {
        state.read_only.insert("New [TextBox]".into());
        state.values.insert("caption bar".into(), title.into());
        state.slots.insert("help content group".into(), page);
        state.dialogs.push(frame);
    }
}
pub(crate) fn text(w: &mut Widget, name: &str, value: &str) {
    if w.name() == name {
        let value = value.to_string();
        fn descend(w: &mut Widget, value: &str) {
            if w.kind == "Text" {
                w.fields.insert("_Text".into(), vec![value.into()]);
            }
            if let Some(i) = &mut w.wrapped {
                descend(i, value);
            }
            for c in &mut w.children {
                descend(c, value);
            }
        }
        descend(w, &value);
        return;
    }
    if let Some(i) = &mut w.wrapped {
        text(i, name, value);
    }
    for c in &mut w.children {
        text(c, name, value);
    }
}
