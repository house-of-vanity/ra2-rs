//! Vertical sections of the actual chassis mesh in workshop coordinates.
use arena_core::{Mat4, Model, Object};
use bevy::prelude::*;

const EPS: f32 = 1e-5;
// Includes the editor's deliberate gap after snapping a part to a panel.
const CONTACT_GAP: f32 = super::placement::FLOOR_CLEARANCE + EPS;

struct Triangle {
    p: [Vec3; 3],
    edges: [Vec3; 3],
    normal: Vec3,
    lo: Vec3,
    hi: Vec3,
}

fn triangles(object: &Object, pose: Mat4) -> Vec<Triangle> {
    let points: Vec<_> = object
        .positions()
        .map(|p| pose.transform_point3(p))
        .collect();
    object
        .faces
        .iter()
        .filter_map(|f| {
            let p = f.vertices.map(|i| points[i]);
            let edges = [p[1] - p[0], p[2] - p[1], p[0] - p[2]];
            let normal = edges[0].cross(edges[1]).try_normalize()?;
            Some(Triangle {
                p,
                edges,
                normal,
                lo: p[0].min(p[1]).min(p[2]),
                hi: p[0].max(p[1]).max(p[2]),
            })
        })
        .collect()
}

// Separating axes for two actual mesh triangles. Edge normals also separate
// disjoint coplanar triangles. The inequalities describe translations at contact.
pub(super) struct Contact {
    pub lo: Vec3,
    pub hi: Vec3,
    planes: Vec<(Vec3, f32, f32)>,
}

impl Contact {
    pub fn halfspaces(&self) -> impl Iterator<Item = (Vec3, f32)> + '_ {
        self.planes
            .iter()
            .flat_map(|&(n, lo, hi)| [(n, hi), (-n, -lo)])
    }
    fn new(a: &Triangle, b: &Triangle) -> Self {
        let mut planes: Vec<(Vec3, f32, f32)> = Vec::new();
        let axes = [a.normal, b.normal]
            .into_iter()
            .chain(
                a.edges
                    .iter()
                    .flat_map(|u| b.edges.iter().map(move |v| u.cross(*v))),
            )
            .chain(a.edges.map(|e| a.normal.cross(e)))
            .chain(b.edges.map(|e| b.normal.cross(e)));
        for axis in axes {
            let Some(n) = axis.try_normalize() else {
                continue;
            };
            if planes.iter().any(|(m, _, _)| m.dot(n).abs() > 1. - 1e-7) {
                continue;
            }
            let pa = a.p.map(|p| p.dot(n));
            let pb = b.p.map(|p| p.dot(n));
            let low = pa[0].min(pa[1]).min(pa[2]) - pb[0].max(pb[1]).max(pb[2]) - CONTACT_GAP;
            let high = pa[0].max(pa[1]).max(pa[2]) - pb[0].min(pb[1]).min(pb[2]) + CONTACT_GAP;
            planes.push((n, low, high));
        }
        Self {
            lo: a.lo - b.hi - CONTACT_GAP,
            hi: a.hi - b.lo + CONTACT_GAP,
            planes,
        }
    }

    pub fn span(&self, xz: Vec2) -> Option<(f32, f32)> {
        if xz.cmplt(self.lo.xz()).any() || xz.cmpgt(self.hi.xz()).any() {
            return None;
        }
        let (mut lo, mut hi) = (self.lo.y, self.hi.y);
        for &(axis, min, max) in &self.planes {
            let d = axis.xz().dot(xz);
            if axis.y.abs() < 1e-7 {
                if d < min || d > max {
                    return None;
                }
            } else {
                let a = (min - d) / axis.y;
                let b = (max - d) / axis.y;
                lo = lo.max(a.min(b));
                hi = hi.min(a.max(b));
                if lo > hi {
                    return None;
                }
            }
        }
        Some((lo, hi))
    }
}

pub(super) struct Surface(Vec<Triangle>);

impl Surface {
    pub fn panel(object: &Object) -> Self {
        Self(triangles(object, Mat4::IDENTITY))
    }

