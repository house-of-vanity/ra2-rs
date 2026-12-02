//! Configuration space for a translating assembly. Each convex obstacle minus a
//! convex moving proxy describes the mount positions where that pair overlaps.
use super::super::interior::{Center, Contact, Interior};
use super::super::placement::FIT_TOLERANCE;
use bevy::prelude::*;
use bevy_rapier3d::parry::shape::ConvexPolyhedron;

pub(super) struct Volume {
    pub(super) planes: Vec<(Vec3, f32)>,
    pub(super) low: Vec3,
    pub(super) high: Vec3,
    tolerance: f32,
}

fn bounds(points: &[Vec3]) -> (Vec3, Vec3) {
    points.iter().fold(
        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
        |(lo, hi), &p| (lo.min(p), hi.max(p)),
    )
}

/// Support intervals along the native face normals and edge cross products
/// avoid reconstructing fragile hulls from nearly coincident mounting boxes.
pub(super) struct Proxy {
    points: Vec<Vec3>,
    faces: Vec<Vec3>,
    edges: Vec<Vec3>,
}

fn add_axis(axes: &mut Vec<Vec3>, direction: Vec3) {
    if direction.length_squared() < 1e-12 {
        return;
    }
    let n = direction.normalize();
    if !axes.iter().any(|a| a.dot(n).abs() > 1. - 2e-7) {
        axes.push(n);
    }
}

impl Proxy {
    pub fn bounds(&self) -> (Vec3, Vec3) {
        bounds(&self.points)
    }

    pub fn collider(&self) -> Option<bevy_rapier3d::prelude::Collider> {
        bevy_rapier3d::prelude::Collider::convex_hull(&self.points)
    }

    /// A board's occupied envelope, oriented with the part. Keep a numerical
    /// thickness for custom assets authored as a single sheet.
    pub fn enclosure(model: &arena_core::Model, pose: Mat4) -> Option<Self> {
        let (lo, hi) = super::super::interior::visible_bounds(model)?;
        let mid = (lo + hi) * 0.5;
        let half = ((hi - lo) * 0.5).max(Vec3::splat(0.00005));
        let points = [-1., 1.]
            .into_iter()
            .flat_map(|x| {
                [-1., 1.].into_iter().flat_map(move |y| {
                    [-1., 1.]
                        .into_iter()
                        .map(move |z| pose.transform_point3(mid + half * Vec3::new(x, y, z)))
                })
            })
            .collect();
        let edges: Vec<_> = [Vec3::X, Vec3::Y, Vec3::Z]
            .map(|v| pose.transform_vector3(v))
            .into();
        let faces = vec![
            edges[0].cross(edges[1]),
            edges[1].cross(edges[2]),
            edges[2].cross(edges[0]),
        ];
        Some(Self {
            points,
            edges,
            faces,
        })
    }
    pub fn from_hull(hull: &ConvexPolyhedron, pose: Mat4) -> Self {
        // Placement queries use Rapier isometries, even for imported sockets.
        let (_, rotation, translation) = pose.to_scale_rotation_translation();
        let points = hull
            .points()
            .iter()
            .map(|&v| rotation * v + translation)
            .collect();
        let mut faces = Vec::new();
        let mut edges = Vec::new();
        for f in hull.faces() {
            add_axis(&mut faces, rotation * f.normal);
        }
        for e in hull.edges() {
            add_axis(&mut edges, rotation * e.dir);
        }
        Self {
            points,
            faces,
            edges,
        }
    }

    pub fn triangle([a, b, c]: [Vec3; 3]) -> Self {
        let mut faces = Vec::new();
        let mut edges = Vec::new();
        add_axis(&mut faces, (b - a).cross(c - a));
        for edge in [b - a, c - b, a - c] {
            add_axis(&mut edges, edge);
        }
        Self {
            points: vec![a, b, c],
            faces,
            edges,
        }
    }

    fn interval(&self, n: Vec3) -> (f32, f32) {
        self.points
            .iter()
            .map(|p| p.dot(n))
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| {
                (lo.min(p), hi.max(p))
            })
    }
}

impl Volume {
    pub fn between(obstacle: &Proxy, part: &Proxy) -> Self {
        Self::with_tolerance(obstacle, part, FIT_TOLERANCE)
    }

    pub fn panel_cut(panel: &Proxy, board: &Proxy) -> Self {
        Self::with_tolerance(panel, board, 0.00001)
    }

