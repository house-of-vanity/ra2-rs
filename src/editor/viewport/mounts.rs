use super::{Catalog, Editor, Pick, View, placement};
use crate::editor::guides::project;
use bevy::prelude::*;

pub(in crate::editor) struct MountGlyph {
    pub pick: Pick,
    pub base: Vec2,
    pub tip: Vec2,
    depth: f32,
}

impl View {
    pub(super) fn update_mounts(&mut self, editor: &Editor, catalog: &Catalog) {
        let stamp = editor
            .pending
            .as_ref()
            .filter(|_| editor.suggestions.is_none() && !placement::floor_only(editor, catalog))
            .map(|key| {
                (
                    editor.document.revision,
                    key.clone(),
                    editor.selected_socket,
                    editor.moving,
                    editor.attach_angle.to_bits(),
                    editor.attach_offset.to_bits(),
                )
            });
        let rebuilt = stamp != self.mount_stamp;
        if rebuilt {
            self.mounts = if stamp.is_some() {
                self.valid_mounts(editor, catalog)
            } else {
                Vec::new()
            };
            self.mount_stamp = stamp;
        }
        let camera = self.pose.to_matrix();
        if rebuilt || self.mount_camera != camera {
            self.mount_glyphs = self
                .mounts
                .iter()
                .filter_map(|p| self.mount_glyph(p, editor))
                .collect();
            self.mount_glyphs
                .sort_by(|a, b| b.depth.total_cmp(&a.depth));
            self.mount_camera = camera;
        }
    }

    pub(in crate::editor) fn valid_mounts(&self, editor: &Editor, catalog: &Catalog) -> Vec<Pick> {
        let Some(own) = editor
            .pending
            .as_ref()
            .and_then(|k| catalog.components.get(k))
            .and_then(|a| placement::selected_socket(&a.model, editor.selected_socket))
            .and_then(|s| s.properties.get("attach"))
        else {
            return vec![];
        };
        let Some(assembly) = &self.assembly else {
            return vec![];
        };
        let mut mounts = Vec::new();
        for part in assembly
            .parts
            .iter()
            .filter(|p| p.visible && p.component != 0)
        {
            let Some(model) = self.models.get(&part.model) else {
                continue;
            };
            for socket in &model.attachments {
                if !placement::available_target(editor, own, part.component, socket) {
                    continue;
                }
                let frame = part.transform * socket.transform;
                let pick = Pick {
                    component: part.component,
                    attachment: placement::socket_id(socket),
                    position: frame.transform_point3(Vec3::ZERO),
                    normal: -frame.transform_vector3(Vec3::Z).normalize_or_zero(),
                    face: 0,
                    uv: Vec2::ZERO,
                };
                if placement::checked_candidate(editor, catalog, &pick, self).is_ok() {
                    mounts.push(pick);
                }
            }
        }
        mounts
    }

    fn mount_glyph(&self, pick: &Pick, editor: &Editor) -> Option<MountGlyph> {
        let origin = self.pose.translation;
        let witness = pick.position + pick.normal * 0.024;
        let distance = witness.distance(origin);
        let hit = self.pick_scene(
            (origin, (witness - origin).normalize_or_zero()),
            false,
            false,
            Some(editor),
        );
        if hit.is_some_and(|h| {
            h.position.distance(origin)
                + if h.component == pick.component {
                    0.015
                } else {
                    0.002
                }
                < distance
        }) {
            return None;
        }
        let base = project(self, pick.position)? * 360.;
        let end = project(self, pick.position + pick.normal * 0.08)? * 360.;
        let axis = end - base;
        let tip = base + axis.normalize_or_zero() * axis.length().clamp(0., 8.);
        let inside = Rect::new(4., 4., 356., 356.);
        (inside.contains(base) && inside.contains(tip)).then(|| MountGlyph {
            pick: pick.clone(),
            base,
            tip,
            depth: distance,
        })
    }

