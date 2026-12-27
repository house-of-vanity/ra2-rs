use crate::battle::{ai_obstacles::clip_height, ai_tactics::Rect};
use bevy::prelude::*;
use std::{cmp::Reverse, collections::BinaryHeap, f32::consts::PI};

const CELL: f32 = 0.5;
const MAX_SIDE: f32 = 128.0;
const FLOOR: f32 = 0.65;
const SLOPE: f32 = 0.64;
const CURB: f32 = 0.08;
const HEADROOM: f32 = 0.6;
const ROOMY: f32 = 2.25;
const SIDES: [(isize, isize); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
const AROUND: [(isize, isize); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (1, -1),
    (-1, 1),
    (-1, -1),
];

struct Spot {
    cell: usize,
    y: f32,
    wall: f32,
    drop: f32,
}
impl Spot {
    fn room(&self) -> f32 {
        self.wall.min(self.drop)
    }
}

pub(super) struct Floors {
    origin: Vec2,
    cell: f32,
    width: usize,
    depth: usize,
    first: Vec<usize>,
    spots: Vec<Spot>,
}

impl Floors {
    pub(super) fn new(triangles: &[[Vec3; 3]]) -> Option<Self> {
        let (mut min, mut max) = (Vec2::INFINITY, Vec2::NEG_INFINITY);
        for p in triangles.iter().flatten().filter(|p| p.is_finite()) {
            min = min.min(p.xz());
            max = max.max(p.xz());
        }
        let size = max - min;
        if !size.is_finite() || size.min_element() <= 0.0 {
            return None;
        }
        let cell = CELL.max(size.max_element() / MAX_SIDE);
        let mut floors = Self {
            origin: min + cell * 0.5,
            cell,
            width: (size.x / cell).ceil() as usize,
            depth: (size.y / cell).ceil() as usize,
            first: vec![0],
            spots: vec![],
        };
        let (level, steep): (Vec<_>, Vec<_>) = triangles
            .iter()
            .filter(|t| t.iter().all(|p| p.is_finite()))
            .partition(|t| {
                let normal = (t[1] - t[0]).cross(t[2] - t[0]);
                normal.y.abs() >= FLOOR * normal.length()
            });
        floors.lay(&level);
        floors.measure_faces(&steep);
        floors.measure_drops();
        Some(floors)
    }

    fn centre(&self, cell: usize) -> Vec2 {
        self.origin + Vec2::new((cell % self.width) as f32, (cell / self.width) as f32) * self.cell
    }
    fn beside(&self, cell: usize, (dx, dz): (isize, isize)) -> Option<usize> {
        let x = (cell % self.width).checked_add_signed(dx)?;
        let z = (cell / self.width).checked_add_signed(dz)?;
        (x < self.width && z < self.depth).then_some(z * self.width + x)
    }
    fn cells(&self, min: Vec2, max: Vec2, range: f32) -> impl Iterator<Item = usize> + use<> {
        let last = Vec2::new(self.width as f32 - 1.0, self.depth as f32 - 1.0);
        let low = ((min - range - self.origin) / self.cell)
            .ceil()
            .max(Vec2::ZERO);
        let high = ((max + range - self.origin) / self.cell).floor().min(last);
        let width = self.width;
        let columns = if low.cmple(high).all() {
            low.x as usize..high.x as usize + 1
        } else {
            0..0
        };
        (low.y.max(0.0) as usize..(high.y + 1.0).max(0.0) as usize)
            .flat_map(move |z| columns.clone().map(move |x| z * width + x))
    }
    fn over(&self, cell: usize) -> std::ops::Range<usize> {
        self.first[cell]..self.first[cell + 1]
    }
    fn joined(&self, y: f32, cell: usize, distance: f32) -> Option<usize> {
        self.over(cell)
            .map(|spot| (spot, (self.spots[spot].y - y).abs()))
            .filter(|(_, rise)| *rise <= SLOPE * distance)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(spot, _)| spot)
    }

    fn lay(&mut self, level: &[&[Vec3; 3]]) {
        let mut heights = vec![Vec::<f32>::new(); self.width * self.depth];
        for t in level {
            let [a, b, c] = t.map(|p| p.xz());
            let area = (b - a).perp_dot(c - a);
            if area.abs() < 1e-6 {
                continue;
            }
            for cell in self.cells(a.min(b).min(c), a.max(b).max(c), 0.0) {
                let p = self.centre(cell) - a;
                let u = p.perp_dot(c - a) / area;
                let v = (b - a).perp_dot(p) / area;
                if u >= -0.001 && v >= -0.001 && u + v <= 1.001 {
                    heights[cell].push(t[0].y + u * (t[1].y - t[0].y) + v * (t[2].y - t[0].y));
                }
            }
        }
        for (cell, heights) in heights.iter_mut().enumerate() {
            heights.sort_by(|a, b| b.total_cmp(a));
            let mut above = f32::INFINITY;
            for &y in heights.iter() {
                if above - y >= HEADROOM {
                    self.spots.push(Spot {
                        cell,
                        y,
                        wall: ROOMY,
                        drop: ROOMY,
                    });
                }
                above = y;
            }
            self.first.push(self.spots.len());
        }
    }

    fn measure_faces(&mut self, steep: &[&[Vec3; 3]]) {
        for t in steep {
            let [a, b, c] = **t;
            let (low, high) = (a.min(b).min(c), a.max(b).max(c));
            for cell in self.cells(low.xz(), high.xz(), ROOMY) {
                let centre = self.centre(cell);
                for spot in self.over(cell) {
                    let y = self.spots[spot].y;
                    if high.y > y + CURB && low.y < y + HEADROOM {
                        let face = clip_height(t.as_slice(), y + CURB, true);
                        let face = clip_height(&face, y + HEADROOM, false);
                        if let Some(near) = nearest(centre, &face) {
                            let wall = &mut self.spots[spot].wall;
                            *wall = wall.min(centre.distance(near));
                        }
                    } else if (high.y - y).abs() <= CURB && low.y < y - CURB {
                        let face = clip_height(t.as_slice(), y - CURB, false);
                        let across = (b - a).cross(c - a).xz().normalize_or_zero();
                        if let Some(near) = nearest(centre, &face)
                            && !self.goes_on(y, centre, near, across)
                        {
                            let drop = &mut self.spots[spot].drop;
                            *drop = drop.min(centre.distance(near));
                        }
                    }
                }
            }
        }
    }
    fn goes_on(&self, y: f32, centre: Vec2, face: Vec2, across: Vec2) -> bool {
        [across, -across].into_iter().all(|side| {
            let beyond = face + side * self.cell * 0.5;
            let rise = SLOPE * centre.distance(beyond).max(self.cell);
            self.cells(beyond, beyond, self.cell * 0.75).all(|cell| {
                self.over(cell)
                    .any(|spot| (y - 0.02..y + rise).contains(&self.spots[spot].y))
            })
        })
    }

    fn measure_drops(&mut self) {
        for spot in 0..self.spots.len() {
            let (cell, y) = (self.spots[spot].cell, self.spots[spot].y);
            for side in SIDES {
                if !self.ends(spot, side) {
                    continue;
                }
                let edge =
                    self.centre(cell) + Vec2::new(side.0 as f32, side.1 as f32) * self.cell * 0.5;
                for near in self.cells(edge, edge, ROOMY) {
                    let distance = self.centre(near).distance(edge);
                    if let Some(near) = self.joined(y, near, distance.max(self.cell)) {
                        let near = &mut self.spots[near];
                        near.drop = near.drop.min(distance);
                    }
                }
            }
        }
    }
    fn ends(&self, spot: usize, side: (isize, isize)) -> bool {
        let spot = &self.spots[spot];
        let Some(next) = self.beside(spot.cell, side) else {
            return spot.wall > self.cell;
        };
        self.joined(spot.y, next, self.cell).is_none()
            && (spot.wall > self.cell || self.over(next).any(|s| self.spots[s].y < spot.y))
    }

    fn locate(&self, position: Vec3) -> Option<usize> {
        let point = position.xz();
        self.cells(point, point, self.cell * 2.0)
            .flat_map(|cell| self.over(cell))
            .map(|spot| {
                let at = &self.spots[spot];
                let off = self.centre(at.cell).distance(point) + (at.y - position.y).abs() * 2.0;
                (spot, off)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|(_, off)| *off < 2.5)
            .map(|(spot, _)| spot)
    }

    fn open(&self, a: usize, b: usize) -> bool {
        let (a, b) = (&self.spots[a], &self.spots[b]);
        a.room() + b.room() > self.centre(a.cell).distance(self.centre(b.cell))
    }

    fn line(&self, from: Vec2, to: Vec2) -> impl Iterator<Item = (Vec2, Option<usize>)> {
        let steps = (from.distance(to) / (self.cell * 0.5)).ceil().max(1.0);
        (1..=steps as usize).map(move |step| {
            let point = from.lerp(to, step as f32 / steps);
            let grid = ((point - self.origin) / self.cell).round();
            let within = grid.cmpge(Vec2::ZERO).all()
                && grid.x < self.width as f32
                && grid.y < self.depth as f32;
            let cell = within.then(|| grid.y as usize * self.width + grid.x as usize);
            (point, cell)
        })
    }
    fn enter(&self, spot: usize, cell: usize) -> Option<usize> {
        let from = &self.spots[spot];
        if from.cell == cell {
            return Some(spot);
        }
        self.joined(
            from.y,
            cell,
            self.centre(cell).distance(self.centre(from.cell)),
        )
    }

    fn within(&self, spot: usize, radius: f32, areas: &[Rect]) -> bool {
        let at = self.centre(self.spots[spot].cell);
        areas.iter().any(|area| {
            at.cmpge(Vec2::from(area.min) - radius).all()
                && at.cmple(Vec2::from(area.max) + radius).all()
        })
    }

    fn straight(&self, from: usize, to: usize, radius: f32, avoid: &[Rect]) -> bool {
        let start = self.centre(self.spots[from].cell);
        let end = self.centre(self.spots[to].cell);
        let tight = self.spots[to].room() < radius;
        let mut at = from;
        for (point, cell) in self.line(start, end) {
            let Some(next) = cell.and_then(|cell| self.enter(at, cell)) else {
                return false;
            };
            if next == at {
                continue;
            }
            let room = self.spots[next].room();
            let cramped = room < radius && room <= self.spots[at].room();
            let arriving = tight && point.distance(end) < radius;
            if cramped && !arriving || !self.open(at, next) || self.within(next, radius, avoid) {
                return false;
            }
            at = next;
        }
        at == to
    }

    fn drop_at(&self, spot: usize, point: Vec2) -> f32 {
        let here = &self.spots[spot];
        let off = (point - self.centre(here.cell)) / self.cell;
        let beside = |side: (isize, isize)| {
            let next = self.beside(here.cell, side);
            let next = next.and_then(|cell| self.joined(here.y, cell, self.cell));
            next.map_or(here.drop - self.cell, |next| self.spots[next].drop)
        };
        let x = beside((off.x.signum() as isize, 0)) - here.drop;
        let z = beside((0, off.y.signum() as isize)) - here.drop;
        here.drop + x * off.x.abs() + z * off.y.abs()
    }

    pub(super) fn carries(&self, from: Vec3, to: Vec2, margin: f32) -> bool {
        let Some(mut at) = self.locate(from) else {
            return true;
        };
        let start = self.drop_at(at, from.xz());
        for (point, cell) in self.line(from.xz(), to) {
            let next = cell.and_then(|cell| self.enter(at, cell));
            let Some(next) = next else {
                let here = &self.spots[at];
                return here.drop >= here.wall;
            };
            let drop = self.drop_at(next, point);
            let gone = point.distance(from.xz());
            let along = start - drop < 0.2 * gone && drop > margin * 0.5;
            let away = drop - start > 0.1 * gone;
            if drop < margin && !along && !away {
                return false;
            }
            at = next;
        }
        true
    }

    pub(super) fn climbs(&self, from: Vec3, to: Vec2) -> bool {
        let Some(mut spot) = self.locate(from) else {
            return false;
        };
        let floor = self.spots[spot].y;
        for (_, cell) in self.line(from.xz(), to) {
            let Some(next) = cell.and_then(|cell| self.enter(spot, cell)) else {
                break;
            };
            if self.spots[next].y > floor + CURB {
                return true;
            }
            spot = next;
        }
        false
    }

    pub(super) fn steps_down(&self, from: Vec3, to: Vec2) -> bool {
        if self.carries(from, to, super::BRINK) || !self.carries(from, to, 0.) {
            return false;
        }
        let Some(start) = self.locate(from) else {
            return false;
        };
        let end = self
            .line(from.xz(), to)
            .try_fold(start, |at, (_, cell)| self.enter(at, cell?));
        end.is_some_and(|end| {
            let descent = self.spots[start].y - self.spots[end].y;
            (CURB..=self.cell * SLOPE).contains(&descent)
        })
    }

    pub(super) fn brink(&self, at: Vec3, margin: f32) -> bool {
        self.locate(at)
            .is_some_and(|spot| self.drop_at(spot, at.xz()) < margin)
    }

    pub(super) fn clear_way(&self, from: Vec3, wanted: Vec2, ahead: f32, radius: f32) -> Vec2 {
        if wanted == Vec2::ZERO {
            return wanted;
        }
        for margin in [radius, super::BRINK] {
            for step in 0..=12 {
                for side in [1.0, -1.0] {
                    let aside = Vec2::from_angle(side * step as f32 * PI / 12.0);
                    let way = aside.rotate(wanted);
                    if self.carries(from, from.xz() + way * ahead, margin) {
                        return way;
                    }
                }
            }
        }
        Vec2::ZERO
    }

    pub(super) fn detour(&self, from: Vec3, to: Vec3, radius: f32, avoid: &[Rect]) -> Option<Vec2> {
        if !from.is_finite() || !to.is_finite() {
            return None;
        }
        let (start, goal) = (self.locate(from)?, self.locate(to)?);
        let close = from.xz().distance(to.xz()) < 2.0 * radius && (from.y - to.y).abs() < HEADROOM;
        if (close && self.straight(start, goal, 0., &[]))
            || self.straight(start, goal, radius, avoid)
        {
            return None;
        }
        self.first(&self.path(start, goal, radius, avoid)?, radius, avoid)
    }

    pub(super) fn refuge(&self, from: Vec3, radius: f32, avoid: &[Rect]) -> Option<Vec2> {
        let start = self.locate(from.is_finite().then_some(from)?)?;
        let safe = |spot| !self.within(spot, 1.0, avoid) && self.spots[spot].room() >= radius;
        self.first(
            &self.search(start, radius, avoid, |_| 0.0, safe)?,
            radius,
            avoid,
        )
    }

    fn first(&self, path: &[usize], radius: f32, avoid: &[Rect]) -> Option<Vec2> {
        let next = (1..path.len())
            .rev()
            .find(|&i| self.straight(path[0], path[i], radius, avoid))
            .unwrap_or(1);
        path.get(next.max(2))
            .or(path.last().filter(|_| path.len() > 1))
            .map(|&spot| self.centre(self.spots[spot].cell))
    }

    fn path(&self, start: usize, goal: usize, radius: f32, avoid: &[Rect]) -> Option<Vec<usize>> {
        let end = self.centre(self.spots[goal].cell);
        self.search(
            start,
            radius,
            avoid,
            |at| at.distance(end),
            |spot| spot == goal,
        )
    }

    fn search(
        &self,
        start: usize,
        radius: f32,
        avoid: &[Rect],
        ahead: impl Fn(Vec2) -> f32,
        found: impl Fn(usize) -> bool,
    ) -> Option<Vec<usize>> {
        let mut cost = vec![f32::INFINITY; self.spots.len()];
        let mut previous = vec![usize::MAX; self.spots.len()];
        let mut queue = BinaryHeap::new();
        let ahead = |at: Vec2, cost: f32| Reverse(((cost + ahead(at)) * 1000.0) as u32);
        cost[start] = 0.0;
        queue.push((ahead(self.centre(self.spots[start].cell), 0.0), start));
        let mut done = vec![false; self.spots.len()];
        while let Some((_, spot)) = queue.pop() {
            if found(spot) {
                let mut path = vec![spot];
                while *path.last()? != start {
                    path.push(previous[*path.last()?]);
                }
                path.reverse();
                return Some(path);
            }
            if std::mem::replace(&mut done[spot], true) {
                continue;
            }
            let (cell, y) = (self.spots[spot].cell, self.spots[spot].y);
            for side in AROUND {
                let Some(beside) = self.beside(cell, side) else {
                    continue;
                };
                let at = self.centre(beside);
                let step = at.distance(self.centre(cell));
                let Some(next) = self.joined(y, beside, step) else {
                    continue;
                };
                if done[next] || !self.open(spot, next) {
                    continue;
                }
                let room = self.spots[next].room();
                let mut effort = 1.0 + (ROOMY - room);
                if room < radius {
                    effort += 40.0;
                }
                if self.within(next, 0.0, avoid) {
                    effort += 20.0;
                } else if self.within(next, radius, avoid) {
                    effort += 4.0;
                }
                let total = cost[spot] + step * effort;
                if total < cost[next] {
                    cost[next] = total;
                    previous[next] = spot;
                    queue.push((ahead(at, total), next));
                }
            }
        }
        None
    }
}

fn nearest(point: Vec2, outline: &[Vec3]) -> Option<Vec2> {
    let mut from = outline.last()?.xz();
    outline
        .iter()
        .map(|end| {
            let along = end.xz() - from;
            let t = (point - from).dot(along) / along.length_squared().max(1e-9);
            let near = from + along * t.clamp(0.0, 1.0);
            from = end.xz();
            near
        })
        .min_by(|a, b| point.distance(*a).total_cmp(&point.distance(*b)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slab(x: [f32; 2], z: [f32; 2], y: [f32; 2]) -> Vec<[Vec3; 3]> {
        let corner = |i: usize, z: f32| Vec3::new(x[i], y[i], z);
        let [a, b, c, d] = [
            corner(0, z[0]),
            corner(1, z[0]),
            corner(1, z[1]),
            corner(0, z[1]),
        ];
        vec![[a, b, c], [a, c, d]]
    }
    fn wall(from: Vec2, to: Vec2, y: [f32; 2]) -> Vec<[Vec3; 3]> {
        let corner = |p: Vec2, y: f32| Vec3::new(p.x, y, p.y);
        let [a, b, c, d] = [
            corner(from, y[0]),
            corner(to, y[0]),
            corner(to, y[1]),
            corner(from, y[1]),
        ];
        vec![[a, b, c], [a, c, d]]
    }
    fn pit() -> Vec<[Vec3; 3]> {
        [
            slab([-12., -3.], [-9., 12.], [0., 0.]),
            slab([3., 12.], [-9., 12.], [0., 0.]),
            slab([-3., 3.], [9., 12.], [0., 0.]),
            slab([-3., 3.], [-9., 9.], [-1.5, -1.5]),
            wall(Vec2::new(-3., -9.), Vec2::new(-3., 9.), [-1.5, 0.]),
            wall(Vec2::new(3., -9.), Vec2::new(3., 9.), [-1.5, 0.]),
            wall(Vec2::new(-3., 9.), Vec2::new(3., 9.), [-1.5, 0.]),
        ]
        .concat()
    }
    fn bridge() -> Vec<[Vec3; 3]> {
        [
            slab([-4., -2.], [-2.5, 2.5], [0., 0.5]),
            slab([-2., 2.], [-2.5, 2.5], [0.5, 0.5]),
            slab([2., 4.], [-2.5, 2.5], [0.5, 0.]),
        ]
        .concat()
    }
    fn drive(floors: &Floors, from: Vec3, to: Vec3, avoid: &[Rect]) -> Vec<Vec3> {
        let mut way = vec![from];
        while way.last().unwrap().xz().distance(to.xz()) > 0.5 {
            assert!(way.len() < 400, "no arrival: {:?}", way.last());
            let at = *way.last().unwrap();
            let next = floors.detour(at, to, 1.0, avoid).unwrap_or(to.xz());
            let step = at.xz() + (next - at.xz()).clamp_length_max(0.25);
            let floor = floors
                .locate(Vec3::new(step.x, at.y, step.y))
                .expect("stays on a floor");
            way.push(Vec3::new(step.x, floors.spots[floor].y, step.y));
        }
        way
    }
    const WEST: Vec3 = Vec3::new(-8., 0.1, -5.);
    const EAST: Vec3 = Vec3::new(8., 0.1, -5.);

    #[test]
    fn a_robot_takes_the_bridge_and_not_the_pit_below_it() {
        let floors = Floors::new(&[pit(), bridge()].concat()).unwrap();
        let way = drive(&floors, WEST, EAST, &[]);
        assert!(way.iter().all(|p| p.y > -0.1), "{way:?}");
        let on_deck: Vec<_> = way.iter().filter(|p| p.x.abs() < 2.).collect();
        assert!(on_deck.iter().all(|p| p.z.abs() < 1.8), "{on_deck:?}");
    }

    #[test]
    fn a_pit_wall_below_the_foot_of_a_ramp_is_no_drop() {
        let floors = Floors::new(&[pit(), bridge()].concat()).unwrap();
        let foot = floors.locate(Vec3::new(3.5, 0.2, 0.)).unwrap();
        assert!(floors.spots[foot].drop > 1.5, "{}", floors.spots[foot].drop);
        let bank = floors.locate(Vec3::new(3.5, 0.1, 6.)).unwrap();
        assert!(floors.spots[bank].drop < 0.8, "{}", floors.spots[bank].drop);
    }

    #[test]
    fn a_robot_goes_round_a_pit_without_a_bridge() {
        let floors = Floors::new(&pit()).unwrap();
        let way = drive(&floors, WEST, EAST, &[]);
        assert!(way.iter().all(|p| p.y > -0.1), "{way:?}");
        assert!(way.iter().any(|p| p.z > 9.5), "{way:?}");
    }

    #[test]
    fn a_robot_leaves_a_pit_by_its_ramp_and_turns_past_the_side_walls() {
        let ramp = [
            Vec3::new(-3., -1.5, 5.),
            Vec3::new(3., -1.5, 5.),
            Vec3::new(3., 0., 9.),
            Vec3::new(-3., 0., 9.),
        ];
        let mut arena = pit();
        arena.truncate(arena.len() - 2);
        arena.extend([[ramp[0], ramp[1], ramp[2]], [ramp[0], ramp[2], ramp[3]]]);
        let floors = Floors::new(&arena).unwrap();
        let way = drive(&floors, Vec3::new(0., -1.4, -5.), EAST, &[]);
        let end = Vec2::new(3., 8.8);
        let near = way.iter().map(|p| p.xz().distance(end));
        let near = near.min_by(f32::total_cmp).unwrap();
        assert!(near > 0.9, "{near}: {way:?}");
    }

    const FLAMES: [Rect; 1] = [Rect {
        min: [3.94, 10.05],
        max: [9.44, 14.55],
    }];
    fn beside_the_flames() -> Floors {
        let edge = 2.81;
        let ramp = [
            Vec3::new(-edge, -1.5, 6.05),
            Vec3::new(edge, -1.5, 6.05),
            Vec3::new(edge, 0., 10.63),
            Vec3::new(-edge, 0., 10.63),
        ];
        let arena = [
            slab([-12.7, -edge], [-15.24, 15.24], [0., 0.]),
            slab([edge, 12.7], [-15.24, 15.24], [0., 0.]),
            slab([-edge, edge], [10.63, 15.24], [0., 0.]),
            wall(Vec2::new(-edge, 6.), Vec2::new(-edge, 10.63), [-1.5, 0.]),
            wall(Vec2::new(edge, 6.), Vec2::new(edge, 10.63), [-1.5, 0.]),
            vec![[ramp[0], ramp[1], ramp[2]], [ramp[0], ramp[2], ramp[3]]],
        ];
        Floors::new(&arena.concat()).unwrap()
    }

    #[test]
    fn a_robot_passes_a_danger_rather_than_hang_on_an_edge() {
        let floors = beside_the_flames();
        let start = floors.locate(Vec3::new(1.82, -0.1, 10.28)).unwrap();
        let goal = floors.locate(Vec3::new(6., 0.1, 0.)).unwrap();
        let path = floors.path(start, goal, 1.21, &FLAMES).unwrap();
        let tightest = path[2..].iter().map(|&spot| floors.spots[spot].room());
        let tightest = tightest.min_by(f32::total_cmp).unwrap();
        assert!(tightest >= 1.21, "{tightest}");
    }

    #[test]
    fn a_robot_leaves_a_danger_away_from_the_edge_beside_it() {
        let floors = beside_the_flames();
        for start in [Vec3::new(3.81, 0.1, 10.67), Vec3::new(4.2, 0.1, 10.4)] {
            let mut at = start;
            while let Some(next) = floors.refuge(at, 1.21, &FLAMES) {
                assert!(at.distance(start) < 6., "wanders off to {at}");
                let step = at.xz() + (next - at.xz()).clamp_length_max(0.25);
                at = Vec3::new(step.x, at.y, step.y);
                let corner = at.xz().distance(Vec2::new(2.81, 10.63));
                assert!(corner > 0.8, "{at} is {corner} m from the corner");
            }
            let spot = floors.locate(at).unwrap();
            assert!(!floors.within(spot, 0.6, &FLAMES) && floors.spots[spot].room() > 1.2);
        }
    }

    #[test]
    fn a_robot_finishes_climbing_the_ramp_before_turning_towards_a_nearby_opponent() {
        let floors = beside_the_flames();
        let climbing = Vec3::new(1.2, -0.3, 9.42);
        let opponent = Vec3::new(4.5, 0.1, 9.);
        let next = floors.detour(climbing, opponent, 1.7, &FLAMES);
        assert!(next.is_some_and(|point| point.y > 10.63), "{next:?}");
    }

    #[test]
    fn a_robot_has_a_way_up_to_an_opponent_beside_a_danger() {
        let floors = beside_the_flames();
        let opponent = Vec3::new(4.5, 0.1, 9.);
        let mut at = Vec3::new(0., 0.1, 11.5);
        for _ in 0..60 {
            if at.distance(opponent) < 2.4 {
                return;
            }
            let next = floors.detour(at, opponent, 1.21, &FLAMES);
            let next = next.unwrap_or_else(|| panic!("no way on from {at}"));
            let step = at.xz() + (next - at.xz()).clamp_length_max(0.25);
            at = Vec3::new(step.x, at.y, step.y);
        }
        panic!("gets no closer than {at}");
    }

    #[test]
    fn floors_at_different_heights_need_a_ramp_between_them() {
        let low = slab([-6., -2.], [-3., 3.], [0., 0.]);
        let high = slab([2., 6.], [-3., 3.], [1.5, 1.5]);
        let (from, to) = (Vec3::new(-4., 0.1, 0.), Vec3::new(4., 1.6, 0.));
        let floors = Floors::new(&[low.clone(), high.clone()].concat()).unwrap();
        let (a, b) = (floors.locate(from).unwrap(), floors.locate(to).unwrap());
        assert!(floors.path(a, b, 1.0, &[]).is_none());
        let ramp = slab([-2., 2.], [-3., 3.], [0., 1.5]);
        let floors = Floors::new(&[low, high, ramp].concat()).unwrap();
        assert_eq!(floors.detour(from, to, 1.0, &[]), None);
        assert!(floors.carries(from, to.xz(), 1.0));
    }

    #[test]
    fn the_floor_ends_at_a_drop_but_not_at_a_wall() {
        let floors = Floors::new(&pit()).unwrap();
        assert!(!floors.carries(WEST, Vec2::new(0., -5.), 1.0));
        assert!(floors.carries(WEST, Vec2::new(-8., 5.), 1.0));
        let edge = Vec3::new(-3.4, 0.1, 0.);
        assert!(floors.carries(edge, Vec2::new(-8., 0.), 1.0));
        assert!(floors.carries(edge, Vec2::new(-3.4, 4.), 0.3));
        assert!(!floors.carries(edge, Vec2::new(-3.4, 4.), 1.0));
        assert!(floors.carries(edge, Vec2::new(-3.8, 2.), 1.0));
        assert!(!floors.carries(edge, Vec2::new(0., 0.), 0.3));
        for x in [-3.1, -2.95, -2.85] {
            let over = Vec3::new(x, 0., 0.);
            assert!(floors.carries(over, Vec2::new(x - 0.8, 0.), 0.3), "{x}");
            assert!(floors.carries(over, Vec2::new(x - 2.2, 0.5), 1.0), "{x}");
            assert!(!floors.carries(over, Vec2::new(x, 0.8), 0.3), "{x}");
            assert!(!floors.carries(over, Vec2::new(x + 0.8, 0.), 0.3), "{x}");
            let way = floors.clear_way(over, Vec2::X, 2.2, 1.0);
            assert!(way.x < -0.2, "{x}: {way}");
        }
        for z in 0..10 {
            let deck = slab([-6., 6.], [-2.5, 2.5], [0., 0.]);
            let ground = slab([-9., 9.], [-9. - z as f32 * 0.05, 9.], [-2., -2.]);
            let floors = Floors::new(&[deck, ground].concat()).unwrap();
            let car = Vec3::new(1., 0.1, -1.8);
            assert!(floors.carries(car, Vec2::new(0.2, -1.85), 0.3), "{z}");
            assert!(!floors.carries(car, Vec2::new(0.7, -2.6), 0.3), "{z}");
        }
        let fence = wall(Vec2::new(0., -6.), Vec2::new(0., 6.), [0., 2.]);
        let room = [slab([-6., 6.], [-6., 6.], [0., 0.]), fence].concat();
        let floors = Floors::new(&room).unwrap();
        assert!(floors.carries(Vec3::new(-3., 0.1, 0.), Vec2::new(-0.4, 0.), 1.0));
    }

    #[test]
    fn a_danger_is_passed_by_when_there_is_room_and_crossed_when_there_is_none() {
        let danger = [Rect {
            min: [-1., -2.],
            max: [1., 2.],
        }];
        let (from, to) = (Vec3::new(-8., 0.1, 0.), Vec3::new(8., 0.1, 0.));
        let inside = |p: &Vec3| p.x.abs() < 1. && p.z.abs() < 2.;
        let hall = Floors::new(&slab([-10., 10.], [-8., 8.], [0., 0.])).unwrap();
        assert!(!drive(&hall, from, to, &danger).iter().any(inside));
        let lane = Floors::new(&slab([-10., 10.], [-2., 2.], [0., 0.])).unwrap();
        assert!(drive(&lane, from, to, &danger).iter().any(inside));
        let opponent = Vec3::Y * 0.1;
        assert!(drive(&hall, from, opponent, &danger).iter().any(inside));
    }
}