    fn with_tolerance(obstacle: &Proxy, part: &Proxy, tolerance: f32) -> Self {
        let (a, b) = bounds(&obstacle.points);
        let (c, d) = bounds(&part.points);
        let mut axes = vec![Vec3::X, Vec3::Y, Vec3::Z];
        for &face in obstacle.faces.iter().chain(&part.faces) {
            add_axis(&mut axes, face);
        }
        // Omitting edge pairs on intricate modded proxies can only enlarge the
        // blocked region. Stock workshop pieces fit comfortably in this budget.
        if obstacle.edges.len().saturating_mul(part.edges.len()) <= 4096 {
            for e in &obstacle.edges {
                for f in &part.edges {
                    add_axis(&mut axes, e.cross(*f));
                }
            }
        }
        let mut planes = Vec::with_capacity(2 * axes.len());
        for n in axes {
            let (lo, hi) = obstacle.interval(n);
            let (left, right) = part.interval(n);
            planes.push((n, hi - left - tolerance));
            planes.push((-n, right - lo - tolerance));
        }
        Self {
            planes,
            low: a - d,
            high: b - c,
            tolerance,
        }
    }

    fn section(&self, height: f32, area: Rect, poly: &mut Vec<Vec2>, scratch: &mut Vec<Vec2>) {
        poly.clear();
        if height <= self.low.y + self.tolerance || height >= self.high.y - self.tolerance {
            return;
        }
        let r = area.intersect(Rect::from_corners(self.low.xz(), self.high.xz()));
        if r.is_empty() {
            return;
        }
        poly.extend([
            r.min,
            Vec2::new(r.max.x, r.min.y),
            r.max,
            Vec2::new(r.min.x, r.max.y),
        ]);
        for &(normal, limit) in &self.planes {
            let n = normal.xz();
            let offset = limit - normal.y * height;
            scratch.clear();
            let mut a = *poly.last().unwrap();
            let mut da = n.dot(a) - offset;
            for &b in poly.iter() {
                let db = n.dot(b) - offset;
                if (da < 0.) != (db < 0.) {
                    scratch.push(a.lerp(b, da / (da - db)));
                }
                if db < 0. {
                    scratch.push(b);
                }
                a = b;
                da = db;
            }
            std::mem::swap(poly, scratch);
            if poly.len() < 3 {
                poly.clear();
                return;
            }
        }
    }
}

// At workshop scale a texel spans a few millimetres. The material filters
// this map in world space, independently of camera rotation and resolution.
pub(super) const N: usize = 320;
pub(super) struct Map {
    pub area: Rect,
    pub volumes: Vec<Volume>,
    pub heights: std::ops::RangeInclusive<f32>,
    footprint: Vec<u8>,
    support_columns: Vec<Columns>,
}

// Packed vertical intervals per texel, reused when the player changes height.
struct Columns {
    offsets: Vec<usize>,
    ranges: Vec<(f32, f32)>,
}

impl Columns {
    fn at(&self, index: usize) -> &[(f32, f32)] {
        &self.ranges[self.offsets[index]..self.offsets[index + 1]]
    }
}

impl Map {
    pub fn constrain_placement(
        &mut self,
        shell: &Interior,
        center: &Center,
        contacts: impl Iterator<Item = Contact>,
    ) {
        // Most internal positions pass on the centre alone. Index the remaining
        // narrow surface intervals spatially and compute them once per orientation.
        const TILE: usize = 16;
        const SIDE: usize = N.div_ceil(TILE);
        let mut tiles = vec![Vec::new(); SIDE * SIDE];
        let mut volumes = Vec::new();
        let lower = *self.heights.start();
        let upper = *self.heights.end();
        let tile = |p: Vec2| {
            ((p - self.area.min) / self.area.size() * (N as f32 / TILE as f32))
                .clamp(Vec2::ZERO, Vec2::splat((SIDE - 1) as f32))
                .as_uvec2()
        };
        for v in contacts {
            let rect = self
                .area
                .intersect(Rect::from_corners(v.lo.xz(), v.hi.xz()));
            if rect.is_empty() || v.hi.y < lower || v.lo.y > upper {
                continue;
            }
            let a = tile(rect.min);
            let b = tile(rect.max);
            for z in a.y..=b.y {
                for x in a.x..=b.x {
                    tiles[z as usize * SIDE + x as usize].push(volumes.len());
                }
            }
            volumes.push(v);
        }
        let mut columns = Columns {
            offsets: Vec::with_capacity(N * N + 1),
            ranges: Vec::new(),
        };
        let mut crossings = Vec::new();
        let mut ranges: Vec<(f32, f32)> = Vec::new();
        for (i, &flag) in self.footprint.iter().enumerate() {
            columns.offsets.push(columns.ranges.len());
            if flag == 0 {
                continue;
            }
            let p = self.area.min
                + self.area.size() * (Vec2::new((i % N) as f32, (i / N) as f32) + 0.5) / N as f32;
            ranges.clear();
            shell.intervals(center, p, &mut crossings, |lo, hi| ranges.push((lo, hi)));
            if !ranges.iter().any(|&(a, b)| a <= lower && b >= upper) {
                for &index in &tiles[i / N / TILE * SIDE + i % N / TILE] {
                    let v = &volumes[index];
                    if ranges
                        .iter()
                        .any(|&(a, b)| a <= v.lo.y.max(lower) && b >= v.hi.y.min(upper))
                    {
                        continue;
                    }
                    if let Some((lo, hi)) = v.span(p) {
                        let (mut lo, mut hi) = (lo.max(lower), hi.min(upper));
                        if lo > hi {
                            continue;
                        }
                        ranges.retain(|&(a, b)| {
                            if b < lo || a > hi {
                                return true;
                            }
                            lo = lo.min(a);
                            hi = hi.max(b);
                            false
                        });
                        ranges.push((lo, hi));
                    }
                }
            }
            columns.ranges.extend_from_slice(&ranges);
        }
        columns.offsets.push(columns.ranges.len());
        self.support_columns.push(columns);
    }

