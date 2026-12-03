//! Attachment compatibility and geometry, shared by the placement preview and commit.
pub(super) mod drag;
use super::{
    Editor,
    catalog::Catalog,
    interior::{Center, Interior, Surface},
    viewport::{Pick, View},
};
use arena_core::{Attachment, Mat4, Model, Quat, Vec2, Vec3, robot::*};
use ra2_formats::components::normalize;
use std::{collections::BTreeMap, sync::Arc};
// Physical clearance stays fixed when the editor camera zooms.
pub(super) const FLOOR_CLEARANCE: f32 = 0.002;
pub(super) const FIT_TOLERANCE: f32 = 0.008;

pub(super) fn may_extend_outside(asset: &super::catalog::ComponentAsset, class: &str) -> bool {
    matches!(
        asset.definition.value("type").to_ascii_lowercase().as_str(),
        "weapons" | "extras" | "extenders"
    ) || class.eq_ignore_ascii_case("wheel")
        || class.to_ascii_lowercase().contains("caster")
        || asset.name().to_ascii_lowercase().contains("caster")
        || asset.key.contains("caster")
}
fn has_kind(list: &str, kind: &str) -> bool {
    list.split(',')
        .any(|entry| entry.trim().eq_ignore_ascii_case(kind))
}

/// The selected part receives a plug from the installed part. A multi-purpose
/// socket advertises each role separately in its GMF Attach list.
pub fn compatible(own: &str, target: &str) -> bool {
    [
        ("Base_F", "Base_M"),
        ("Generic_F", "Generic_M"),
        ("Axle_F", "Axle_M"),
    ]
    .iter()
    .any(|(receiver, plug)| has_kind(own, receiver) && has_kind(target, plug))
}

pub fn socket_id(socket: &Attachment) -> Option<u32> {
    socket.properties.get("id")?.parse().ok()
}

pub fn mountable_socket(socket: &Attachment) -> bool {
    let Some(kind) = socket.properties.get("attach") else {
        return false;
    };
    ["Base_F", "Generic_F", "Axle_F"]
        .iter()
        .any(|name| has_kind(kind, name))
}

/// Prefer a chassis mount, then a receiving socket. GMF record order is not ID order.
pub fn default_socket(model: &Model) -> u32 {
    model
        .attachments
        .iter()
        .filter_map(|socket| {
            let id = socket_id(socket)?;
            let kind = socket
                .properties
                .get("attach")
                .map(String::as_str)
                .unwrap_or("");
            let priority = if has_kind(kind, "Base_F") {
                0
            } else if mountable_socket(socket) {
                1
            } else {
                2
            };
            Some((priority, id))
        })
        .min()
        .map(|(_, id)| id)
        .unwrap_or(1)
}

/// Only free, matching connectors participate in placement picking.
pub fn available_target(
    editor: &Editor,
    own_type: &str,
    component: usize,
    socket: &Attachment,
) -> bool {
    if editor.moving_contains(component) {
        return false;
    }
    let Some(id) = socket_id(socket) else {
        return false;
    };
    socket
        .properties
        .get("attach")
        .is_some_and(|kind| compatible(own_type, kind))
        && editor
            .document
            .robot
            .components
            .get(component)
            .is_some_and(|c| c.own_mount != id)
        && !editor
            .document
            .robot
            .components
            .iter()
            .enumerate()
            .any(|(i, c)| {
                Some(i) != editor.moving && c.parent == Some(component) && c.parent_mount == id
            })
}
pub fn pending_base_mount(editor: &Editor, catalog: &Catalog) -> bool {
    editor
        .pending
        .as_ref()
        .and_then(|key| catalog.components.get(key))
        .and_then(|asset| selected_socket(&asset.model, editor.selected_socket))
        .and_then(|s| s.properties.get("attach"))
        .is_some_and(|kind| has_kind(kind, "Base_F"))
}

/// World position of the active horizontal mount, including its height offset
/// and any floor snap. Picking, the clearance sheet and the drag grip share it.
pub(super) fn horizontal_anchor(editor: &Editor) -> Option<Vec3> {
    if editor.ghost_pick.as_ref()?.component != 0 {
        return None;
    }
    let socket = selected_socket(&editor.ghost_model.as_ref()?.model, editor.selected_socket)?;
    let frame = editor.ghost_pose? * socket.transform;
    (frame.z_axis.y.abs() >= 0.999).then(|| frame.transform_point3(Vec3::ZERO))
}

pub fn floor_only(editor: &Editor, catalog: &Catalog) -> bool {
    pending_base_mount(editor, catalog)
        && (editor.floor_snap
            || editor
                .pending
                .as_ref()
                .and_then(|k| catalog.components.get(k))
                .is_some_and(|a| a.mounts_under_floor()))
}

