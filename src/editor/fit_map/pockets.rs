//! Continuous configuration space of the translated mount for one orientation.
//! Each floor triangle starts as a prism. Subtracting the convex obstacles
//! leaves convex pockets, including slivers between grid points or height slices.
use super::geometry::Volume;
use bevy::prelude::*;

const EPS: f32 = 2e-7;

pub(super) struct Space {
    pub floor: Vec<[Vec2; 3]>,
    pub volumes: Vec<Volume>,
    pub bottom: f32,
    pub top: f32,
}

#[derive(Clone)]
pub(super) struct Cell {
    faces: Vec<Vec<Vec3>>,
    lo: Vec3,
    hi: Vec3,
}

impl Cell {
    fn new(faces: Vec<Vec<Vec3>>) -> Self {
        let (lo, hi) = faces.iter().flatten().fold(
            (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
            |(a, b), &p| (a.min(p), b.max(p)),
        );
        Self { faces, lo, hi }
    }

    fn prism(tri: [Vec2; 3], bottom: f32, top: f32) -> Self {
        let ring = |y| tri.map(|p| Vec3::new(p.x, y, p.y));
        let (a, b) = (ring(bottom), ring(top));
        let mut faces = vec![a.to_vec(), b.to_vec()];
        for i in 0..3 {
            let j = (i + 1) % 3;
            faces.push(vec![a[i], a[j], b[j], b[i]]);
        }
        Self::new(faces)
    }

    pub(super) fn vertices(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.faces.iter().flatten().copied()
    }

    fn extent(&self, n: Vec3) -> (f32, f32) {
        self.vertices()
            .map(|p| p.dot(n))
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), p| {
                (a.min(p), b.max(p))
            })
    }

    /// Partition both halves in one pass so they share the very same cap.
    fn split(self, n: Vec3, d: f32) -> (Option<Self>, Option<Self>) {
        let (lo, hi) = self.extent(n);
        if hi <= d {
            return (Some(self), None);
        }
        if lo >= d {
            return (None, Some(self));
        }
        let mut below = Vec::new();
        let mut above = Vec::new();
        let mut cap = Vec::new();
        for face in self.faces {
            let mut a = *face.last().unwrap();
            let mut da = n.dot(a) - d;
            let (mut left, mut right) = (Vec::new(), Vec::new());
            for b in face {
                let db = n.dot(b) - d;
                if da * db < 0. {
                    let p = a.lerp(b, da / (da - db));
                    left.push(p);
                    right.push(p);
                    cap.push(p);
                }
                if db <= 0. {
                    left.push(b);
                }
                if db >= 0. {
                    right.push(b);
                }
                if db == 0. {
                    cap.push(b);
                }
                a = b;
                da = db;
            }
            if left.len() >= 3 {
                below.push(left)
            }
            if right.len() >= 3 {
                above.push(right)
            }
        }
        let mut unique = Vec::<Vec3>::new();
        for p in cap {
            if !unique.iter().any(|q| q.distance_squared(p) < EPS * EPS) {
                unique.push(p)
            }
        }
        if unique.len() >= 3 {
            let center = unique.iter().sum::<Vec3>() / unique.len() as f32;
            let u = n.any_orthonormal_vector();
            let v = n.cross(u);
            unique.sort_by_cached_key(|&p| {
                let delta = p - center;
                bevy::math::FloatOrd(delta.dot(v).atan2(delta.dot(u)))
            });
            below.push(unique.clone());
            above.push(unique);
        }
        let cell = |faces: Vec<Vec<Vec3>>| (!faces.is_empty()).then(|| Self::new(faces));
        (cell(below), cell(above))
    }

    fn subtract(self, v: &Volume, margin: f32, free: &mut Vec<Cell>) {
        if self.hi.cmplt(v.low).any()
            || self.lo.cmpgt(v.high).any()
            || v.planes
                .iter()
                .any(|&(n, d)| self.extent(n).0 >= d - margin)
        {
            free.push(self);
            return;
        }
        let mut inside = self;
        for &(n, d) in &v.planes {
            let (next, outside) = inside.split(n, d - margin);
            free.extend(outside);
            let Some(next) = next else { return };
            inside = next;
        }
    }

    pub fn center(&self) -> Vec3 {
        let count: usize = self.faces.iter().map(Vec::len).sum();
        self.vertices().sum::<Vec3>() / count as f32
    }

    /// A low resting point, the interior and a representative of the current
    /// height slice. Bias off obstacle boundaries without consuming thin gaps.
    pub fn samples(&self, height: f32, floor: f32) -> Vec<Vec3> {
        let center = self.center();
        let mut result = Vec::new();
        for y in [floor.clamp(self.lo.y, self.hi.y), height] {
            if y < self.lo.y || y > self.hi.y {
                continue;
            }
            let mut sum = Vec3::ZERO;
            let mut count = 0;
            for face in &self.faces {
                let mut a = *face.last().unwrap();
                for &b in face {
                    if (a.y < y) != (b.y < y) {
                        sum += a.lerp(b, (y - a.y) / (b.y - a.y));
                        count += 1;
                    } else if b.y == y {
                        sum += b;
                        count += 1;
                    }
                    a = b;
                }
            }
            if count > 0 {
                result.push((sum / count as f32).lerp(center, 0.003));
            }
        }
        result.push(center);
        result
    }

    pub fn overlaps(&self, lo: Vec3, hi: Vec3) -> bool {
        !self.hi.cmplt(lo).any() && !self.lo.cmpgt(hi).any()
    }

    pub fn intersection(&self, planes: impl Iterator<Item = (Vec3, f32)>) -> Option<Cell> {
        let mut result = self.clone();
        for (n, d) in planes {
            result = result.split(n, d).0?;
        }
        Some(result)
    }
}

impl Space {
    pub fn pockets(&self, margin: f32, first_only: bool) -> Vec<Cell> {
        let mut result = Vec::new();
        if self.bottom > self.top {
            return result;
        }
        for &tri in &self.floor {
            let mut cells = vec![Cell::prism(tri, self.bottom, self.top)];
            let mut next = Vec::new();
            for v in &self.volumes {
                for c in cells.drain(..) {
                    c.subtract(v, margin, &mut next);
                }
                std::mem::swap(&mut cells, &mut next);
                if cells.is_empty() {
                    break;
                }
            }
            result.extend(cells);
            if first_only && !result.is_empty() {
                break;
            }
        }
        result
    }
}
