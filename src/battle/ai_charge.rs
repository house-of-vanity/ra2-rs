//! How the original's Rammer and Pusher robots fight, and those of `ai_engage` that have lost their
//! weapons: `Charge` and `Shove` in AI/Tactics.py.
use super::{ai_engage::Driver, ai_obstacles, ai_tactics::Rect};
use bevy::prelude::*;
use std::f32::consts::FRAC_PI_6;

/// Distance that a way keeps from obstacles.
const MARGIN: f32 = 0.6;

/// Where the robots and the traps are. Angles as in `Approach`.
pub(super) struct Field<'a> {
    pub me: Vec3,
    pub enemy: Vec3,
    pub front: Vec2,
    /// The trap that is nearest to the enemy.
    pub trap: Option<Vec3>,
    pub walls: &'a [Rect],
    pub traps: &'a [Rect],
    pub bounds: Option<Rect>,
}
/// Throttle and turn in percent.
type Controls = (f64, f64);

#[derive(Default)]
pub(super) struct Charge {
    /// Chosen at the last thought, and kept until the next.
    pub target: Option<u32>,
    trap: Option<Vec3>,
    /// It pushes the enemy towards the trap.
    shoves: bool,
    /// Where it backs off to for its next run, whether nose first, and for how many more ticks.
    regroup: Option<Vec2>,
    ahead: bool,
    ticks: u32,
}
impl Charge {
    /// Which of the two has the higher priority (`Evaluate`).
    pub fn think(&mut self, target: u32, field: &Field, pushes: bool) {
        (self.target, self.trap) = (Some(target), field.trap);
        self.shoves = pushes && field.shove() > field.charge();
    }
    /// One tick. `way` is the angle and distance to the next point on the way to the enemy.
    /// `None` when the enemy is where it should be: the script then thinks again at once.
    pub fn drive(
        &mut self,
        field: &Field,
        driver: &mut Driver,
        way: Option<(f32, f32)>,
        speed: f32,
        turning: f32,
    ) -> Option<Controls> {
        if self.shoves {
            return field.push(self.trap?, driver, speed, turning);
        }
        let heading = field.heading();
        let distance = field.me.distance(field.enemy);
        Some(
            if distance < 3. && speed < 2. || distance < 5. && speed < 0. {
                // Too close and too slow to hurt it: back off.
                let goal = match self.regroup {
                    Some(goal) if self.ticks > 0 => goal,
                    _ => self.plan(field),
                };
                self.ticks -= 1;
                let controls = field.travel(driver, goal, !self.ahead, speed, turning);
                controls.unwrap_or_default()
            } else if let Some((heading, distance)) = way.or_else(|| {
                let goal = field.enemy.xz();
                if !field.open() {
                    return Some(field.next(goal, false));
                }
                (distance > 3. && heading.abs() > 0.35)
                    .then(|| (heading, field.me.xz().distance(goal)))
            }) {
                if field.arrived(field.enemy.xz()) {
                    return Some((0., 0.));
                }
                let throttle = driver.throttle(distance, heading, speed);
                (throttle, driver.turn(heading, turning))
            } else {
                self.regroup = None;
                (100., driver.turn(heading, turning))
            },
        )
    }
    /// A point 5 m from the enemy that has a clear run at it, best straight behind the robot.
    fn plan(&mut self, field: &Field) -> Vec2 {
        self.ticks = 16;
        let enemy = field.enemy.xz();
        for r in [0_i8, 1, -1, 2, -2, 3, -3, 4, -4, 5, -5, 6] {
            let back = Vec2::from_angle(f32::from(r) * FRAC_PI_6).rotate(-field.front);
            let goal = enemy + back * 5.;
            if field.inside(goal) && field.clear(goal, enemy) {
                (self.regroup, self.ahead) = (Some(goal), r.abs() > 3);
                return goal;
            }
        }
        // None: forwards and backwards in turn.
        self.ahead = !self.ahead;
        let way = if self.ahead { 5. } else { -5. };
        *self.regroup.insert(field.me.xz() + field.front * way)
    }
}
impl Field<'_> {
    fn heading(&self) -> f32 {
        self.front.angle_to(self.enemy.xz() - self.me.xz())
    }
    fn open(&self) -> bool {
        self.clear(self.me.xz(), self.enemy.xz())
    }
    /// `IsStraightPathClear`. The original also has lines around its traps: a way into one or out
    /// of it isn't clear, but one inside of it is.
    fn clear(&self, from: Vec2, to: Vec2) -> bool {
        let clears = |r: &Rect| {
            let wide = Rect {
                min: r.min.map(|v| v - MARGIN),
                max: r.max.map(|v| v + MARGIN),
            };
            ai_obstacles::line_clear(from, to, &[wide])
        };
        let holds = |r: &Rect, p: Vec2| {
            p.cmpge(Vec2::from(r.min)).all() && p.cmple(Vec2::from(r.max)).all()
        };
        let mut traps = self.traps.iter();
        self.walls.iter().all(clears)
            && traps.all(|trap| holds(trap, from) && holds(trap, to) || clears(trap))
    }
    fn inside(&self, point: Vec2) -> bool {
        self.bounds.is_none_or(|b| {
            let (min, max) = (Vec2::from(b.min) + MARGIN, Vec2::from(b.max) - MARGIN);
            point.cmpge(min).all() && point.cmple(max).all()
        })
    }
    fn charge(&self) -> f32 {
        let range = self.me.xz().distance(self.enemy.xz());
        let blocked = if self.open() { 0. } else { 75. };
        100. - self.heading().abs() * 20. - 75. * (3. - range).max(0.) - blocked
    }
    fn shove(&self) -> f32 {
        let Some(trap) = self.trap else {
            return -100.;
        };
        let range = self.me.xz().distance(self.enemy.xz());
        let gap = trap.distance(self.enemy);
        let near = if gap < 1. { 75. } else { 0. };
        let clear = self.clear(self.enemy.xz(), trap.xz());
        100. - near - if clear { 0. } else { 50. } - range * 3. - gap * 2.
    }
    /// Angle and distance to the next point on the way.
    fn next(&self, goal: Vec2, reverse: bool) -> (f32, f32) {
        let me = self.me.xz();
        let blocks: Vec<_> = self.walls.iter().chain(self.traps).copied().collect();
        let point = ai_obstacles::waypoint(me, goal, &blocks, MARGIN)
            .filter(|point| point.distance(me) >= 1.)
            .unwrap_or(goal);
        let nose = if reverse { -self.front } else { self.front };
        (nose.angle_to(point - me), point.distance(me))
    }
    /// `DriveToLocation` doesn't drive to a goal at 1 m or less.
    fn arrived(&self, goal: Vec2) -> bool {
        self.me.xz().distance(goal) <= 1.
    }
    /// `DriveToLocation`. `None` when it is there.
    fn travel(
        &self,
        driver: &mut Driver,
        goal: Vec2,
        reverse: bool,
        speed: f32,
        turning: f32,
    ) -> Option<Controls> {
        if self.arrived(goal) {
            return None;
        }
        let (heading, distance) = self.next(goal, reverse);
        let sign = if reverse { -1. } else { 1. };
        let throttle = driver.throttle(distance, heading, speed * sign) * f64::from(sign);
        Some((throttle, driver.turn(heading, turning)))
    }
    /// `Shove`: get behind the enemy, or at least beside it, then push it to the trap.
    fn push(&self, trap: Vec3, driver: &mut Driver, speed: f32, turning: f32) -> Option<Controls> {
        let (me, enemy, trap) = (self.me.xz(), self.enemy.xz(), trap.xz());
        let to = (trap - enemy).normalize_or_zero();
        if enemy.distance(trap) < 1. {
            return None;
        }
        let side = Vec2::new(to.y, to.x);
        let places = [to, -side, side].map(|direction| enemy - direction * 3.);
        let free = places[..2].iter().find(|p| self.clear(me, **p));
        let goal = *free.unwrap_or(&places[2]);
        Some(
            self.travel(driver, goal, false, speed, turning)
                .unwrap_or_else(|| {
                    let heading = self.front.angle_to(trap - me);
                    if heading.abs() > 0.25 {
                        (0., driver.turn(heading, turning))
                    } else {
                        (100., 0.)
                    }
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRIVER: &str = "{ 'topspeed': 8.0, 'turnspeed': 2.0 }";
    /// The robot stands in the middle and looks along x.
    fn field(enemy: Vec2) -> Field<'static> {
        Field {
            me: Vec3::ZERO,
            enemy: enemy.extend(0.).xzy(),
            front: Vec2::X,
            trap: None,
            walls: &[],
            traps: &[],
            bounds: None,
        }
    }
    fn wall(x: f32, z: f32) -> Rect {
        Rect {
            min: [x - 0.5, z - 0.5],
            max: [x + 0.5, z + 0.5],
        }
    }

    #[test]
    fn it_runs_at_the_enemy_and_backs_off_for_the_next_run() {
        let mut charge = Charge::default();
        // Enemy, speed: throttle, turn.
        for (enemy, speed, throttle, turn) in [
            (vec2(9., 0.), 0., 100., 0.),
            (vec2(9., 0.9), 7., 100., 3.),
            // Too far to the side: slower.
            (vec2(6., 6.), 7., 10., 62.),
            // Hits it, and stands.
            (vec2(2., 0.), 3., 100., 0.),
            (vec2(2., 0.), 2., 100., 0.),
            (vec2(2., 0.), 1.9, -55., 0.),
            (vec2(3.5, 0.), -2., -60., 0.),
            // Fast enough.
            (vec2(4., 0.), -4., -55., 0.),
            (vec2(5.1, 0.), -4., 100., 0.),
        ] {
            let mut driver = if speed > -2. {
                Driver::new(DRIVER)
            } else {
                let mut driver = Driver::new(DRIVER);
                driver.throttle(9., 0., 0.);
                driver
            };
            let field = field(enemy);
            charge.think(2, &field, false);
            let controls = charge.drive(&field, &mut driver, None, speed, 0.);
            let (t, w) = controls.unwrap();
            assert!(
                (t - throttle).abs() < 0.01 && w == turn,
                "{enemy} {speed}: {t} {w}"
            );
        }
    }
    #[test]
    fn it_backs_off_where_it_has_a_clear_run() {
        let plan = |walls: &[Rect], traps: &[Rect]| {
            let mut charge = Charge::default();
            charge.plan(&Field {
                walls,
                traps,
                bounds: Some(Rect {
                    min: [-9., -9.],
                    max: [9., 9.],
                }),
                ..field(Vec2::X)
            });
            (charge.regroup.unwrap().round(), charge.ahead)
        };
        assert_eq!(plan(&[], &[]), (vec2(-4., 0.), false));
        let behind = [wall(-3., 0.)];
        for (walls, traps) in [(&behind[..], &[][..]), (&[], &behind)] {
            assert_eq!(plan(walls, traps), (vec2(-3., -2.) - Vec2::Y, false));
        }
        // Only the way ahead is left.
        let wide = [
            ([-3., -9.], [-0.7, 9.]),
            ([-0.7, 1.2], [3., 9.]),
            ([-0.7, -9.], [3., -1.2]),
        ]
        .map(|(min, max)| Rect { min, max });
        assert_eq!(plan(&wide, &[]), (vec2(6., 0.), true));
        // The enemy is in a trap, so nowhere: forwards first.
        assert_eq!(plan(&[], &[wall(1., 0.)]), (vec2(5., 0.), true));
    }
    #[test]
    fn a_pusher_brings_the_enemy_to_the_trap() {
        // Distance to the enemy, and from there to the trap: who pushes.
        for (range, gap, blocked, shoves) in [
            (2., 5., false, true),
            (2., 0.9, false, false),
            (2.5, 5., true, false),
            (4., 5., false, false),
        ] {
            let walls = [wall(range, gap / 2.)];
            let field = Field {
                trap: Some(vec3(range, 0., gap)),
                walls: if blocked { &walls } else { &[] },
                ..field(vec2(range, 0.))
            };
            for pushes in [false, true] {
                let mut charge = Charge::default();
                charge.think(2, &field, pushes);
                assert_eq!(charge.shoves, pushes && shoves, "{range} {gap} {blocked}");
            }
        }
        // The enemy is 2 m from a trap, outside of the lines around it or inside.
        for (enemy, shoves) in [(-1., false), (3., true)] {
            let traps = [Rect {
                min: [0., -3.],
                max: [9., 3.],
            }];
            let field = Field {
                me: vec3(enemy - 2.5, 0., 0.),
                trap: Some(vec3(enemy + 2., 0., 0.)),
                traps: &traps,
                ..field(vec2(enemy, 0.))
            };
            let mut charge = Charge::default();
            charge.think(2, &field, true);
            assert_eq!(charge.shoves, shoves, "{enemy}");
        }
        // The trap is ahead of the enemy, at its side, and too near. It stands behind the enemy.
        let shove = |trap: Vec3, enemy: Vec2, walls: &[Rect]| {
            let field = Field {
                walls,
                ..field(enemy)
            };
            field.push(trap, &mut Driver::new(DRIVER), 0., 0.)
        };
        assert_eq!(shove(vec3(9., 0., 0.), vec2(3., 0.), &[]), Some((100., 0.)));
        let (throttle, turn) = shove(vec3(3., 0., -6.), vec2(3., 0.), &[]).unwrap();
        assert!(throttle > 0. && turn > 0.);
        // Behind it there is a wall, so it comes from the side.
        let walls = [wall(3., 3.)];
        let (throttle, turn) = shove(vec3(3., 0., -6.), vec2(3., 0.), &walls).unwrap();
        assert!(throttle == 0. && turn < 0., "{throttle} {turn}");
        assert_eq!(shove(vec3(3.5, 0., 0.), vec2(3., 0.), &[]), None);
        // It is 1 m from where it wants to stand: near enough, and then it isn't.
        let trap = vec3(7., 0., 0.);
        assert_eq!(shove(trap, vec2(2., 0.), &[]), Some((100., 0.)));
        let (throttle, turn) = shove(trap, vec2(1.99, 0.), &[]).unwrap();
        assert!(throttle < 100. && turn != 0., "{throttle} {turn}");
    }
    #[test]
    fn it_keeps_its_trap_until_it_thinks_again() {
        let traps = [vec3(1., 0., 9.), vec3(1., 0., -9.)];
        let mut charge = Charge::default();
        // The enemy crosses the middle between two traps. Which one is nearer changes.
        let at = |z: f32| Field {
            trap: Some(traps[usize::from(z < 0.)]),
            ..field(vec2(1., z))
        };
        charge.think(2, &at(0.1), true);
        let turn = |charge: &mut Charge| {
            let controls = charge.drive(&at(-0.1), &mut Driver::new(DRIVER), None, 0., 0.);
            controls.unwrap().1
        };
        let before = turn(&mut charge);
        charge.think(2, &at(-0.1), true);
        let after = turn(&mut charge);
        assert!(before < 0. && after > 0., "{before} {after}");
    }
    #[test]
    fn it_backs_off_to_one_place_for_16_ticks() {
        let mut charge = Charge::default();
        let mut driver = Driver::new(DRIVER);
        // It turns all the time.
        let mut places = (0_u8..33).map(|tick| {
            let field = Field {
                front: Vec2::from_angle(f32::from(tick) * 0.01),
                ..field(vec2(2., 0.))
            };
            charge.drive(&field, &mut driver, None, 0., 0.).unwrap();
            charge.regroup.unwrap()
        });
        let mut stays = || {
            let place = places.next().unwrap();
            assert!(places.by_ref().take(15).all(|other| other == place));
            place
        };
        assert_ne!(stays(), stays());
        let mut charge = Charge::default();
        charge.think(2, &field(vec2(1., 0.)), false);
        // Blocked, but the enemy is only 1 m away.
        let walls = [wall(0.5, 0.)];
        let blocked = |distance| Field {
            walls: &walls,
            ..field(vec2(distance, 0.))
        };
        for (distance, stops) in [(1., true), (1.01, false)] {
            let field = blocked(distance);
            let controls = charge.drive(&field, &mut Driver::new(DRIVER), None, 3., 0.);
            assert_eq!(controls == Some((0., 0.)), stops, "{distance}");
        }
    }
}