pub fn selected_socket(model: &Model, id: u32) -> Option<&Attachment> {
    model
        .attachments
        .iter()
        .find(|socket| socket_id(socket) == Some(id))
        .or_else(|| (model.attachments.len() == 1).then(|| &model.attachments[0]))
}
/// A candidate is frozen through the same solver as the displayed assembly.
/// The result includes articulated geometry and the final connector frame.
pub fn pose(editor: &Editor, catalog: &Catalog, pick: &Pick, view: &View) -> Result<Mat4, String> {
    checked_candidate(editor, catalog, pick, view).map(|(_, pose)| pose)
}
pub fn checked_candidate(
    editor: &Editor,
    catalog: &Catalog,
    pick: &Pick,
    view: &View,
) -> Result<(RobotComponent, Mat4), String> {
    let mut component = candidate_on_view(editor, catalog, pick, view)?;
    let (pose, model) = resolved_pose(editor, catalog, &mut component, editor.floor_snap)?;
    validate_on_view(editor, catalog, &component, pose, &model, view, &mut vec![])?;
    Ok((component, pose))
}
pub fn update_preview(editor: &mut Editor, catalog: &Catalog, view: &View) {
    let Some(pick) = editor.ghost_pick.clone() else {
        return;
    };
    let strict = candidate_on_view(editor, catalog, &pick, view);
    let mount_error = strict.as_ref().err().cloned();
    let candidate = strict.or_else(|_| {
        candidate_impl(
            editor,
            editor.pending.as_deref(),
            catalog,
            &pick,
            view.assembly.as_ref(),
            Some(&view.models),
            false,
        )
    });
    let mut contacts = vec![];
    let resolved = candidate.and_then(|mut component| {
        let (pose, model) = resolved_pose(editor, catalog, &mut component, editor.floor_snap)?;
        Ok((component, pose, model))
    });
    if let Ok((component, pose, model)) = resolved {
        let fit_error = validate_on_view(
            editor,
            catalog,
            &component,
            pose,
            &model,
            view,
            &mut contacts,
        )
        .err();
        editor.fit_reason = fit_error.or(mount_error);
        editor.ghost_valid = editor.fit_reason.is_none();
        editor.ghost_pose = Some(pose);
        editor.ghost_model = Some(model);
    } else {
        editor.ghost_valid = false;
        editor.ghost_pose = None;
        editor.ghost_model = None;
        editor.fit_reason = mount_error.or(resolved.err());
    }
    editor.fit_contacts = contacts;
}
fn resolved_pose(
    editor: &Editor,
    catalog: &Catalog,
    component: &mut RobotComponent,
    floor_snap: bool,
) -> Result<(Mat4, ra2_formats::assembly::ResolvedComponent), String> {
    let (mut pose, model) = freeze_candidate(editor, catalog, component.clone())?;
    if floor_snap
        && component.parent == Some(0)
        && (component.mounting.rotation * Vec3::Z).y.abs() > 0.999
    {
        let underneath = catalog.components[&normalize(&component.definition)].mounts_under_floor();
        if let Some(edge) = model
            .model
            .objects
            .iter()
            .filter(|o| o.visible)
            .flat_map(|o| o.positions())
            .map(|p| pose.transform_point3(p).y)
            .reduce(if underneath { f32::max } else { f32::min })
        {
            let lift = if underneath {
                -FLOOR_CLEARANCE
            } else {
                FLOOR_CLEARANCE
            } - edge;
            component.mounting.offset += lift * (component.mounting.rotation * Vec3::Z).y;
            pose = Mat4::from_translation(Vec3::Y * lift) * pose;
        }
    }
    Ok((pose, model))
}
fn freeze_candidate(
    editor: &Editor,
    catalog: &Catalog,
    component: RobotComponent,
) -> Result<(Mat4, ra2_formats::assembly::ResolvedComponent), String> {
    let mut robot = editor.document.robot.clone();
    let index = if let Some(index) = editor.moving {
        robot.components[index] = component;
        index
    } else {
        robot.components.push(component);
        robot.components.len() - 1
    };
    let mut frozen = catalog.freeze(&robot)?;
    Ok((
        frozen
            .assembly
            .parts
            .get(index)
            .ok_or("Missing placement transform")?
            .transform,
        frozen.models.remove(index),
    ))
}
fn validate_on_view(
    editor: &Editor,
    catalog: &Catalog,
    component: &RobotComponent,
    pose: Mat4,
    model: &ra2_formats::assembly::ResolvedComponent,
    view: &View,
    contacts: &mut Vec<FitContact>,
) -> Result<(), String> {
    let mut collisions = view.collisions.clone();
    let key = normalize(&component.definition);
    let shapes = if model.key == key {
        catalog.collisions.get(&key).cloned()
    } else {
        None
    }
    .unwrap_or_else(|| arena_runtime::robot::collision_parts(&model.model));
    collisions.insert(key, shapes);
    let parent = component.parent.filter(|&i| i != 0).and_then(|i| {
        let p = view.assembly.as_ref()?.parts.get(i)?;
        Some((view.models.get(&p.model)?.as_ref(), p.transform))
    });
    validate_using(
        editor,
        catalog,
        component,
        pose,
        &model.model,
        parent,
        view.assembly.as_ref(),
        &collisions,
        contacts,
    )?;
    if let Some(index) = editor.moving {
        let mut robot = editor.document.robot.clone();
        robot.components[index] = component.clone();
        let frozen = catalog.freeze(&robot)?;
        for part in frozen
            .assembly
            .parts
            .iter()
            .filter(|p| p.component != index && editor.moving_contains(p.component))
        {
            let model = &frozen.models[part.component];
            collisions.insert(
                normalize(&robot.components[part.component].definition),
                arena_runtime::robot::collision_parts(&model.model),
            );
            validate_using(
                editor,
                catalog,
                &robot.components[part.component],
                part.transform,
                &model.model,
                robot.components[part.component]
                    .parent
                    .filter(|&i| i != 0)
                    .map(|i| {
                        (
                            frozen.models[i].model.as_ref(),
                            frozen.assembly.parts[i].transform,
                        )
                    }),
                view.assembly.as_ref(),
                &collisions,
                contacts,
            )?;
        }
    }
    Ok(())
}
#[cfg(test)]
pub fn candidate(
    editor: &Editor,
    catalog: &Catalog,
    pick: &Pick,
    assembly: Option<&RobotAssembly>,
) -> Result<RobotComponent, String> {
    if editor.moving_contains(pick.component) {
        return Err("Cannot mount a component onto itself or its children".into());
    }
    candidate_impl(
        editor,
        editor.pending.as_deref(),
        catalog,
        pick,
        assembly,
        None,
        true,
    )
}
pub fn candidate_on_view(
    editor: &Editor,
    catalog: &Catalog,
    pick: &Pick,
    view: &View,
) -> Result<RobotComponent, String> {
    candidate_impl(
        editor,
        editor.pending.as_deref(),
        catalog,
        pick,
        view.assembly.as_ref(),
        Some(&view.models),
        true,
    )
}
/// Inspect the browser selection using the same installed pose as a floor snap.
pub(super) fn catalog_floor_pose(
    editor: &Editor,
    catalog: &Catalog,
) -> Option<(Mat4, ra2_formats::assembly::ResolvedComponent)> {
    let floor = Pick {
        component: 0,
        position: Vec3::ZERO,
        normal: Vec3::Y,
        attachment: None,
        face: 0,
        uv: Vec2::ZERO,
    };
    let mut part = candidate_impl(
        editor,
        Some(&editor.component),
        catalog,
        &floor,
        None,
        None,
        true,
    )
    .ok()?;
    resolved_pose(editor, catalog, &mut part, true).ok()
}
fn chassis_mount_normal(
    asset: &super::catalog::ComponentAsset,
    own: &Attachment,
    normal: Vec3,
) -> Vec3 {
    if normal.y.abs() > 0.7 {
        if asset.mounts_under_floor() {
            // In socket coordinates the roller extends away from its mounting plate.
            let inverse = own.transform.inverse();
            let (lo, hi) = asset
                .model
                .objects
                .iter()
                .filter(|o| o.visible)
                .flat_map(|o| o.positions())
                .map(|p| inverse.transform_point3(p).z)
                .fold((0.0_f32, 0.0_f32), |(lo, hi), z| (lo.min(z), hi.max(z)));
            if hi > -lo { -Vec3::Y } else { Vec3::Y }
        } else {
            Vec3::Y
        }
    } else {
        normal
    }
}