    pub fn new(
        floor: &[[Vec2; 3]],
        volumes: Vec<Volume>,
        heights: std::ops::RangeInclusive<f32>,
    ) -> Self {
        let (lo, hi) = floor.iter().flatten().fold(
            (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY)),
            |(a, b), &p| (a.min(p), b.max(p)),
        );
        let pad = (hi - lo) / (N as f32 - 2.);
        let area = Rect::from_corners(lo - pad, hi + pad);
        let mut footprint = vec![0; N * N];
        for tri in floor {
            raster(&mut footprint, tri, area, 1);
        }
        Self {
            area,
            volumes,
            heights,
            footprint,
            support_columns: Vec::new(),
        }
    }

    pub fn mask(&self, height: f32) -> Vec<u8> {
        let mut mask = self.footprint.clone();
        if !self.heights.contains(&height) {
            for v in &mut mask {
                *v *= 2;
            }
            return mask;
        }
        for columns in &self.support_columns {
            for (i, v) in mask.iter_mut().enumerate() {
                if *v == 1
                    && !columns
                        .at(i)
                        .iter()
                        .any(|&(lo, hi)| (lo..=hi).contains(&height))
                {
                    *v = 2;
                }
            }
        }
        let (mut poly, mut scratch) = (Vec::new(), Vec::new());
        for volume in &self.volumes {
            volume.section(height, self.area, &mut poly, &mut scratch);
            if poly.len() >= 3 {
                raster(&mut mask, &poly, self.area, 2);
            }
        }
        mask
    }

    pub fn paint(mask: &[u8], rgba: &mut [u8]) {
        for (&zone, pixel) in mask.iter().zip(rgba.chunks_exact_mut(4)) {
            // Keep the tint uniform across filtered edges; only coverage changes.
            pixel.copy_from_slice(&[80, 216, 139, if zone == 1 { 132 } else { 0 }]);
        }
    }
}

/// Convex scan conversion. Chassis triangles form the domain, including cut-ins;
/// overlapping forbidden sections overwrite the same flag, without accumulating tint.
fn raster(mask: &mut [u8], poly: &[Vec2], area: Rect, value: u8) {
    let scale = Vec2::splat(N as f32) / area.size();
    let vertices: Vec<_> = poly.iter().map(|&p| (p - area.min) * scale).collect();
    let row = |v: f32| (v - 0.5).ceil().clamp(0., N as f32) as usize;
    let lo = vertices.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
    let hi = vertices
        .iter()
        .map(|p| p.y)
        .fold(f32::NEG_INFINITY, f32::max);
    for y in row(lo)..row(hi) {
        let at = y as f32 + 0.5;
        let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
        for (&a, &b) in vertices.iter().zip(vertices.iter().cycle().skip(1)) {
            if (a.y > at) != (b.y > at) {
                let x = a.x + (b.x - a.x) * (at - a.y) / (b.y - a.y);
                left = left.min(x);
                right = right.max(x);
            }
        }
        if left < right {
            let span = &mut mask[y * N + row(left)..y * N + row(right)];
            if value == 1 {
                span.fill(1);
            } else {
                for p in span {
                    if *p != 0 {
                        *p = 2;
                    }
                }
            }
        }
    }
}
