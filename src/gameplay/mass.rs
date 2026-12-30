//! Preserve each component's native mass when welding collision shapes. Scaling
//! one uniform-density compound to the total mass erases dense ballast and gives
//! small motor shafts the same density as large tyres/chassis volumes.
use super::{damage::Solid, *};
use bevy_rapier3d::rapier::{dynamics::MassProperties as NativeMass, glamx::MatExt};

/// Inertia stays a matrix until the end. Rapier turns it into three axes at every step, and
/// finds them from the smallest inertia on. A wheel or a disc has two equal ones there, so
/// its axes came out at random and the inertia about its axle could be a third of the real one.
#[derive(Default)]
struct Mass {
    mass: f32,
    centre: Vec3,
    /// About the centre.
    inertia: Mat3,
}
fn outer(v: Vec3) -> Mat3 {
    Mat3::from_cols(v * v.x, v * v.y, v * v.z)
}
/// Inertia of a mass of 1 at `v`.
fn point(v: Vec3) -> Mat3 {
    Mat3::from_diagonal(Vec3::splat(v.length_squared())) - outer(v)
}
impl From<NativeMass> for Mass {
    fn from(m: NativeMass) -> Self {
        Self {
            mass: m.mass(),
            centre: m.local_com,
            inertia: m.reconstruct_inertia_matrix(),
        }
    }
}
impl From<Mass> for NativeMass {
    fn from(m: Mass) -> Self {
        let mut axes = m.inertia.symmetric_eigen();
        let [low, middle, high] = axes.eigenvalues.to_array();
        if high - middle > middle - low {
            // Start from the value that stands apart.
            axes = (-m.inertia).symmetric_eigen();
            axes.eigenvalues *= -1.;
        }
        Self::with_principal_inertia_frame(
            m.centre,
            m.mass,
            axes.eigenvalues.max(Vec3::ZERO),
            Quat::from_mat3(&axes.eigenvectors).normalize(),
        )
    }
}
impl std::iter::Sum for Mass {
    fn sum<I: Iterator<Item = Self>>(parts: I) -> Self {
        let parts: Vec<_> = parts.filter(|p| p.mass > 0.).collect();
        let mass: f32 = parts.iter().map(|p| p.mass).sum();
        if mass <= 0. {
            return Self::default();
        }
        let centre = parts.iter().map(|p| p.centre * p.mass).sum::<Vec3>() / mass;
        let inertia = parts.iter().fold(Mat3::ZERO, |sum, p| {
            sum + p.inertia + point(p.centre - centre) * p.mass
        });
        Self {
            mass,
            centre,
            inertia,
        }
    }
}
/// A shape of density 1. Hulls are added up from tetrahedra.
fn shape(collider: &Collider) -> Mass {
    let Some(hull) = collider.raw.as_convex_polyhedron() else {
        return collider.raw.mass_properties(1.).into();
    };
    let (points, triangles) = hull.to_trimesh();
    tetrahedra(&points, triangles)
}
/// A closed surface of density 1. Turned inside out, it has the same centre and inertia, because
/// its volume is negative as well.
fn tetrahedra(points: &[Vec3], triangles: impl IntoIterator<Item = [u32; 3]>) -> Mass {
    let origin = points[0];
    let (mut volume, mut centre, mut spread) = (0., Vec3::ZERO, Mat3::ZERO);
    for corners in triangles {
        let [a, b, c] = corners.map(|i| points[i as usize] - origin);
        let sum = a + b + c;
        let size = a.dot(b.cross(c));
        volume += size / 6.;
        centre += sum * size / 24.;
        spread += (outer(sum) + outer(a) + outer(b) + outer(c)) * (size / 120.);
    }
    if volume == 0. {
        return Mass::default();
    }
    centre /= volume;
    let trace = spread.x_axis.x + spread.y_axis.y + spread.z_axis.z;
    let inertia = Mat3::from_diagonal(Vec3::splat(trace)) - spread - point(centre) * volume;
    Mass {
        mass: volume.abs(),
        centre: origin + centre,
        inertia: inertia * volume.signum(),
    }
}
fn solid(solid: &Solid) -> Mass {
    let Mass {
        mass,
        centre,
        inertia,
    } = shape(&solid.collider);
    let turn = Mat3::from_quat(solid.rotation);
    Mass {
        mass,
        centre: solid.position + solid.rotation * centre,
        inertia: turn * inertia * turn.transpose(),
    }
}