    pub fn model(model: &Model, pose: Mat4) -> Self {
        Self(
            model
                .objects
                .iter()
                .filter(|o| o.visible)
                .flat_map(|o| triangles(o, pose))
                .collect(),
        )
    }

    pub fn contacts<'a>(&'a self, part: &'a Self) -> impl Iterator<Item = Contact> + 'a {
        self.0
            .iter()
            .flat_map(move |a| part.0.iter().map(move |b| Contact::new(a, b)))
    }

    pub fn touches(&self, part: &Self) -> bool {
        self.0.iter().any(|a| {
            part.0.iter().any(|b| {
                (a.lo - CONTACT_GAP).cmple(b.hi).all()
                    && (a.hi + CONTACT_GAP).cmpge(b.lo).all()
                    && Contact::new(a, b)
                        .span(Vec2::ZERO)
                        .is_some_and(|(lo, hi)| lo <= 0. && hi >= 0.)
            })
        })
    }
}

pub(super) struct Center {
    pub point: Vec3,
}

impl Center {
    pub fn from_model(model: &Model, pose: Mat4) -> Option<Self> {
        let (lo, hi) = visible_bounds(model)?;
        Some(Self {
            point: pose.transform_point3((lo + hi) * 0.5),
        })
    }

    /// Convert a shell interval to allowable vertical translations of this part.
    fn offsets(&self, lo: f32, hi: f32) -> (f32, f32) {
        (lo - self.point.y - EPS, hi - self.point.y + EPS)
    }
}

pub(super) fn visible_bounds(model: &Model) -> Option<(Vec3, Vec3)> {
    let mut vertices = model
        .objects
        .iter()
        .filter(|o| o.visible)
        .flat_map(Object::positions);
    let first = vertices.next()?;
    let (mut lo, mut hi) = (first, first);
    for p in vertices {
        lo = lo.min(p);
        hi = hi.max(p);
    }
    Some((lo, hi))
}

struct Face {
    bounds: Rect,
    origin: Vec3,
    barycentric: Mat2,
    rise: Vec2,
}

pub(super) struct Interior(Vec<Face>);

impl Interior {
    pub fn new(shell: &Object) -> Self {
        let points: Vec<_> = shell.positions().collect();
        let faces = shell
            .faces
            .iter()
            .filter_map(|f| {
                let [a, b, c] = f.vertices.map(|i| points[i]);
                let basis = Mat2::from_cols((b - a).xz(), (c - a).xz());
                if basis.determinant().abs() < 1e-10 {
                    return None;
                }
                Some(Face {
                    bounds: Rect::from_corners(
                        a.xz().min(b.xz()).min(c.xz()),
                        a.xz().max(b.xz()).max(c.xz()),
                    ),
                    origin: a,
                    barycentric: basis.inverse(),
                    rise: Vec2::new(b.y - a.y, c.y - a.y),
                })
            })
            .collect();
        Self(faces)
    }

    pub fn intervals(
        &self,
        center: &Center,
        translation: Vec2,
        heights: &mut Vec<f32>,
        mut visit: impl FnMut(f32, f32),
    ) {
        let p = center.point.xz() + translation;
        heights.clear();
        for f in &self.0 {
            if !f.bounds.contains(p) {
                continue;
            }
            let uv = f.barycentric * (p - f.origin.xz());
            if uv.min_element() >= -1e-6 && uv.x + uv.y <= 1. + 1e-6 {
                heights.push(f.origin.y + f.rise.dot(uv));
            }
        }
        heights.sort_unstable_by(f32::total_cmp);
        heights.dedup_by(|a, b| (*a - *b).abs() <= EPS);
        for interval in heights.chunks_exact(2) {
            let (lo, hi) = center.offsets(interval[0], interval[1]);
            visit(lo, hi);
        }
    }

    pub fn contains(&self, center: &Center) -> bool {
        let mut inside = false;
        self.intervals(center, Vec2::ZERO, &mut Vec::new(), |lo, hi| {
            inside |= lo <= 0. && hi >= 0.
        });
        inside
    }
}