    pub(super) fn pick_mount(&self, point: Vec2, region: Rect) -> Option<Pick> {
        let cursor = (point - region.min) / region.size() * 360.;
        self.mount_glyphs
            .iter()
            .filter_map(|mark| {
                let span = mark.tip - mark.base;
                let t = ((cursor - mark.base).dot(span) / span.length_squared().max(0.001))
                    .clamp(0., 1.);
                let d = cursor.distance(mark.base + span * t);
                (d <= 3.8).then_some((d, mark.depth, &mark.pick))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)))
            .map(|(_, _, p)| p.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    #[test]
    #[ignore = "uses the installed C.R.U.S.H. robot and component models"]
    fn crush_axe_targets_follow_the_extender_and_hammer() {
        let root = std::path::PathBuf::from(std::env::var_os("RA2_GAME_DIR").unwrap());
        let robot =
            ra2_formats::bot::decode(&std::fs::read(root.join("Teams/Team0/Bot0.bot")).unwrap())
                .unwrap();
        assert_eq!(robot.name, "C.R.U.S.H.");
        let catalog = Catalog::load(&root, &mut Default::default()).unwrap();
        let mut world = World::new();
        world.init_resource::<Assets<Image>>();
        world.insert_resource(crate::Options {
            game_dir: root,
            config: Default::default(),
            settings_file: Default::default(),
            editor_file: None,
            editor: true,
            smoke_test: false,
            editor_smoke_test: false,
            workshop_check: false,
            exhibition_check: false,
            multiplayer_check: false,
            destruction: false,
            destruction_check: false,
            damage_demo: false,
            damage_check: false,
        });
        world.run_system_once(super::super::setup).unwrap();
        let mut view = world.remove_resource::<View>().unwrap();
        let mut editor = Editor::default();
        editor.document.robot = robot;
        let axe = catalog
            .components
            .values()
            .find(|a| a.name().eq_ignore_ascii_case("Battle Axe"))
            .unwrap();
        editor.pending = Some(axe.key.clone());
        editor.selected_socket = placement::default_socket(&axe.model);
        for hammer in [true, false] {
            if !hammer {
                let old = editor.document.robot.components.pop().unwrap();
                assert!(old.definition.to_ascii_lowercase().ends_with("hammer.txt"));
            }
            let frozen = catalog.freeze(&editor.document.robot).unwrap();
            view.models = frozen
                .models
                .into_iter()
                .map(|m| (m.key, m.model))
                .collect();
            view.collisions = view
                .models
                .iter()
                .map(|(k, m)| (k.clone(), arena_runtime::robot::collision_parts(m)))
                .collect();
            view.assembly = Some(frozen.assembly);
            let mounts = view.valid_mounts(&editor, &catalog);
            let ids: Vec<_> = mounts
                .iter()
                .map(|p| (p.component, p.attachment.unwrap()))
                .collect();
            eprintln!("Battle Axe with hammer={hammer}: {ids:?}");
            if hammer {
                assert!(
                    ids.is_empty(),
                    "the hammer and drive obstruct the remaining sockets"
                );
            } else {
                assert_eq!(ids, [(12, 2), (12, 4)]);
                let region = Rect::new(0., 0., 360., 360.);
                let mut picked = std::collections::BTreeSet::new();
                for i in 0..8 {
                    let dir = Vec2::from_angle(i as f32 * std::f32::consts::FRAC_PI_4);
                    view.pose = Transform::from_xyz(dir.x * 3., 1.4, dir.y * 3.)
                        .looking_at(Vec3::Y * 0.4, Vec3::Y);
                    view.mode = Some(crate::editor::Mode::Components);
                    view.update_mounts(&editor, &catalog);
                    for g in &view.mount_glyphs {
                        if let Some(p) = view.placement_pick(g.tip, region, &editor, &catalog) {
                            picked.insert((p.component, p.attachment.unwrap()));
                        }
                    }
                }
                assert!(
                    ids.iter().all(|id| picked.contains(id)),
                    "pickable from orbit: {picked:?}"
                );
            }
        }
    }
}
