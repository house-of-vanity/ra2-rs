mod enhanced_menus;
mod smart_driving;
use crate::{
    Options,
    frontend::options::{PluginItem, PluginList},
    settings::EngineSettings,
};
use bevy::{
    ecs::{schedule::ScheduleConfigs, system::ScheduleSystem},
    prelude::*,
};

struct Registered {
    item: PluginItem,
    add: fn(&mut App),
}
const REGISTRY: &[Registered] = &[
    Registered {
        item: PluginItem {
            id: enhanced_menus::ID,
            name: "Enhanced Menus",
            description: "Import Bot fills an empty slot without selecting it",
        },
        add: enhanced_menus::add,
    },
    Registered {
        item: PluginItem {
            id: smart_driving::ID,
            name: "Smart Driving",
            description: "Computer robots avoid the pit on Bridge of Doom",
        },
        add: smart_driving::add,
    },
];

fn is_on(id: &str, settings: &EngineSettings, options: &Options) -> bool {
    settings.plugins.contains(id) || options.plugins.contains(id)
}
fn while_on<M>(
    id: &'static str,
    systems: impl IntoScheduleConfigs<ScheduleSystem, M>,
) -> ScheduleConfigs<ScheduleSystem> {
    systems.distributive_run_if(on(id))
}
fn on(id: &'static str) -> impl Fn(Res<EngineSettings>, Res<Options>) -> bool + Clone {
    move |settings, options| is_on(id, &settings, &options)
}

pub struct PluginLayer;
impl Plugin for PluginLayer {
    fn build(&self, app: &mut App) {
        let options = app.world().resource::<Options>();
        let settings = app.world().resource::<EngineSettings>();
        for id in options.plugins.union(&settings.plugins) {
            if !REGISTRY.iter().any(|plugin| plugin.item.id == id) {
                let known: Vec<_> = REGISTRY.iter().map(|plugin| plugin.item.id).collect();
                warn!("Ignoring unknown plugin {id}; known: {}", known.join(", "));
            }
        }
        app.insert_resource(PluginList {
            list: REGISTRY.iter().map(|plugin| plugin.item).collect(),
            this_run: options.plugins.clone(),
        });
        for plugin in REGISTRY {
            (plugin.add)(app);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeSet, path::Path};

    #[test]
    fn every_plugin_has_its_own_id_and_says_what_it_does() {
        let ids: BTreeSet<_> = REGISTRY.iter().map(|plugin| plugin.item.id).collect();
        assert_eq!(ids.len(), REGISTRY.len(), "two plugins share an id");
        for Registered { item, .. } in REGISTRY {
            assert!(
                !item.id.is_empty()
                    && item
                        .id
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "{} is saved in the settings file and typed after --plugins",
                item.id
            );
            assert!(!item.name.is_empty(), "{}", item.id);
            let length = item.description.len();
            assert!(
                (1..=55).contains(&length),
                "{}: one line in Options",
                item.id
            );
        }
    }

    #[test]
    fn a_plugin_is_on_when_the_settings_or_the_launch_option_name_it() {
        #[derive(Resource, Default)]
        struct Ran(usize);
        let runs = |saved: &[&str], launched: &[&str]| {
            let set = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect();
            let mut app = App::new();
            app.insert_resource(EngineSettings {
                plugins: set(saved),
                ..default()
            })
            .insert_resource(Options {
                plugins: set(launched),
                ..default()
            })
            .init_resource::<Ran>()
            .add_systems(Update, while_on("a", |mut ran: ResMut<Ran>| ran.0 += 1));
            app.update();
            app.world().resource::<Ran>().0 == 1
        };
        assert!(!runs(&[], &[]));
        assert!(!runs(&["b"], &["from-another-version"]));
        assert!(runs(&["a"], &[]));
        assert!(runs(&[], &["a"]));
    }

    #[test]
    fn a_switch_counts_for_the_next_system_of_the_same_frame() {
        fn off(mut settings: ResMut<EngineSettings>) {
            settings.plugins.clear();
        }
        fn first() {}
        fn second() {
            panic!("ran after the plugin was switched off");
        }
        let mut app = App::new();
        app.insert_resource(EngineSettings {
            plugins: ["a".into()].into(),
            ..default()
        })
        .init_resource::<Options>()
        .add_systems(
            Update,
            (while_on("a", (first.before(off), second.after(off))), off),
        );
        app.update();
    }

    fn names_the_layer(code: &str) -> bool {
        let path = code.match_indices("plugins::").any(|(at, _)| {
            let before = code[..at].trim_end_matches("crate::").chars().next_back();
            !before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == ':')
        });
        path || code.contains("PluginLayer")
            || REGISTRY
                .iter()
                .any(|plugin| code.contains(&format!("\"{}\"", plugin.item.id)))
    }

    #[test]
    fn the_boundary_test_sees_every_way_to_name_the_layer() {
        for code in [
            "use crate::plugins::PluginLayer;",
            "crate::plugins::enhanced_menus::ID",
            "if settings.plugins.contains(\"enhanced-menus\") {",
            "app.add_plugins(PluginLayer)",
        ] {
            assert!(names_the_layer(code), "{code}");
        }
        for code in [
            "app.add_plugins(crate::desktop::plugins(window))",
            "pub plugins: BTreeSet<String>,",
            "settings.plugins.insert(id)",
        ] {
            assert!(!names_the_layer(code), "{code}");
        }
    }

    #[test]
    fn the_core_never_names_the_plugin_layer() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = vec![];
        for folder in ["src", "crates"] {
            crate::content::scan(&root.join(folder), &mut files).unwrap();
        }
        let core: Vec<_> = files
            .iter()
            .filter(|file| file.extension().is_some_and(|e| e == "rs"))
            .filter(|file| {
                !file.starts_with(root.join("src/plugins")) && **file != root.join("src/lib.rs")
            })
            .collect();
        assert!(core.len() > 100, "only {} files were read", core.len());
        let switches = [
            "src/settings.rs",
            "src/launch.rs",
            "src/frontend/options.rs",
        ];
        let mut found = vec![];
        for file in core {
            let text = std::fs::read_to_string(file).unwrap();
            let reads = !switches.iter().any(|path| **file == root.join(path));
            for (number, line) in text.lines().enumerate() {
                if names_the_layer(line) || reads && line.contains(".plugins") {
                    let file = file.strip_prefix(root).unwrap().display();
                    found.push(format!("{file}:{}: {}", number + 1, line.trim()));
                }
            }
        }
        assert!(
            found.is_empty(),
            "The core names the plugin layer:\n{}\nWithout plugins the game is the original, so \
             the core must not know about them. Move the behaviour into src/plugins. If it needs \
             something from the core, add a small extension point there whose default is what the \
             original does, and use it from the plugin. See docs/PLUGINS.md.",
            found.join("\n")
        );
    }
}