/// A hull with a mass of its own.
pub(crate) fn hull(points: &[Vec3], mass: f32) -> Option<NativeMass> {
    weighing(shape(&Collider::convex_hull(points)?), mass)
}
fn weighing(part: Mass, mass: f32) -> Option<NativeMass> {
    (part.mass > 0. && mass > 0.).then(|| {
        Mass {
            mass,
            inertia: part.inertia * (mass / part.mass),
            ..part
        }
        .into()
    })
}
/// A chassis as the original weighs it (53c400): its own surface with all notches, and not the
/// convex hull it touches with. Nothing if the surface has holes or adds up to nonsense. The
/// original only looks out for a volume of zero, and then takes the origin as centre (528c9d).
pub(crate) fn chassis(surface: &arena_core::Object, mass: f32) -> Option<NativeMass> {
    let points: Vec<_> = surface.positions().collect();
    let faces = surface.faces.iter();
    let triangles: Vec<_> = faces.map(|f| f.vertices.map(|i| i as u32)).collect();
    if (triangles.iter().flatten()).any(|i| *i as usize >= points.len()) {
        return None;
    }
    // The faces of a closed surface look in all directions alike.
    let (mut sum, mut area) = (Vec3::ZERO, 0.);
    for corners in &triangles {
        let [a, b, c] = corners.map(|i| points[i as usize]);
        let face = (b - a).cross(c - a);
        sum += face;
        area += face.length();
    }
    if area == 0. || sum.length() > 0.001 * area {
        return None;
    }
    let solid = tetrahedra(&points, triangles);
    let low = points.iter().copied().reduce(Vec3::min)?;
    let high = points.iter().copied().reduce(Vec3::max)?;
    let inside = solid.centre.cmpge(low).all() && solid.centre.cmple(high).all();
    let least = solid.inertia.symmetric_eigen().eigenvalues.min_element();
    (inside && least > 0.)
        .then(|| weighing(solid, mass))
        .flatten()
}
pub(crate) fn sum(parts: impl IntoIterator<Item = NativeMass>) -> NativeMass {
    let parts: Vec<_> = parts.into_iter().collect();
    match parts[..] {
        // Going through a matrix would round these.
        [] => NativeMass::default(),
        [part] => part,
        _ => parts.into_iter().map(Mass::from).sum::<Mass>().into(),
    }
}

