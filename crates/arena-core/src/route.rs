//! Computer opponents follow the collision lines and linked points of view (POVs)
//! in each arena script. Coordinates are the script's XZ plane, with Y up.
//! See `docs/NATIVE_ROUTE_AUDIT.md` for the original path and steering rules.
use crate::{Vec2, Vec3};
use std::{
    collections::BTreeMap,
    f32::consts::{FRAC_PI_2, PI, TAU},
};

#[derive(Clone, Debug, PartialEq)]
pub struct Pov {
    pub at: Vec2,
    pub links: Vec<u32>,
}

/// Arena-specific overrides of `GetPath`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Detour {
    #[default]
    None,
    /// `Arenas/Bridge.py`: over the bridge by way of its two ends.
    Bridge,
    /// `Arenas/hilltop.py`: out of a hazard corner by way of the point next to it.
    HillTop,
}

/// Where a tabletop ends, measured from its middle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edge {
    Round(f32),
    Square(f32),
}
impl Edge {
    /// Whether a robot is over the edge, or will be in half a second.
    pub fn near(self, at: Vec2, velocity: Vec2) -> bool {
        [at, at + velocity * 0.5].iter().any(|at| match self {
            Self::Round(radius) => at.length() >= radius,
            Self::Square(half) => at.abs().max_element() >= half,
        })
    }

    /// The heading of the nearest edge, from the script's +z towards +x.
    fn heading(self, at: Vec2) -> f32 {
        match self {
            Self::Square(_) if at.x.abs() >= at.y.abs() => at.x.signum() * FRAC_PI_2,
            Self::Square(_) if at.y < 0. => PI,
            Self::Square(_) => 0.,
            Self::Round(_) => at.x.atan2(at.y),
        }
    }

