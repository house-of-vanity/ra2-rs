//! Counts out a robot that stays in one place, by the original's rule (0x4133d4 to 0x4134e6).
use bevy::prelude::Vec3;

const MOVEMENT_SQUARED: f32 = 2.;
const GRACE_SECONDS: u32 = 10;
const WARNING_SECONDS: u32 = 10;
const TICKS_PER_SECOND: u32 = (1.0 / crate::STEP) as u32;

#[derive(Clone, Copy, Default)]
pub(crate) struct Immobility {
    anchor: Vec3,
    ticks: u32,
}

impl Immobility {
    /// Returns (visible countdown, counted out).
    pub(super) fn advance(&mut self, position: Vec3) -> (u8, bool) {
        self.ticks += 1;
        // Looked at once a second, so what happens in between does not count.
        if self.ticks.is_multiple_of(TICKS_PER_SECOND)
            && self.anchor.distance_squared(position) > MOVEMENT_SQUARED
        {
            self.anchor = position;
            self.ticks = 0;
        }
        let seconds = self.ticks / TICKS_PER_SECOND;
        if seconds < GRACE_SECONDS {
            return (0, false);
        }
        let left = (GRACE_SECONDS + WARNING_SECONDS).saturating_sub(seconds);
        (left as u8, left == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battle::{Phase, Session, step};
    use crate::frontend::{Navigation, Page};
    use crate::gameplay::{RobotBody, RobotInstance};
    use arena_core::{health::PartHealth, match_rules::Mode};
    use bevy::prelude::*;
    use bevy_rapier3d::prelude::ReadWorldMassProperties;

    const START: Vec3 = Vec3::new(9., 0.4, -9.);

    #[test]
    fn a_creeping_robot_is_warned_after_ten_seconds_and_out_after_twenty() {
        let mut timer = Immobility::default();
        // The first second only finds out where the robot is.
        for tick in 1..=21 * TICKS_PER_SECOND {
            let second = tick / TICKS_PER_SECOND;
            let crept = Vec3::X * tick as f32 / TICKS_PER_SECOND as f32 * 0.07;
            let (warning, out) = timer.advance(START + crept);
            assert_eq!(warning, if second < 11 { 0 } else { (21 - second) as u8 });
            assert_eq!(out, second == 21);
        }
    }

    #[test]
    fn a_move_counts_from_1_42_m_in_any_direction_and_once_a_second() {
        let warned = || {
            let mut timer = Immobility::default();
            for _ in 0..12 * TICKS_PER_SECOND {
                timer.advance(START);
            }
            timer
        };
        let next_second = |mut timer: Immobility, position| {
            for _ in 1..TICKS_PER_SECOND {
                assert_eq!(timer.advance(position), (9, false));
            }
            timer.advance(position)
        };
        for direction in [Vec3::X, Vec3::NEG_Z, Vec3::Y, Vec3::ONE.normalize()] {
            assert_eq!(next_second(warned(), START + direction * 1.41), (8, false));
            assert_eq!(next_second(warned(), START + direction * 1.42), (0, false));
        }
        let exactly = START + Vec3::X + Vec3::Z;
        assert_eq!(next_second(warned(), exactly), (8, false));
        let mut there_and_back = warned();
        for _ in 1..TICKS_PER_SECOND {
            there_and_back.advance(START + Vec3::X * 3.);
        }
        assert_eq!(there_and_back.advance(START), (8, false));
    }

    fn at(center_of_mass: Vec3) -> ReadWorldMassProperties {
        ReadWorldMassProperties {
            center_of_mass,
            ..default()
        }
    }

    fn standing(mode: Mode) -> App {
        let mut document = arena_core::editor::Workshop::new().robot;
        let mut board = document.components[0].clone();
        board.class = "ControlBoard".into();
        document.components.push(board);
        let mut app = App::new();
        let mut session = Session {
            phase: Phase::Playing,
            mode,
            ..default()
        };
        for id in 1..=mode.slots() as u32 {
            let mut robot = RobotInstance::new(id, Entity::PLACEHOLDER, default());
            let body = (RobotBody, Transform::default(), at(START));
            robot.bodies.push(app.world_mut().spawn(body).id());
            robot.damage.health.parts =
                vec![PartHealth::new(100., true); document.components.len()];
            robot.document = Some(document.clone());
            session.robots.push(robot);
        }
        app.insert_resource(session)
            .insert_resource(Navigation {
                page: Page::Match,
                back: Page::Main,
            })
            .add_systems(Update, step);
        app
    }

    fn play(app: &mut App, seconds: u32) -> &Session {
        for _ in 0..seconds * TICKS_PER_SECOND {
            app.update();
        }
        app.world().resource::<Session>()
    }

    #[test]
    fn countout_resolves_a_match_after_pause_and_movement() {
        let mut app = standing(Mode::Deathmatch);
        assert_eq!(play(&mut app, 11).immobility_countdown, [10, 10, 0, 0]);
        app.world_mut().resource_mut::<Navigation>().page = Page::Pause;
        assert_eq!(play(&mut app, 30).immobility_countdown, [10, 10, 0, 0]);
        app.world_mut().resource_mut::<Navigation>().page = Page::Match;
        let moving = app.world().resource::<Session>().robots[0].bodies[0];
        app.world_mut()
            .entity_mut(moving)
            .insert(at(START + Vec3::X * 2.));
        assert_eq!(play(&mut app, 1).immobility_countdown, [0, 9, 0, 0]);
        assert_eq!(play(&mut app, 8).phase, Phase::Playing);
        let session = play(&mut app, 1);
        assert_eq!(session.phase, Phase::Finished(Some(0)));
        assert_eq!(session.counted_out, [false, true, false, false]);
        assert_eq!(app.world().resource::<Navigation>().page, Page::Results);
    }

    #[test]
    fn robots_that_all_stand_still_go_out_in_order_until_one_side_is_left() {
        for (mode, out, winners) in [
            (Mode::Deathmatch, [1, 0, 0, 0], [0, 1, 0, 0]),
            (Mode::BattleRoyal, [1, 1, 1, 0], [0, 0, 0, 1]),
            (Mode::Teams, [1, 1, 0, 0], [0, 0, 1, 1]),
            (Mode::TableTop, [1, 1, 1, 0], [0, 0, 0, 1]),
            (Mode::KingOfHill, [1, 1, 1, 0], [0, 0, 0, 1]),
        ] {
            let mut app = standing(mode);
            assert_eq!(play(&mut app, 20).counted_out, [false; 4]);
            let session = play(&mut app, 1);
            assert_eq!(session.counted_out, out.map(|n| n == 1), "{mode:?}");
            assert_eq!(session.eliminated, session.counted_out);
            assert_eq!(session.winners, winners.map(|n| n == 1), "{mode:?}");
        }
    }

    #[test]
    fn a_robot_that_fell_off_is_not_counted_out_as_well() {
        let mut app = standing(Mode::BattleRoyal);
        let fallen = app.world().resource::<Session>().robots[0].bodies[0];
        let mut pose = app.world_mut().get_mut::<Transform>(fallen).unwrap();
        pose.translation.y = -9.;
        assert_eq!(play(&mut app, 11).immobility_countdown, [0, 10, 10, 10]);
        let session = play(&mut app, 10);
        assert_eq!(session.eliminated, [true, true, true, false]);
        assert_eq!(session.counted_out, [false, true, true, false]);
    }

    #[test]
    fn a_destroyed_robot_on_a_tabletop_is_counted_out() {
        let mut app = standing(Mode::TableTop);
        let mut session = app.world_mut().resource_mut::<Session>();
        session.robots[0].damage.health.parts[0].current = 0.;
        assert_eq!(play(&mut app, 20).eliminated, [false; 4]);
        assert!(play(&mut app, 1).counted_out[0]);
    }

    #[test]
    #[ignore = "requires original Dementia (RA2_GAME_DIR)"]
    fn a_robot_on_its_back_is_counted_out() {
        use crate::garage::{Garage, tests::native_garage};

        let (mut app, _) = native_garage("AI/Team6/Bot1.bot");
        app.world_mut().resource_mut::<Garage>().instance.id = 1;
        app.update();
        let garage = &mut *app.world_mut().resource_mut::<Garage>();
        let empty = RobotInstance::new(0, garage.instance.context, default());
        let dementia = std::mem::replace(&mut garage.instance, empty);
        let start = *app.world().get::<Transform>(dementia.bodies[0]).unwrap();
        let over = Quat::from_rotation_z(3.);
        for &body in &dementia.bodies {
            let mut pose = app.world_mut().get_mut::<Transform>(body).unwrap();
            pose.translation =
                start.translation + Vec3::Y + over * (pose.translation - start.translation);
            pose.rotation = over * pose.rotation;
        }
        let mut session = standing(Mode::Deathmatch)
            .world_mut()
            .remove_resource::<Session>()
            .unwrap();
        session.context = dementia.context;
        session.robots[0] = dementia;
        let still = (RobotBody, Transform::default(), at(START));
        let still = app.world_mut().spawn(still).id();
        session.robots[1].bodies = vec![still];
        app.insert_resource(session)
            .add_systems(FixedPostUpdate, step);
        app.world_mut().resource_mut::<Navigation>().page = Page::Match;
        // The garage starts it beside the origin, so its first second already counts.
        assert_eq!(play(&mut app, 19).immobility_countdown, [1, 2, 0, 0]);
        let session = play(&mut app, 1);
        assert_eq!(session.counted_out, [true, false, false, false]);
        assert_eq!(session.phase, Phase::Finished(Some(1)));
    }
}
