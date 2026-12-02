//! Surface shared by a moving convex collision hull and a struck panel or component.
use bevy::prelude::*;
use bevy_rapier3d::{parry::shape::ConvexPolyhedron, prelude::Collider};

#[derive(Clone, Debug, Default)]
pub(super) struct Intersection {
    pub tiles: Vec<Vec<Vec3>>,
    pub seam: Vec<[Vec3; 2]>,
}

fn face_points(hull: &ConvexPolyhedron, index: usize) -> impl Iterator<Item = Vec3> + '_ {
    let face = &hull.faces()[index];
    let start = face.first_vertex_or_edge as usize;
    hull.vertices_adj_to_face()[start..start + face.num_vertices_or_edges as usize]
        .iter()
        .map(|&i| hull.points()[i as usize])
}

impl Intersection {
    /// Floor and roof also constrain the visible model, including parts without
    /// a blocking collision proxy. Trace the same mesh that this rule tests.
    pub fn horizontal_cut(model: &arena_core::Model, pose: Mat4, height: f32) -> Self {
        let mut cut = Self::default();
        for object in model.objects.iter().filter(|o| o.visible) {
            let transform = pose * object.transform;
            let points: Vec<_> = object
                .vertices
                .iter()
                .map(|&p| transform.transform_point3(p))
                .collect();
            for face in &object.faces {
                let [a, b, c] = face.vertices.map(|i| points[i]);
                let mut crossings = [[a, b], [b, c], [c, a]].into_iter().filter_map(|[u, v]| {
                    if (u.y > height) == (v.y > height) {
                        None
                    } else {
                        Some(u.lerp(v, (height - u.y) / (v.y - u.y)))
                    }
                });
                if let (Some(a), Some(b)) = (crossings.next(), crossings.next())
                    && a.distance_squared(b) > 1e-10
                {
                    cut.seam.push([a, b]);
                }
            }
        }
        cut
    }

    pub fn add(&mut self, moving: &Collider, pose: Mat4, target: &Collider, other: Mat4) {
        let Some(hull) = moving.raw.as_convex_polyhedron() else {
            return;
        };
        let planes: Vec<_> = hull
            .faces()
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let origin = pose.transform_point3(face_points(hull, i).next().unwrap());
                (origin, pose.transform_vector3(f.normal).normalize())
            })
            .collect();
        let mut clip = |mut poly: Vec<Vec3>| {
            let face_normal = (poly[1] - poly[0])
                .cross(poly[2] - poly[0])
                .normalize_or_zero();
            for &(o, n) in &planes {
                if poly.len() < 3 {
                    return;
                }
                let prev = std::mem::take(&mut poly);
                for (&a, &b) in prev.iter().zip(prev.iter().cycle().skip(1)) {
                    let (u, v) = ((a - o).dot(n), (b - o).dot(n));
                    if u <= 0. {
                        poly.push(a);
                    }
                    if (u <= 0.) != (v <= 0.) {
                        poly.push(a.lerp(b, u / (u - v)));
                    }
                }
            }
            if poly.len() < 3 {
                return;
            }
            // Only stroke edges on both solids. Triangulation inside a flat chassis panel disappears.
            for (&a, &b) in poly.iter().zip(poly.iter().cycle().skip(1)) {
                if a.distance_squared(b) > 1e-10
                    && planes.iter().any(|&(o, n)| {
                        n.dot(face_normal).abs() < 0.99999
                            && (a - o).dot(n).abs() < 0.00005
                            && (b - o).dot(n).abs() < 0.00005
                    })
                {
                    self.seam.push([a, b]);
                }
            }
            self.tiles.push(poly);
        };
        if let Some(tri) = target.raw.as_triangle() {
            clip(
                [tri.a, tri.b, tri.c]
                    .map(|p| other.transform_point3(p))
                    .to_vec(),
            );
        } else if let Some(other_hull) = target.raw.as_convex_polyhedron() {
            for i in 0..other_hull.faces().len() {
                clip(
                    face_points(other_hull, i)
                        .map(|p| other.transform_point3(p))
                        .collect(),
                );
            }
        }
    }
}