fn candidate_impl(
    editor: &Editor,
    key: Option<&str>,
    catalog: &Catalog,
    pick: &Pick,
    assembly: Option<&RobotAssembly>,
    posed_models: Option<&BTreeMap<String, Arc<Model>>>,
    strict: bool,
) -> Result<RobotComponent, String> {
    if editor.moving_contains(pick.component) {
        return Err("Cannot mount a component onto itself or its children".into());
    }
    if strict && pick.face == usize::MAX {
        return Err("Point at a chassis panel or matching attachment".into());
    }
    let key = key.ok_or("Select a component and click Attach")?;
    let asset = catalog
        .components
        .get(key)
        .ok_or("Missing component template")?;
    let mut settings = BTreeMap::new();
    let class = asset.definition.value("base").to_string();
    if class == "BurstMotor" {
        settings.insert("start_angle".into(), "0".into());
        settings.insert("stop_angle".into(), "2.4".into());
    }
    if class == "SmartZone" {
        settings.insert("zone".into(), "Zone".into());
    }
    let own = selected_socket(&asset.model, editor.selected_socket)
        .ok_or("Select an attachment point in the component preview")?;
    let own_mount = socket_id(own).ok_or("Attachment has no ID")?;
    let own_type = own
        .properties
        .get("attach")
        .map(String::as_str)
        .unwrap_or("");
    if strict && !mountable_socket(own) {
        return Err("Select a mounting attachment point, not an output shaft".into());
    }
    let (parent_mount, mounting) = if pick.component == 0 {
        if strict && !has_kind(own_type, "Base_F") {
            return Err("This attachment requires a matching component socket".into());
        }
        let normal = chassis_mount_normal(asset, own, pick.normal);
        let mut position = pick.position;
        if normal.y.abs() > 0.999 {
            position.y = 0.0;
        }
        (
            0,
            MountPlacement {
                position,
                rotation: Quat::from_rotation_arc(Vec3::Z, normal),
                twist: std::f32::consts::PI - editor.attach_angle,
                offset: editor.attach_offset,
            },
        )
    } else {
        if strict && pick.attachment.is_none() {
            return Err("Point at the baseplate or an explicit matching attachment".into());
        }
        let assembly = assembly.ok_or("No robot assembly")?;
        let part = &assembly.parts[pick.component];
        let parent = catalog
            .components
            .get(&normalize(
                &editor.document.robot.components[pick.component].definition,
            ))
            .ok_or("Missing parent component")?;
        let model = posed_models
            .and_then(|models| models.get(&part.model))
            .unwrap_or(&parent.model);
        let socket = model
            .attachments
            .iter()
            .filter(|a| {
                let id = socket_id(a);
                pick.attachment.is_none_or(|selected| id == Some(selected))
                    && (!strict || available_target(editor, own_type, pick.component, a))
            })
            .filter_map(|a| {
                Some((
                    a.properties.get("id")?.parse::<u32>().ok()?,
                    part.transform
                        .transform_point3(a.transform.transform_point3(Vec3::ZERO)),
                ))
            })
            .min_by(|a, b| {
                a.1.distance_squared(pick.position)
                    .total_cmp(&b.1.distance_squared(pick.position))
            })
            .ok_or("Parent has no available attachment points")?;
        (
            socket.0,
            MountPlacement {
                twist: std::f32::consts::PI - editor.attach_angle,
                offset: editor.attach_offset,
                ..Default::default()
            },
        )
    };
    Ok(RobotComponent {
        parent: Some(pick.component),
        parent_mount,
        own_mount,
        mounting,
        class,
        definition: asset.reference.clone(),
        settings: editor
            .moving
            .and_then(|i| editor.document.robot.components.get(i))
            .map_or(settings, |c| c.settings.clone()),
    })
}