pub(crate) fn properties(solids: &[Solid], masses: &[(usize, f32)]) -> MassProperties {
    let whole: Mass = masses
        .iter()
        .map(|&(component, mass)| {
            let part: Mass = solids
                .iter()
                .filter(|s| s.component == component)
                .map(solid)
                .sum();
            if part.mass > 0. {
                Mass {
                    mass,
                    inertia: part.inertia * (mass / part.mass),
                    ..part
                }
            } else {
                NativeMass::new(Vec3::ZERO, mass, Vec3::splat(mass * 0.00001)).into()
            }
        })
        .sum();
    MassProperties::from_rapier(whole.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn inertia(rotation: Quat, collider: Collider) -> Mat3 {
        let solid = Solid {
            tool: false,
            component: 0,
            profile: default(),
            position: Vec3::X * 0.27,
            rotation,
            collider,
        };
        let props = properties(&[solid], &[(0, 1.)]).into_rapier();
        let turn = Mat3::from_quat(rotation);
        turn.transpose() * props.reconstruct_inertia_matrix() * turn
    }
    /// Parts are never placed exactly straight.
    fn poses() -> impl Iterator<Item = Quat> {
        (0..200).map(|i| {
            let error = Vec3::new(1., 0.7, -0.4) * (i as f32 * 0.37).sin() * 10_f32.powi(-i % 7);
            Quat::from_scaled_axis(error) * Quat::from_rotation_arc(Vec3::Y, Vec3::X)
        })
    }
    #[test]
    fn wheels_and_discs_keep_the_inertia_about_their_axle() {
        // A tyre, a flat saw blade and a long shaft, as a cylinder and as a hull of 24 sides.
        for (half, radius) in [(0.1, 0.3), (0.01, 0.4), (0.5, 0.05)] {
            let rim = |x: f32| {
                (0..24).map(move |i| {
                    let (sin, cos) = (i as f32 * std::f32::consts::TAU / 24.).sin_cos();
                    Vec3::new(sin * radius, x, cos * radius)
                })
            };
            let hull = Collider::convex_hull(&rim(-half).chain(rim(half)).collect::<Vec<_>>());
            for (shape, slack) in [
                (Collider::cylinder(half, radius), 0.001),
                (hull.unwrap(), 0.03),
            ] {
                let about = 0.5 * radius * radius;
                let across = 0.25 * radius * radius + half * half / 3.;
                for pose in poses() {
                    let found = inertia(pose, shape.clone());
                    for (found, right) in [
                        (found.y_axis.y, about),
                        (found.x_axis.x, across),
                        (found.z_axis.z, across),
                    ] {
                        assert!(
                            (found / right - 1.).abs() < slack,
                            "{found}, not {right}, at {pose:?}"
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn any_inertia_keeps_its_axes() {
        // Different about every axis, unlike a wheel.
        for lengths in [
            Vec3::new(1., 2., 4.),
            Vec3::new(4., 5., 6.),
            Vec3::new(1., 5., 5.5),
        ] {
            for i in 0..200 {
                let turn =
                    Quat::from_euler(EulerRot::XYZ, i as f32, i as f32 * 0.7, 0.3 * i as f32);
                let turn = Mat3::from_quat(turn);
                let inertia = turn * Mat3::from_diagonal(lengths) * turn.transpose();
                let mass = Mass {
                    mass: 1.,
                    centre: Vec3::ZERO,
                    inertia,
                };
                let found = NativeMass::from(mass).reconstruct_inertia_matrix();
                assert!(
                    found.abs_diff_eq(inertia, 0.001),
                    "{found} is not {inertia}"
                );
            }
        }
    }
    /// A block of 4 × 1 × 3 with a notch of 2 × 1 × 2 cut into its front, seen from above as a U.
    fn notched() -> arena_core::Object {
        let outline = [
            (0, 0),
            (4, 0),
            (4, 3),
            (3, 3),
            (3, 1),
            (1, 1),
            (1, 3),
            (0, 3),
        ];
        let vertices = [0., 1.].into_iter();
        let vertices =
            vertices.flat_map(|y| outline.map(|(x, z)| Vec3::new(x as f32, y, z as f32)));
        // Three rectangles make up the U.
        let top = [
            [0, 5, 1],
            [1, 5, 4],
            [1, 4, 2],
            [2, 4, 3],
            [0, 7, 5],
            [7, 6, 5],
        ];
        let sides = (0..8).flat_map(|i| {
            let j = (i + 1) % 8;
            [[i, i + 8, j], [j, i + 8, j + 8]]
        });
        let faces = top.into_iter().map(|[a, b, c]| [a + 8, b + 8, c + 8]);
        let faces = faces.chain(top.map(|[a, b, c]| [a, c, b])).chain(sides);
        arena_core::Object {
            name: "chassis".into(),
            visible: true,
            parent: None,
            transform: Mat4::IDENTITY,
            vertices: vertices.collect(),
            faces: faces
                .map(|vertices| arena_core::Face {
                    vertices,
                    material: 0,
                    uv: [[0.; 2]; 3],
                    normals: [Vec3::ZERO; 3],
                })
                .collect(),
            material: 0,
            uv_channels: default(),
        }
    }
    #[test]
    fn a_notch_weighs_nothing_whichever_way_the_faces_look() {
        let mut surface = notched();
        for _ in 0..2 {
            let found = chassis(&surface, 8.).unwrap();
            assert!((found.mass() - 8.).abs() < 0.001);
            assert!(found.local_com.abs_diff_eq(Vec3::new(2., 0.5, 1.25), 0.001));
            // 12 cubes of 1 kg about the upright axis, less the 4 of the notch.
            let block = 12. * ((16. + 9.) / 12. + 0.25_f32.powi(2));
            let notch = 4. * ((4. + 4.) / 12. + 0.75_f32.powi(2));
            let upright = found.reconstruct_inertia_matrix().y_axis.y;
            assert!((upright - (block - notch)).abs() < 0.001, "{upright}");
            for face in &mut surface.faces {
                face.vertices.reverse();
            }
        }
    }
    /// Boxes in one closed surface: middle, size, and whether the faces look inwards.
    fn boxes(parts: &[(Vec3, Vec3, bool)]) -> arena_core::Object {
        let mut surface = notched();
        surface.vertices.clear();
        surface.faces.clear();
        for &(middle, size, inwards) in parts {
            let hull = Collider::cuboid(size.x / 2., size.y / 2., size.z / 2.);
            let (points, triangles) = hull.raw.as_cuboid().unwrap().to_trimesh();
            let first = surface.vertices.len();
            surface.vertices.extend(points.iter().map(|p| middle + *p));
            for triangle in triangles {
                let mut vertices = triangle.map(|i| first + i as usize);
                if inwards {
                    vertices.reverse();
                }
                surface.faces.push(arena_core::Face {
                    vertices,
                    material: 0,
                    uv: [[0.; 2]; 3],
                    normals: [Vec3::ZERO; 3],
                });
            }
        }
        surface
    }
    #[test]
    fn a_chassis_that_adds_up_to_nonsense_falls_back_to_its_hull() {
        let cube = (Vec3::ZERO, Vec3::splat(3.), false);
        let slab = (Vec3::ZERO, Vec3::new(1., 3., 3.), false);
        let weigh = |body, hole| chassis(&boxes(&[body, hole]), 8.);
        // A real hole.
        let hollow = weigh(cube, (Vec3::ZERO, Vec3::ONE, true)).unwrap();
        assert!(hollow.local_com.length() < 0.001);
        // Beside the slab it pulls the centre 2 cm out of the box around both.
        let beside = (Vec3::X * 1.2, Vec3::new(1., 1.65, 1.65), true);
        assert!(weigh(slab, beside).is_none());
        // Longer than the cube it takes away more inertia than there is.
        assert!(weigh(cube, (Vec3::ZERO, Vec3::new(12., 1.5, 0.75), true)).is_none());
    }
    #[test]
    fn a_chassis_that_encloses_nothing_falls_back_to_its_hull() {
        let broken: [fn(&mut arena_core::Object); 5] = [
            |surface| surface.faces.clear(),
            |surface| surface.vertices.clear(),
            |surface| surface.faces.truncate(6),
            |surface| surface.faces.pop().map_or((), drop),
            // Squashed flat.
            |surface| surface.vertices.iter_mut().for_each(|v| v.y = 0.),
        ];
        for change in broken {
            let mut surface = notched();
            change(&mut surface);
            assert!(chassis(&surface, 8.).is_none());
        }
        let parts = |chassis| damage::BodyParts {
            solids: vec![Solid {
                tool: false,
                component: 0,
                profile: default(),
                position: Vec3::ZERO,
                rotation: Quat::IDENTITY,
                collider: Collider::convex_hull(&notched().vertices).unwrap(),
            }],
            masses: vec![(0, 8.)],
            chassis,
            ..default()
        };
        let centre = |parts: damage::BodyParts| {
            let whole = parts.weigh(|_| true);
            assert!((whole.mass - 8.).abs() < 0.001);
            assert_eq!(parts.weigh(|component| component > 0).mass, 0.);
            whole.local_center_of_mass.z
        };
        assert!((centre(parts(None)) - 1.5).abs() < 0.001);
        assert!((centre(parts(chassis(&notched(), 8.))) - 1.25).abs() < 0.001);
    }
    #[test]
    fn a_wheel_weighs_as_much_as_its_tyre_and_its_sensor() {
        let corners: Vec<_> = (0..8)
            .map(|i| Vec3::new((i & 1) as f32, (i >> 1 & 1) as f32, (i >> 2) as f32))
            .collect();
        let tyre = Solid {
            tool: false,
            component: 3,
            profile: default(),
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            collider: Collider::convex_hull(&corners).unwrap(),
        };
        let parts = damage::BodyParts {
            solids: vec![tyre],
            masses: vec![(3, 19.)],
            sensors: vec![(3, hull(&corners, 8.).unwrap())],
            ..default()
        };
        let wheel = parts.weigh(|_| true);
        assert!((wheel.mass - 27.).abs() < 0.001);
        // A cube of 1 m: a sixth of its mass.
        let inertia = wheel.principal_inertia;
        assert!((inertia - Vec3::splat(4.5)).length() < 0.001, "{inertia}");
        assert_eq!(parts.weigh(|component| component != 3).mass, 0.);
    }
    #[test]
    fn dense_ballast_controls_centre_and_inertia_independent_of_mesh_volume() {
        let solids = vec![
            Solid {
                tool: false,
                component: 0,
                profile: default(),
                position: Vec3::Y,
                rotation: Quat::IDENTITY,
                collider: Collider::cuboid(1., 0.5, 1.),
            },
            Solid {
                tool: false,
                component: 1,
                profile: default(),
                position: Vec3::ZERO,
                rotation: Quat::IDENTITY,
                collider: Collider::cuboid(0.1, 0.1, 0.1),
            },
        ];
        let props = properties(&solids, &[(0, 10.), (1, 90.)]);
        assert!((props.mass - 100.).abs() < 0.001);
        assert!(
            props
                .local_center_of_mass
                .abs_diff_eq(Vec3::Y * 0.1, 0.0001)
        );
        let expected = 10. * (0.5_f32.powi(2) + 1.) / 3. + 90. * (0.1_f32.powi(2) * 2.) / 3. + 9.;
        let tensor = props.into_rapier().reconstruct_inertia_matrix();
        assert!(
            (tensor.x_axis.x - expected).abs() < expected * 0.0002,
            "inertia {:?}, expected {expected}; properties {props:?}",
            tensor
        );
        // Removing the ballast recomputes, instead of leaving a hidden weight.
        let bare = properties(&solids[..1], &[(0, 10.)]);
        assert!(bare.local_center_of_mass.abs_diff_eq(Vec3::Y, 0.0001));
    }
}