    /// `AvoidEdges` uses the absolute heading away from the edge, not the angle
    /// relative to the robot. Even when reversing it can drive off in an arc.
    pub fn avoid(self, at: Vec2, forward: Vec2) -> (f32, f32) {
        let away = self.heading(at) + PI;
        let ahead = if forward.dot(Vec2::from(away.sin_cos())) < 0. {
            -1.
        } else {
            1.
        };
        let turn = -away * ahead;
        let full = if turn > PI {
            -TAU
        } else if turn < -PI {
            TAU
        } else {
            0.
        };
        (ahead, turn + full)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Routes {
    pub lines: Vec<[Vec2; 2]>,
    pub povs: BTreeMap<u32, Pov>,
    pub detour: Detour,
    pub edge: Option<Edge>,
}

#[derive(Clone, Copy, PartialEq)]
enum Node {
    Pov(u32),
    /// The start or goal, not a waypoint in the script.
    Loose(Vec2),
}
struct Visit {
    node: Node,
    at: Vec2,
    from: usize,
    cost: f32,
    left: f32,
}

impl Routes {
    /// `DriveToWaypoints` skips points within a metre, including the start.
    pub fn next(&self, from: Vec3, to: Vec3, radius: f32) -> Option<Vec2> {
        let here = Vec2::new(from.x, from.z);
        self.way(from, to, radius)
            .into_iter()
            .find(|point| point.distance(here) >= 1.)
    }

    fn way(&self, from: Vec3, to: Vec3, radius: f32) -> Vec<Vec2> {
        let (start, end) = (Vec2::new(from.x, from.z), Vec2::new(to.x, to.z));
        let path = |from, to| self.path(from, to, radius);
        match self.detour {
            Detour::None => path(start, end),
            Detour::Bridge => {
                let on = |p: Vec3| p.x.abs() <= 4.5 && p.z.abs() <= 3. && p.y > -0.5;
                let foot = |x: f32| Vec2::new(if x <= 0. { -6. } else { 6. }, 0.);
                let beside = |p: Vec3| p.x.abs() >= 4.5 && p.z.abs() <= 6.;
                match (on(from), on(to)) {
                    (true, true) => vec![end],
                    (true, false) => path(foot(end.x), end),
                    (false, true) => [path(start, foot(start.x)), vec![end]].concat(),
                    _ if beside(from) && beside(to) && start.x * end.x < 0. => {
                        [path(start, foot(start.x)), path(foot(end.x), end)].concat()
                    }
                    _ => path(start, end),
                }
            }
            Detour::HillTop => {
                let corner = start.abs().cmpge(Vec2::splat(2.4)).all()
                    && start.x.abs() + start.y.abs() <= 11.8;
                let exit = match (start.x > 0., start.y > 0.) {
                    _ if !corner => return path(start, end),
                    (true, true) => Vec2::new(0., 13.),
                    (true, false) => Vec2::new(7.5, -8.),
                    (false, false) => Vec2::new(-7.5, -7.5),
                    (false, true) => Vec2::new(-8., 8.),
                };
                [vec![exit], path(exit, end)].concat()
            }
        }
    }

    /// `Arenas/flextop.py` rejects targets more than a metre past the edge.
    pub fn clear(&self, from: Vec3, to: Vec3, radius: f32) -> bool {
        let (start, end) = (Vec2::new(from.x, from.z), Vec2::new(to.x, to.z));
        let off = matches!(self.edge, Some(Edge::Round(edge)) if end.length() > edge + 1.);
        !off && self.straight(start, end, radius)
    }

    /// Whether a robot can go straight from one point to another. The original tries a
    /// point every half radius, and not the last one.
    fn straight(&self, from: Vec2, to: Vec2, radius: f32) -> bool {
        !samples(from, to, radius).any(|point| self.touches(point, radius))
    }

    /// Include both endpoints. If the search fails the original drives straight.
    fn path(&self, from: Vec2, to: Vec2, radius: f32) -> Vec<Vec2> {
        if self.straight(from, to, radius) {
            return vec![from, to];
        }
        let from = self.freed(from, radius);
        let to = self.freed(to, radius);
        self.search(from, to, radius)
            .unwrap_or_else(|| vec![from, to])
    }

    /// A circle touches a line where its edge crosses it. A line that lies inside the
    /// circle from end to end does not count.
    fn touches(&self, centre: Vec2, radius: f32) -> bool {
        self.lines.iter().any(|&[a, b]| {
            let along = b - a;
            let off = a - centre;
            let square = along.length_squared();
            let half = off.dot(along);
            let root = half * half - square * (off.length_squared() - radius * radius);
            root >= 0.
                && square > 0.
                && [-root.sqrt(), root.sqrt()]
                    .iter()
                    .any(|root| (0. ..=1.).contains(&((root - half) / square)))
        })
    }

    /// A point too close to a line moves towards the first POV on whose way it gets clear.
    fn freed(&self, point: Vec2, radius: f32) -> Vec2 {
        if !self.touches(point, radius) {
            return point;
        }
        self.povs
            .values()
            .find_map(|pov| samples(point, pov.at, radius).find(|&p| !self.touches(p, radius)))
            .unwrap_or(point)
    }

    /// Both the A* edge cost and the heuristic use squared distance.
    fn search(&self, from: Vec2, to: Vec2, radius: f32) -> Option<Vec<Vec2>> {
        let goal = Node::Loose(to);
        let mut open = vec![Visit {
            node: Node::Loose(from),
            at: from,
            from: 0,
            cost: 0.,
            left: from.distance_squared(to),
        }];
        let mut closed: Vec<Visit> = vec![];
        loop {
            let next = (0..open.len()).min_by(|&a, &b| {
                let total = |i: usize| open[i].cost + open[i].left;
                total(a).total_cmp(&total(b))
            })?;
            let here = open.swap_remove(next);
            if here.node == goal {
                let mut path = vec![here.at];
                let mut from = here.from;
                while let Some(visit) = closed.get(from) {
                    path.push(visit.at);
                    if from == 0 {
                        break;
                    }
                    from = visit.from;
                }
                path.reverse();
                return Some(path);
            }
            let index = closed.len();
            for (node, at) in self.successors(&here, to, radius) {
                let cost = here.cost + here.at.distance_squared(at);
                let known = |visit: &Visit| visit.node == node;
                if closed.iter().any(|v| known(v) && v.cost <= cost)
                    || open.iter().any(|v| known(v) && v.cost <= cost)
                {
                    continue;
                }
                open.retain(|v| !known(v));
                open.push(Visit {
                    node,
                    at,
                    from: index,
                    cost,
                    left: at.distance_squared(to),
                });
            }
            closed.push(here);
            if closed.len() > 1000 {
                return None;
            }
        }
    }

    /// Only the first and last legs need line of sight. Authored links are unconditional.
    fn successors(&self, here: &Visit, to: Vec2, radius: f32) -> Vec<(Node, Vec2)> {
        let pov = |id: u32| Some((Node::Pov(id), self.povs.get(&id)?.at));
        match here.node {
            Node::Loose(at) => self
                .povs
                .iter()
                .filter(|(_, pov)| self.straight(at, pov.at, radius))
                .map(|(&id, pov)| (Node::Pov(id), pov.at))
                .collect(),
            Node::Pov(id) => self
                .straight(here.at, to, radius)
                .then_some((Node::Loose(to), to))
                .into_iter()
                .chain(self.povs[&id].links.iter().filter_map(|&id| pov(id)))
                .collect(),
        }
    }
}

/// `AI/Bindings.py` settings, with throttle and turn as fractions of full input.
/// Speeds are in metres and radians per second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Handling {
    pub radius: f32,
    pub top_speed: f32,
    pub throttle: f32,
    pub turn_speed: f32,
    pub turn: f32,
}
impl Default for Handling {
    fn default() -> Self {
        Self {
            radius: 1.,
            top_speed: 4.,
            throttle: 1.,
            turn_speed: 2.5,
            turn: 0.6,
        }
    }
}

/// The original's scripts run eight times a second.
pub const TICK: f32 = 0.125;

/// `DriveToWaypoints` increases the input each tick until the robot reaches speed.
#[derive(Clone, Debug)]
pub struct Driver {
    pub handling: Handling,
    throttle: f32,
    turn: f32,
    thinks_in: u8,
}
impl Driver {
    pub fn new(handling: Handling) -> Self {
        Self {
            handling,
            throttle: handling.throttle,
            turn: handling.turn,
            thinks_in: 0,
        }
    }

