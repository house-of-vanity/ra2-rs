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
    if volume <= 0. {
        return Mass::default();
    }
    centre /= volume;
    let trace = spread.x_axis.x + spread.y_axis.y + spread.z_axis.z;
    Mass {
        mass: volume,
        centre: origin + centre,
        inertia: Mat3::from_diagonal(Vec3::splat(trace)) - spread - point(centre) * volume,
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
    let part = shape(&Collider::convex_hull(points)?);
    (part.mass > 0. && mass > 0.).then(|| {
        Mass {
            mass,
            inertia: part.inertia * (mass / part.mass),
            ..part
        }
        .into()
    })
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
