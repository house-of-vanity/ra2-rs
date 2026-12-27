//! Convert arena waypoints to the existing controller's forward and left inputs.
use super::ai_controls::Intent;
use arena_core::route::{self, Driver, Handling, Routes};
use bevy::prelude::*;
use bevy_rapier3d::prelude::Velocity;

// The scripts and the engine have opposite Z axes.
const SCRIPT: Vec3 = Vec3::new(1., 1., -1.);
const STEPS_PER_TICK: usize = (route::TICK as f64 / crate::STEP) as usize;

pub(super) struct Follower {
    driver: Driver,
    steps: usize,
    intent: Option<Intent>,
    avoids_edge: bool,
}

impl Follower {
    pub(super) fn new(handling: Handling) -> Self {
        Self {
            driver: Driver::new(handling),
            steps: 0,
            intent: None,
            avoids_edge: false,
        }
    }

    pub(super) fn drive(
        &mut self,
        routes: &Routes,
        tabletop: bool,
        from: Vec3,
        destination: Option<Vec3>,
        forward: Vec2,
        velocity: Velocity,
    ) -> Option<Intent> {
        if self.steps > 0 {
            self.steps -= 1;
            return self
                .intent
                .filter(|_| self.avoids_edge || destination.is_some());
        }
        self.steps = STEPS_PER_TICK - 1;
        let speed = velocity.linear.xz().dot(forward);
        let turning = -velocity.angular.y;
        let edge = routes.edge.filter(|_| tabletop);
        let at = from.xz() * SCRIPT.xz();
        let nose = forward * SCRIPT.xz();
        let near = edge.is_some_and(|edge| edge.near(at, nose * speed));
        let radius = self.driver.handling.radius;
        let mut charging = false;
        let drive = if let Some(edge) = edge.filter(|_| self.avoids_edge) {
            Some(edge.avoid(at, nose))
        } else {
            destination.and_then(|end| {
                let next = routes.next(from * SCRIPT, end * SCRIPT, radius)? * SCRIPT.xz();
                let aim = forward.angle_to(end.xz() - from.xz());
                charging = (from.distance(end) < 3. || aim.abs() <= 0.35)
                    && routes.clear(from * SCRIPT, end * SCRIPT, radius);
                if charging {
                    return Some((1., aim));
                }
                let way = next - from.xz();
                let heading = forward.angle_to(way);
                Some((self.driver.throttle(way.length(), heading, speed), heading))
            })
        };
        self.intent = drive.map(|(forward, heading)| {
            let mut turn = self.driver.turn(heading, turning);
            // On our tyres a powered robot can keep spinning with the steering released.
            let excess = turning.abs() / self.driver.handling.turn_speed - 1.;
            if excess > 0. {
                turn = -turning.signum() * excess.min(1.);
            }
            Intent {
                forward,
                turn: -turn,
                fire: false,
            }
        });
        if self.driver.thinks(near && charging) {
            self.avoids_edge = near;
            self.intent = self.intent.map(|_| Intent::default());
        }
        self.intent
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arena_core::route::Detour;

    #[test]
    fn steers_against_excess_spin_even_when_aimed_at_a_clear_target() {
        let handling = Handling::default();
        let mut follower = Follower::new(handling);
        let routes = Routes::default();
        let mut drive = || {
            follower
                .drive(
                    &routes,
                    false,
                    Vec3::ZERO,
                    Some(Vec3::X * 10.),
                    Vec2::X,
                    Velocity {
                        angular: Vec3::Y * (1.5 * handling.turn_speed),
                        ..default()
                    },
                )
                .unwrap()
        };
        for _ in 0..STEPS_PER_TICK {
            drive();
        }
        let intent = drive();
        assert_eq!((intent.forward, intent.turn), (1., -0.5));
    }

    #[test]
    fn aims_for_the_near_end_of_the_bridge_and_holds_that_input_for_one_tick() {
        let routes = Routes {
            detour: Detour::Bridge,
            lines: vec![[Vec2::new(-3., -10.), Vec2::new(-3., 10.)]],
            ..default()
        };
        let mut follower = Follower::new(Handling::default());
        let mut drive = |z| {
            follower
                .drive(
                    &routes,
                    false,
                    Vec3::new(-9., 0., z),
                    Some(Vec3::new(9., 0., z)),
                    Vec2::X,
                    Velocity::zero(),
                )
                .unwrap()
        };
        for _ in 0..15 {
            let intent = drive(3.);
            assert_eq!((intent.forward, intent.turn), (0., 0.));
        }
        let left = drive(3.);
        assert!(left.turn > 0. && left.forward > 0. && left.forward < 1.);
        for _ in 1..15 {
            assert_eq!(drive(-3.).turn, left.turn);
        }
        assert!(drive(-3.).turn < 0.);
    }
}