    /// `Think` releases both controls for one tick each second, or on an interrupted tactic.
    pub fn thinks(&mut self, now: bool) -> bool {
        let thinks = now || self.thinks_in == 0;
        self.thinks_in = if thinks { 7 } else { self.thinks_in - 1 };
        thinks
    }

    /// `DriveToWaypoints` slows down for sharp turns.
    pub fn throttle(&mut self, distance: f32, heading: f32, speed: f32) -> f32 {
        let Handling {
            top_speed,
            throttle: full,
            ..
        } = self.handling;
        let heading = heading.abs();
        if distance < speed.abs() && heading > 0.4 || speed >= top_speed {
            self.throttle = full;
            return 0.;
        }
        let share = 0.5 - heading.min(0.4);
        if speed < share * top_speed {
            self.throttle += full * 0.1;
        }
        (share * self.throttle).min(1.)
    }

    /// `AimToHeading` takes a signed heading error and yaw rate in the same axes.
    pub fn turn(&mut self, heading: f32, turning: f32) -> f32 {
        let Handling {
            turn_speed,
            turn: full,
            ..
        } = self.handling;
        if heading.abs() <= 0.05 || turning.abs() >= turn_speed {
            self.turn = full;
            return 0.;
        }
        let turning = turning * heading.signum();
        if turning * TICK > heading.abs() {
            // The robot will overshoot before the next tick.
            self.turn = full;
        }
        let share = heading.abs().min(1.75) / 1.5;
        // The original cuts the wanted speed down to a whole number.
        if turning < (share * turn_speed).trunc() {
            self.turn += full;
        }
        (share * self.turn).min(1.) * heading.signum()
    }
}

fn samples(from: Vec2, to: Vec2, radius: f32) -> impl Iterator<Item = Vec2> {
    let step = radius * 0.5;
    let way = to - from;
    let count = (way.length() / step) as usize;
    let step = way.normalize_or_zero() * step;
    (0..count).map(move |i| from + step * i as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Arenas/Bridge.py` with hazards off.
    fn bridge() -> Routes {
        let line = |a: [f32; 2], b: [f32; 2]| [a.into(), b.into()];
        let pov = |x, z, links: &[u32]| Pov {
            at: Vec2::new(x, z),
            links: links.to_vec(),
        };
        Routes {
            lines: vec![
                line([-12.7, 12.7], [-12.7, -12.7]),
                line([-12.7, -12.7], [-2.5, -15.2]),
                line([-2.5, -15.2], [2.5, -15.2]),
                line([2.5, -15.2], [12.7, -12.7]),
                line([12.7, -12.7], [12.7, 12.7]),
                line([12.7, 12.7], [2.5, 15.2]),
                line([2.5, 15.2], [-2.5, 15.2]),
                line([-2.5, 15.2], [-12.7, 12.7]),
                line([-2.9, 10.6], [-2.9, -10.6]),
                line([2.9, 10.6], [2.9, -10.6]),
            ],
            povs: [
                pov(0., 13.5, &[1, 2, 3]),
                pov(0., -13., &[0, 4, 5]),
                pov(4.5, -12., &[0, 6]),
                pov(-4.5, -12., &[0, 7]),
                pov(4.5, 12., &[1, 6]),
                pov(-4.5, 12., &[1, 7]),
                pov(9.5, 0., &[2, 4]),
                pov(-9.5, 0., &[3, 5]),
            ]
            .into_iter()
            .enumerate()
            .map(|(id, pov)| (id as u32, pov))
            .collect(),
            detour: Detour::Bridge,
            edge: None,
        }
    }

    #[test]
    fn a_clear_way_is_straight_and_a_line_blocks_it_a_radius_away() {
        let routes = bridge();
        let (a, b) = (Vec2::new(-8., -6.), Vec2::new(-8., 6.));
        assert_eq!(routes.path(a, b, 1.), [a, b]);
        let beside = Vec2::new(-3.8, -6.);
        assert!(!routes.straight(beside, Vec2::new(-3.8, 6.), 1.));
        assert!(routes.straight(beside, Vec2::new(-3.8, 6.), 0.8));
    }

    #[test]
    fn a_line_inside_the_circle_from_end_to_end_is_overlooked() {
        let mut routes = Routes::default();
        routes.lines.push([Vec2::new(-0.5, 0.), Vec2::new(0.5, 0.)]);
        assert!(!routes.touches(Vec2::ZERO, 1.));
        assert!(routes.touches(Vec2::new(0.8, 0.), 1.));
        assert!(!routes.touches(Vec2::new(1.6, 0.), 1.));
    }

    #[test]
    fn links_lead_through_the_pit_without_a_look_at_the_lines() {
        // POV 0 lies north of the pit and is linked to 2 and 3 at its south end, right
        // through it. POV 6 cannot be reached on another way.
        let routes = bridge();
        let (a, b) = (Vec2::new(-8., 6.4), Vec2::new(8., -6.5));
        let path = routes.path(a, b, 1.);
        let through = path
            .windows(2)
            .any(|leg| samples(leg[0], leg[1], 1.).any(|p| p.x.abs() < 2.9 && p.y.abs() < 10.6));
        assert!(through, "{path:?}");
        assert_eq!((path[0], path[path.len() - 1]), (a, b));
    }

    #[test]
    fn beside_the_bridge_the_way_leads_over_it() {
        let routes = bridge();
        let (west, east) = (Vec3::new(-8., -0.3, 4.), Vec3::new(8., -0.3, -4.));
        let (west_foot, east_foot) = (Vec2::new(-6., 0.), Vec2::new(6., 0.));
        assert_eq!(routes.next(west, east, 1.), Some(west_foot));
        assert_eq!(routes.next(east, west, 1.), Some(east_foot));
        let foot = Vec3::new(-5.8, -0.3, 0.);
        assert_eq!(routes.next(foot, east, 1.), Some(east_foot));
        // On the bridge it goes on to the far side, and straight at a robot up there.
        let top = Vec3::new(0., 0.1, 1.);
        assert_eq!(routes.next(top, east, 1.), Some(east_foot));
        assert_eq!(
            routes.next(top, Vec3::new(2., 0.1, 0.), 1.),
            Some(Vec2::new(2., 0.))
        );
        assert_eq!(routes.next(west, top, 1.), Some(west_foot));
        // A robot in the pit under the bridge is not on it.
        let below = Vec3::new(0., -1.6, 1.);
        assert_ne!(routes.next(below, east, 1.), Some(east_foot));
    }

    #[test]
    fn the_way_onto_the_bridge_is_not_clear_and_neither_is_one_off_the_table() {
        // The way ends at the target, but it leads over the edge line of the pit.
        let routes = bridge();
        let (foot, top) = (Vec3::new(-5.5, -0.3, 0.), Vec3::new(0., 0.1, 0.));
        assert_eq!(routes.next(foot, top, 1.), Some(Vec2::ZERO));
        assert!(!routes.clear(foot, top, 1.));
        assert!(routes.clear(foot, Vec3::new(-8., -0.3, 5.), 1.));
        let table = Routes {
            edge: Some(Edge::Round(10.)),
            ..Routes::default()
        };
        assert!(table.clear(Vec3::ZERO, Vec3::new(10.9, 0., 0.), 1.));
        assert!(!table.clear(Vec3::ZERO, Vec3::new(11.1, 0., 0.), 1.));
    }

    #[test]
    fn a_hazard_corner_of_the_hill_top_is_left_by_the_point_next_to_it() {
        let routes = Routes {
            detour: Detour::HillTop,
            ..Routes::default()
        };
        let next = |x, z| routes.next(Vec3::new(x, 0., z), Vec3::new(0., 0., 5.), 1.);
        assert_eq!(next(5., 5.), Some(Vec2::new(0., 13.)));
        assert_eq!(next(5., -5.), Some(Vec2::new(7.5, -8.)));
        assert_eq!(next(-5., -5.), Some(Vec2::new(-7.5, -7.5)));
        assert_eq!(next(-5., 5.), Some(Vec2::new(-8., 8.)));
        assert_eq!(next(9., 9.), Some(Vec2::new(0., 5.)));
        assert_eq!(next(0., 0.5), Some(Vec2::new(0., 5.)));
    }

    #[test]
    fn a_robot_slows_down_for_a_turn_and_pushes_when_it_is_held_up() {
        let mut driver = Driver::new(Handling::default());
        assert_eq!(driver.throttle(6., 0., 3.), 0.5);
        assert!((driver.throttle(6., 0.3, 3.) - 0.2).abs() < 1e-6);
        assert!((driver.throttle(6., -2., 3.) - 0.1).abs() < 1e-6);
        assert_eq!(driver.throttle(2., 1., 3.), 0.);
        assert_eq!(driver.throttle(6., 0., 4.), 0.);
        let held: Vec<_> = (0..12).map(|_| driver.throttle(6., 0., 0.)).collect();
        assert!((held[0] - 0.55).abs() < 1e-6 && held[11] == 1., "{held:?}");
    }

    #[test]
    fn a_robot_thinks_once_a_second_and_when_it_has_to() {
        let mut driver = Driver::new(Handling::default());
        let mut ticks = |now: &[usize]| -> Vec<usize> {
            (0..17).filter(|i| driver.thinks(now.contains(i))).collect()
        };
        assert_eq!(ticks(&[]), [0, 8, 16]);
        assert_eq!(ticks(&[3]), [3, 11]);
    }

    #[test]
    fn a_robot_turns_no_faster_than_it_may() {
        let mut driver = Driver::new(Handling::default());
        assert_eq!(driver.turn(0.04, 0.), 0.);
        // Too slow to turn: more every time, up to the full control.
        assert!((driver.turn(-0.75, 0.) + 0.6).abs() < 1e-6);
        assert!((driver.turn(-0.75, 0.) + 0.9).abs() < 1e-6);
        assert_eq!(driver.turn(-0.75, 0.), -1.);
        // Fast enough: let go, and start gently again.
        assert_eq!(driver.turn(1.5, 2.6), 0.);
        assert!((driver.turn(1.5, 2.4) - 0.6).abs() < 1e-6);
        // About to turn past the point: gently again as well.
        assert_eq!([driver.turn(1.5, 0.), driver.turn(1.5, 0.)], [1., 1.]);
        assert!((driver.turn(0.25, 2.4) - 0.1).abs() < 1e-6);
    }

    #[test]
    fn an_edge_is_near_when_the_robot_is_about_to_drive_over_it() {
        let (round, square) = (Edge::Round(10.), Edge::Square(10.5));
        let corner = Vec2::new(8., 8.);
        assert!(round.near(corner, Vec2::ZERO));
        assert!(!square.near(corner, Vec2::ZERO));
        assert!(square.near(corner, Vec2::new(5.1, 0.)));
        assert!(!square.near(corner, Vec2::new(-5.1, 0.)));
    }

    #[test]
    fn a_robot_at_the_edge_backs_off_or_drives_on_but_does_not_aim_at_the_middle() {
        let close = |(ahead, turn): (f32, f32), wanted: (f32, f32)| {
            assert!(
                ahead == wanted.0 && (turn - wanted.1).abs() < 1e-5,
                "{ahead} {turn}"
            );
        };
        let square = Edge::Square(10.5);
        let east = Vec2::new(10.4, 1.);
        // Nose over the eastern edge: back, and nose to the middle: forwards.
        close(square.avoid(east, Vec2::X), (-1., -FRAC_PI_2));
        close(square.avoid(east, Vec2::NEG_X), (1., FRAC_PI_2));
        // ClawTop checks X first and only replaces it for a closer edge.
        close(square.avoid(Vec2::splat(10.4), Vec2::X), (-1., -FRAC_PI_2));
        close(square.avoid(Vec2::new(1., -10.4), Vec2::Y), (1., 0.));
        let round = Edge::Round(10.);
        close(round.avoid(Vec2::new(-9.9, 0.), Vec2::X), (1., -FRAC_PI_2));
    }

    #[test]
    fn a_robot_at_a_wall_first_moves_clear_of_it() {
        let routes = bridge();
        let from = Vec2::new(-12.2, 6.);
        let path = routes.path(from, Vec2::new(0., 13.5), 1.);
        assert_ne!(path[0], from);
        assert!(!routes.touches(path[0], 1.), "{path:?}");
    }

    #[test]
    fn without_points_the_way_is_straight_even_when_it_is_blocked() {
        let routes = Routes {
            povs: BTreeMap::new(),
            ..bridge()
        };
        let (a, b) = (Vec2::new(-8., 0.), Vec2::new(8., 0.));
        assert!(!routes.straight(a, b, 1.));
        assert_eq!(routes.path(a, b, 1.), [a, b]);
    }
}