/// Reject overlaps of native collision proxies. Socket mates can interlock;
/// source `passthru` proxies are explicitly allowed to cross chassis panels.
#[cfg(test)]
pub fn validate(
    editor: &Editor,
    catalog: &Catalog,
    component: &RobotComponent,
    pose: Mat4,
    assembly: Option<&RobotAssembly>,
) -> Result<(), String> {
    validate_using(
        editor,
        catalog,
        component,
        pose,
        &catalog.components[&normalize(&component.definition)].model,
        None,
        assembly,
        &catalog.collisions,
        &mut vec![],
    )
}
#[derive(Clone, Debug)]
pub(crate) struct FitContact {
    pub component: usize,
    pub(super) surface: super::intersection::Intersection,
    pub obstacle: String,
    pub point: Vec3,
    pub normal: Vec3,
    pub depth: f32,
}
fn validate_using(
    editor: &Editor,
    catalog: &Catalog,
    component: &RobotComponent,
    pose: Mat4,
    model: &Model,
    parent: Option<(&Model, Mat4)>,
    assembly: Option<&RobotAssembly>,
    collisions: &BTreeMap<String, Vec<(String, bevy_rapier3d::prelude::Collider)>>,
    contacts: &mut Vec<FitContact>,
) -> Result<(), String> {
    use bevy_rapier3d::{parry::query, prelude::Collider, rapier::math::Pose};
    let assembly = assembly.ok_or("Robot assembly is not ready")?;
    let key = normalize(&component.definition);
    let shapes = collisions.get(&key).map(Vec::as_slice).unwrap_or_default();
    let asset = &catalog.components[&key];
    let passthru = asset
        .definition
        .value("passthru")
        .split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .collect::<Vec<_>>();
    let through_hull = asset.passes_through_hull();
    let (_, rotation, translation) = pose.to_scale_rotation_translation();
    let position = Pose::from_parts(translation, rotation);
    let chassis = editor
        .document
        .robot
        .chassis
        .model
        .as_ref()
        .and_then(|m| m.objects.first());
    let height = editor.document.robot.chassis.height;
    // A seated component socket supports exterior wheels and tools. Once the
    // player slides the socket apart, require actual model contact again.
    let enclosed = asset.requires_enclosure();
    if enclosed
        && let Some(hit) =
            chassis.and_then(|shell| super::fit_map::board_contact(model, pose, shell))
    {
        contacts.push(hit);
    }
    if (enclosed
        || component.parent == Some(0)
        || component.mounting.offset.abs() > FLOOR_CLEARANCE)
        && let Some(shell) = chassis
        && let Some(center) = Center::from_model(model, pose)
        && !Interior::new(shell).contains(&center)
        && (enclosed || {
            let part = Surface::model(model, pose);
            !Surface::panel(shell).touches(&part)
                && !parent.is_some_and(|(model, transform)| {
                    Surface::model(model, transform).touches(&part)
                })
        })
    {
        contacts.push(FitContact {
            component: 0,
            surface: Default::default(),
            obstacle: if enclosed {
                "Outside chassis"
            } else {
                "Detached from chassis"
            }
            .into(),
            point: center.point,
            normal: Vec3::ZERO,
            depth: 0.,
        });
    }
    let mut points = model
        .objects
        .iter()
        .filter(|object| object.visible)
        .flat_map(|object| object.positions())
        .map(|point| pose.transform_point3(point));
    if let Some(first) = points.next() {
        let (low, high) = points.fold((first, first), |(low, high), point| {
            (
                if point.y < low.y { point } else { low },
                if point.y > high.y { point } else { high },
            )
        });
        if !may_extend_outside(asset, &component.class) {
            for (p, plane, normal, name) in [
                (low, 0., Vec3::Y, "Floor"),
                (high, height, -Vec3::Y, "Roof"),
            ] {
                let depth = (plane - p.y) * normal.y;
                if depth > FIT_TOLERANCE {
                    contacts.push(FitContact {
                        component: 0,
                        surface: super::intersection::Intersection::horizontal_cut(
                            model, pose, plane,
                        ),
                        obstacle: name.into(),
                        point: Vec3::new(p.x, plane, p.z),
                        normal,
                        depth,
                    });
                }
            }
        }
    }
    // A chassis is a hollow shell. A closed trimesh query can interpret the
    // entire interior as solid; test its panels separately instead.
    let chassis_shapes = chassis
        .map(|o| {
            o.faces
                .iter()
                .map(|f| {
                    let [a, b, c] = f
                        .vertices
                        .map(|v| o.transform.transform_point3(o.vertices[v]));
                    ("chassis panel".to_string(), Collider::triangle(a, b, c))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for part in &assembly.parts {
        if editor.moving_contains(part.component)
            || !part.visible
            || (part.component > 0 && component.parent == Some(part.component))
        {
            continue;
        }
        let targets = if part.component == 0 {
            chassis_shapes.clone()
        } else {
            collisions.get(&part.model).cloned().unwrap_or_default()
        };
        let (_, r, t) = part.transform.to_scale_rotation_translation();
        let other = Pose::from_parts(t, r);
        let mut deepest: Option<FitContact> = None;
        let mut surface = super::intersection::Intersection::default();
        for (name, shape) in shapes {
            if part.component == 0 && (through_hull || passthru.contains(name)) {
                continue;
            }
            for (face_index, (_, target)) in targets.iter().enumerate() {
                if let Some(c) = query::contact(
                    &position,
                    shape.raw.as_ref(),
                    &other,
                    target.raw.as_ref(),
                    0.0,
                )
                .ok()
                .flatten()
                .filter(|c| c.dist < -FIT_TOLERANCE)
                {
                    surface.add(shape, pose, target, part.transform);
                    if deepest.as_ref().is_some_and(|hit| -c.dist <= hit.depth) {
                        continue;
                    }
                    let obstacle = if part.component == 0 {
                        if c.normal2.y.abs() > 0.98 && c.point2.y.abs() < 0.008 {
                            "Floor".into()
                        } else if c.normal2.y.abs() > 0.98 && (c.point2.y - height).abs() < 0.008 {
                            "Roof".into()
                        } else {
                            "Chassis panel".into()
                        }
                    } else {
                        editor
                            .document
                            .robot
                            .components
                            .get(part.component)
                            .and_then(|c| catalog.components.get(&normalize(&c.definition)))
                            .map_or_else(
                                || format!("Part {}", part.component),
                                |a| a.name().to_owned(),
                            )
                    };
                    deepest = Some(FitContact {
                        component: part.component,
                        surface: Default::default(),
                        obstacle,
                        point: c.point2,
                        normal: if part.component == 0 {
                            chassis
                                .and_then(|o| {
                                    o.faces.get(face_index).map(|f| {
                                        -(part.transform * o.transform)
                                            .transform_vector3(f.normals[0])
                                            .normalize_or_zero()
                                    })
                                })
                                .unwrap_or(c.normal2)
                        } else {
                            c.normal2
                        },
                        depth: -c.dist,
                    });
                }
            }
        }
        if let Some(mut hit) = deepest {
            hit.surface = surface;
            contacts.push(hit);
        }
    }
    if contacts.is_empty() {
        Ok(())
    } else {
        contacts.sort_by(|a, b| b.depth.total_cmp(&a.depth));
        Err(format!("Blocked by {}", contacts[0].obstacle))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::catalog::ComponentAsset;
    use std::sync::Arc;

    fn mount(id: u32, kind: &str) -> Attachment {
        Attachment {
            name: format!("point{id}"),
            transform: Mat4::IDENTITY,
            properties: [
                ("id".into(), id.to_string()),
                ("attach".into(), kind.into()),
            ]
            .into(),
        }
    }

    #[test]
    fn connection_types_ignore_case_but_preserve_gender_and_family() {
        assert!(compatible("axle_F", "Axle_M"));
        assert!(compatible("BASE_f", "base_m"));
        assert!(!compatible("Generic_M", "Axle_M"));
        assert!(!compatible("Generic_M", "Generic_M"));
        assert!(!compatible("Generic_M", "Base_F"));
        assert!(!compatible("Base_F", "Base_F"));
        assert!(!compatible("Axle_M", "Base_F"));
        assert!(!compatible("Base", "Base_F"));
    }

    #[test]
    fn output_shafts_are_not_mounting_sides() {
        assert!(!mountable_socket(&mount(1, "Axle_M")));
        assert!(!mountable_socket(&mount(1, "Generic_M")));
        assert!(mountable_socket(&mount(1, "Generic_M, Generic_F, Axle_F")));
        assert!(compatible("Generic_F", "Generic_M, Generic_F, Axle_F"));
        assert!(!compatible("Generic_F", "Base_F, Generic_F"));
        assert!(mountable_socket(&mount(1, "Axle_F")));
        let mut piston_shaft = mount(1, "Generic_M");
        piston_shaft
            .properties
            .insert("host".into(), "shaft".into());
        assert!(!mountable_socket(&piston_shaft));
    }

    #[test]
    fn placement_markers_exclude_used_and_incompatible_connectors() {
        let mut editor = Editor::default();
        let mut motor = editor.document.robot.components[0].clone();
        motor.parent = Some(0);
        motor.own_mount = 1;
        editor.document.robot.components.push(motor.clone());
        assert!(!available_target(&editor, "Base_F", 1, &mount(3, "axle_M")));
        assert!(!available_target(&editor, "Base_M", 1, &mount(1, "Base_F")));
        assert!(available_target(&editor, "Axle_F", 1, &mount(3, "axle_M")));
        motor.parent = Some(1);
        motor.parent_mount = 3;
        editor.document.robot.components.push(motor);
        assert!(!available_target(&editor, "Axle_F", 1, &mount(3, "axle_M")));
    }

    #[test]
    fn socket_ids_are_not_gmf_record_indices() {
        let mut model = Model {
            attachments: vec![mount(3, "axle_M"), mount(2, "base_F"), mount(1, "Base_F")],
            ..Default::default()
        };
        assert_eq!(default_socket(&model), 1);
        assert_eq!(socket_id(selected_socket(&model, 2).unwrap()), Some(2));
        assert!(selected_socket(&model, 99).is_none());
        model.attachments = vec![mount(2, "Base_F")];
        assert_eq!(socket_id(selected_socket(&model, 1).unwrap()), Some(2));
    }

    #[test]
    fn lowercase_base_mount_is_accepted_and_selected_id_is_saved() {
        let key = "components/test.txt";
        let asset = ComponentAsset {
            key: key.into(),
            reference: "Components\\test.txt".into(),
            definition: ra2_formats::components::ComponentDefinition::parse("base=SpinMotor"),
            model: Arc::new(Model {
                attachments: vec![mount(2, "base_F"), mount(1, "Base_F"), mount(3, "axle_M")],
                ..Default::default()
            }),
            source: Default::default(),
            preview: String::new(),
        };
        let catalog = Catalog {
            components: [(key.into(), asset)].into(),
            ..Default::default()
        };
        let mut editor = Editor {
            pending: Some(key.into()),
            selected_socket: 2,
            ..Default::default()
        };
        let pick = Pick {
            attachment: None,
            component: 0,
            position: Vec3::ZERO,
            normal: Vec3::Y,
            face: 0,
            uv: arena_core::Vec2::ZERO,
        };
        let part = candidate(&editor, &catalog, &pick, None).unwrap();
        assert_eq!(part.own_mount, 2);
        assert_eq!(part.definition, "Components\\test.txt");
        editor.selected_socket = 3;
        assert!(candidate(&editor, &catalog, &pick, None).is_err());
        editor.selected_socket = 99;
        assert!(candidate(&editor, &catalog, &pick, None).is_err());
    }

    #[test]
    fn collision_proxies_reject_overlap_and_allow_clearance() {
        use bevy_rapier3d::prelude::Collider;
        let key = "components/test.txt";
        let asset = ComponentAsset {
            key: key.into(),
            reference: key.into(),
            definition: ra2_formats::components::ComponentDefinition::parse(""),
            model: Arc::new(Model::default()),
            source: Default::default(),
            preview: String::new(),
        };
        let catalog = Catalog {
            components: [(key.into(), asset)].into(),
            collisions: [(
                key.into(),
                vec![("body".into(), Collider::cuboid(0.2, 0.2, 0.2))],
            )]
            .into(),
            ..Default::default()
        };
        let editor = Editor::default();
        let part = RobotComponent {
            parent: Some(0),
            parent_mount: 0,
            own_mount: 1,
            mounting: Default::default(),
            class: "Component".into(),
            definition: key.into(),
            settings: Default::default(),
        };
        let assembly = RobotAssembly {
            name: String::new(),
            parts: vec![AssemblyPart {
                component: 1,
                model: key.into(),
                transform: Mat4::IDENTITY,
                mass: 1.0,
                visible: true,
            }],
            mass: 1.0,
            bounds: (Vec3::ZERO, Vec3::ONE),
        };
        assert!(validate(&editor, &catalog, &part, Mat4::IDENTITY, Some(&assembly)).is_err());
        assert!(
            validate(
                &editor,
                &catalog,
                &part,
                Mat4::from_translation(Vec3::X),
                Some(&assembly)
            )
            .is_ok()
        );
    }

    #[test]
    #[ignore = "requires a local RA2 installation"]
    fn original_mounts_place_and_roundtrip_in_native_bot() {
        use crate::legacy_ui::assets::LegacyAssets;
        use ra2_formats::assembly::{ResolvedComponent, assemble};
        let root = std::env::var_os("RA2_GAME_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../RobotArena2")
            });
        let catalog = Catalog::load(&root, &mut LegacyAssets::default()).unwrap();
        let mut editor = Editor::default();
        editor.document.robot.chassis.bottom = vec![
            arena_core::Vec2::new(200.0, 200.0),
            arena_core::Vec2::new(800.0, 200.0),
            arena_core::Vec2::new(800.0, 800.0),
            arena_core::Vec2::new(200.0, 800.0),
        ];
        editor.document.robot.chassis.top = editor.document.robot.chassis.bottom.clone();
        arena_core::editor::chassis::rebuild(&mut editor.document.robot.chassis).unwrap();
        let pick = Pick {
            attachment: None,
            component: 0,
            position: Vec3::ZERO,
            normal: Vec3::Y,
            face: 0,
            uv: arena_core::Vec2::ZERO,
        };
        let mut checked = 0;
        for asset in catalog.components.values() {
            for socket in &asset.model.attachments {
                if !socket
                    .properties
                    .get("attach")
                    .is_some_and(|s| has_kind(s, "Base_F"))
                {
                    continue;
                }
                editor.pending = Some(asset.key.clone());
                editor.selected_socket = socket_id(socket).unwrap();
                let part = candidate(&editor, &catalog, &pick, None)
                    .unwrap_or_else(|e| panic!("{}: {e}", asset.key));
                assert_eq!(part.own_mount, editor.selected_socket);
                checked += 1;
            }
        }
        assert!(checked >= 80, "checked {checked} Base_F mounts");
        let find = |suffix: &str| {
            catalog
                .components
                .values()
                .find(|a| a.key.ends_with(suffix))
                .unwrap()
        };
        let board = catalog
            .components
            .values()
            .find(|a| a.definition.value("base") == "ControlBoard")
            .unwrap();
        let hollow = RobotAssembly {
            name: String::new(),
            parts: vec![AssemblyPart {
                component: 0,
                model: "@chassis".into(),
                transform: Mat4::IDENTITY,
                mass: 1.0,
                visible: true,
            }],
            mass: 1.0,
            bounds: (Vec3::ZERO, Vec3::ONE),
        };
        editor.floor_snap = true;
        let mut casters = 0;
        for asset in catalog
            .components
            .values()
            .filter(|a| a.mounts_under_floor())
        {
            editor.pending = Some(asset.key.clone());
            editor.selected_socket = default_socket(&asset.model);
            let mut part = candidate(&editor, &catalog, &pick, None).unwrap();
            let (preview, model) =
                resolved_pose(&editor, &catalog, &mut part, editor.floor_snap).unwrap();
            assert!(validate(&editor, &catalog, &part, preview, Some(&hollow)).is_ok());
            let (saved, _) = freeze_candidate(&editor, &catalog, part).unwrap();
            assert!(saved.abs_diff_eq(preview, 1e-5));
            let top = model
                .model
                .objects
                .iter()
                .filter(|o| o.visible)
                .flat_map(|o| o.positions())
                .map(|p| saved.transform_point3(p).y)
                .reduce(f32::max)
                .unwrap();
            assert!((top + FLOOR_CLEARANCE).abs() < 1e-5, "{}", asset.key);
            let vertices: Vec<_> = model
                .model
                .objects
                .iter()
                .filter(|o| o.visible)
                .flat_map(|o| o.positions())
                .map(|p| saved.transform_point3(p))
                .collect();
            let bottom = vertices.iter().map(|p| p.y).reduce(f32::min).unwrap();
            let width_at = |height: f32| {
                let (lo, hi) = vertices
                    .iter()
                    .filter(|p| (p.y - height).abs() < 0.001)
                    .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| {
                        (lo.min(p.x), hi.max(p.x))
                    });
                hi - lo
            };
            assert!(
                width_at(top) > width_at(bottom),
                "{}: mounting plate must sit above the roller",
                asset.key
            );
            casters += 1;
        }
        assert!(casters >= 4);
        editor.floor_snap = false;
        editor.pending = Some(board.key.clone());
        editor.selected_socket = default_socket(&board.model);
        let board_part = candidate(&editor, &catalog, &pick, None).unwrap();
        let pose = board_part.mounting.matrix()
            * selected_socket(&board.model, board_part.own_mount)
                .unwrap()
                .transform
                .inverse();
        assert!(
            validate(&editor, &catalog, &board_part, pose, Some(&hollow)).is_ok(),
            "the inside of a chassis must remain hollow"
        );
        let through_roof =
            Mat4::from_translation(Vec3::Y * (editor.document.robot.chassis.height - 0.07)) * pose;
        assert!(
            validate(&editor, &catalog, &board_part, through_roof, Some(&hollow)).is_err(),
            "a component crossing the roof must be rejected"
        );
        let above_roof =
            Mat4::from_translation(Vec3::Y * (editor.document.robot.chassis.height + 0.5)) * pose;
        assert!(
            validate(&editor, &catalog, &board_part, above_roof, Some(&hollow)).is_err(),
            "a component above the roof must be rejected"
        );
        let below_floor = Mat4::from_translation(Vec3::Y * -0.5) * pose;
        assert!(
            validate(&editor, &catalog, &board_part, below_floor, Some(&hollow)).is_err(),
            "a component below the floor must be rejected"
        );
        for category in ["weapons", "extras"] {
            let asset = catalog
                .browser(category)
                .into_iter()
                .find(|asset| {
                    asset
                        .model
                        .objects
                        .iter()
                        .any(|object| object.visible && object.positions().next().is_some())
                })
                .unwrap_or_else(|| panic!("missing {category} asset"));
            let mut part = board_part.clone();
            part.definition = asset.key.clone();
            part.class = asset.definition.value("base").into();
            for y in [-10.0, 10.0] {
                assert!(
                    validate(
                        &editor,
                        &catalog,
                        &part,
                        Mat4::from_translation(Vec3::Y * y),
                        Some(&hollow)
                    )
                    .is_err(),
                    "a free {category} mount must keep its center in the chassis: {}",
                    asset.name()
                );
            }
        }
        let tank = catalog
            .components
            .values()
            .find(|a| a.definition.value("dir") == "airtank_big")
            .unwrap();
        let motor = find("styles/ztek2.txt");
        let original_chassis = editor.document.robot.chassis.clone();
        editor.document.robot.chassis.height = 1.5;
        arena_core::editor::chassis::rebuild(&mut editor.document.robot.chassis).unwrap();
        for asset in [tank, find("battpack1.txt")] {
            editor.pending = Some(asset.key.clone());
            editor.selected_socket = default_socket(&asset.model);
            let part = candidate(&editor, &catalog, &pick, None).unwrap();
            let (pose, model) = freeze_candidate(&editor, &catalog, part.clone()).unwrap();
            let shell = &editor
                .document
                .robot
                .chassis
                .model
                .as_ref()
                .unwrap()
                .objects[0];
            let wall = shell.positions().map(|p| p.x).reduce(f32::max).unwrap();
            let center = Center::from_model(&model.model, pose).unwrap().point;
            let edge = model
                .model
                .objects
                .iter()
                .filter(|o| o.visible)
                .flat_map(|o| o.positions())
                .map(|p| pose.transform_point3(p).x)
                .reduce(f32::min)
                .unwrap();
            for (x, expected) in [
                (-center.x, true),
                (wall - edge, false),
                (wall - edge + 0.03, false),
            ] {
                let mut placed = part.clone();
                placed.mounting.position += Vec3::new(x, 0.75 - center.y, -center.z);
                let (pose, resolved) = freeze_candidate(&editor, &catalog, placed.clone()).unwrap();
                let fit = validate_using(
                    &editor,
                    &catalog,
                    &placed,
                    pose,
                    &resolved.model,
                    None,
                    Some(&hollow),
                    &catalog.collisions,
                    &mut Vec::new(),
                );
                assert_eq!(fit.is_ok(), expected, "{} at {x}: {fit:?}", asset.name());
                if !expected {
                    assert!(fit.unwrap_err().contains("Outside chassis"));
                }
            }
        }
        editor.document.robot.chassis = original_chassis;
        for (asset, id) in [
            (board, default_socket(&board.model)),
            (tank, default_socket(&tank.model)),
            (motor, 1),
            (motor, 2),
        ] {
            editor.pending = Some(asset.key.clone());
            editor.selected_socket = id;
            editor
                .document
                .robot
                .components
                .push(candidate(&editor, &catalog, &pick, None).unwrap());
        }
        let resolved = |robot: &RobotDefinition| {
            robot
                .components
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    if i == 0 {
                        ResolvedComponent {
                            key: "@chassis".into(),
                            model: Arc::new(robot.chassis.model.clone().unwrap()),
                            hidden: false,
                        }
                    } else {
                        let a = &catalog.components[&normalize(&c.definition)];
                        ResolvedComponent {
                            key: a.key.clone(),
                            model: a.model.clone(),
                            hidden: false,
                        }
                    }
                })
                .collect::<Vec<_>>()
        };
        let assembly = assemble(&editor.document.robot, &resolved(&editor.document.robot)).unwrap();
        let wheel = find("miniwheel.txt");
        editor.pending = Some(wheel.key.clone());
        editor.selected_socket = default_socket(&wheel.model);
        let wheel_pick = Pick {
            attachment: Some(3),
            component: 3,
            position: Vec3::ZERO,
            ..pick
        };
        let wheel_part = candidate(&editor, &catalog, &wheel_pick, Some(&assembly)).unwrap();
        assert_eq!(wheel_part.parent_mount, 3); // ztek's axle_M -> wheel's Axle_F
        // Move the entire plugged-in axle beyond the panel, then separate the
        // wheel along its socket axis. The first pose has support, the second does not.
        let beyond_panel = Mat4::from_translation(Vec3::X * 2.);
        let axle = beyond_panel * assembly.parts[3].transform;
        for offset in [0., 1.] {
            let mut placed = wheel_part.clone();
            placed.mounting.offset = offset;
            let (pose, resolved) = freeze_candidate(&editor, &catalog, placed.clone()).unwrap();
            let fit = validate_using(
                &editor,
                &catalog,
                &placed,
                beyond_panel * pose,
                &resolved.model,
                Some((&motor.model, axle)),
                Some(&hollow),
                &catalog.collisions,
                &mut Vec::new(),
            );
            assert_eq!(fit.is_ok(), offset == 0., "wheel offset {offset}: {fit:?}");
        }
        editor.document.robot.components.push(wheel_part);
        assert!(
            candidate(&editor, &catalog, &wheel_pick, Some(&assembly)).is_err(),
            "occupied axle must be rejected"
        );
        let bytes = ra2_formats::bot::encode(&editor.document.robot).unwrap();
        let robot = ra2_formats::bot::decode(&bytes).unwrap();
        assert_eq!(robot.components[3].own_mount, 1);
        assert_eq!(robot.components[4].own_mount, 2);
        let assembly = assemble(&robot, &resolved(&robot)).unwrap();
        for (i, asset, id) in [(3, motor, 1), (4, motor, 2)] {
            let socket = selected_socket(&asset.model, id).unwrap();
            let frame = assembly.parts[i].transform * socket.transform;
            assert!(frame.transform_point3(Vec3::ZERO).length() < 1e-5);
            assert!(frame.transform_vector3(Vec3::Z).dot(Vec3::Y) > 0.999);
        }
        println!(
            "Checked {checked} original base mounts, both Z-Tek mounts, large air tank, mixed-case wheel coupling, occupancy and BOT roundtrip"
        );
    }
}
