use crate::battle::{
    ai_tactics::{Decision, HillPlan, Tactic, World, steer},
    arena::Zone,
};
use bevy::prelude::{
    App, Commands, FixedPreUpdate, IntoScheduleConfigs, Vec2, not, resource_exists,
};

pub(super) const ID: &str = "hill-recovery";

pub(super) fn add(app: &mut App) {
    app.add_systems(
        FixedPreUpdate,
        (
            super::while_on(ID, install.run_if(not(resource_exists::<HillPlan>))),
            (|mut commands: Commands| commands.remove_resource::<HillPlan>())
                .run_if(resource_exists::<HillPlan>)
                .run_if(not(super::on(ID))),
        ),
    );
}

fn install(mut commands: Commands) {
    commands.insert_resource(HillPlan {
        bounds: Zone::reach,
        hold,
    });
}

fn hold(
    world: &World<'_>,
    target: Option<u32>,
    recovering: bool,
    elapsed: &mut f32,
    dt: f32,
) -> Option<Decision> {
    let me = world.me;
    let heading = Vec2::from_array(me.forward).normalize_or_zero();
    if world.counting_out {
        // Resume the same two-second stroke if a warning is interrupted.
        let wanted = if *elapsed < 2. { -heading } else { heading }.to_array();
        *elapsed = (*elapsed + dt) % 4.;
        let way = steer(world, wanted, None);
        return Some(Decision {
            target,
            tactic: Tactic::Unstuck,
            direction: if way == [0.; 2] { wanted } else { way },
        });
    }
    if recovering || target.is_some() {
        return None;
    }
    let hill = world.objective?;
    let position = Vec2::from_array(me.position);
    let center = (Vec2::from_array(hill.min) + Vec2::from_array(hill.max)) * 0.5;
    let to_center = center - position;
    if to_center.length() > 2. {
        let wanted = to_center.normalize_or_zero();
        let direction = steer(world, wanted.to_array(), Some(hill));
        let tactic = if wanted.dot(Vec2::from_array(direction)) < 0.98 {
            Tactic::Avoid
        } else {
            Tactic::Attack
        };
        return Some(Decision {
            target,
            tactic,
            direction,
        });
    }
    let enemy = world
        .robots
        .iter()
        .filter(|r| r.side != me.side && r.alive)
        .map(|r| Vec2::from_array(r.position) - position)
        .filter(|v| v.is_finite())
        .min_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))?
        .normalize_or_zero();
    (enemy != Vec2::ZERO && heading.dot(enemy) < 0.3_f32.cos()).then_some(Decision {
        target,
        tactic: Tactic::Face,
        direction: enemy.to_array(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Options,
        battle::ai_tactics::{
            Hazard, Rect, Tactics,
            tests::{robot, world},
        },
        settings::EngineSettings,
    };

    #[test]
    fn switching_off_restores_the_idle_hill_holder() {
        let mut app = App::new();
        app.init_resource::<Options>()
            .init_resource::<EngineSettings>();
        add(&mut app);
        let mut ai = Tactics::new(0);
        let mut w = world(robot(0, 0, 0., 0.), &[], &[], &[]);
        w.objective = Some(Rect {
            min: [-2., -2.],
            max: [2., 2.],
        });
        w.counting_out = true;
        let mut step = |app: &mut App| {
            app.world_mut().run_schedule(FixedPreUpdate);
            w.hold = app.world().get_resource::<HillPlan>().map(|p| p.hold);
            ai.decide(&w, 0.125)
        };
        assert_eq!(step(&mut app).tactic, Tactic::Idle);
        app.world_mut()
            .resource_mut::<EngineSettings>()
            .plugins
            .insert(ID.into());
        assert_eq!(step(&mut app).tactic, Tactic::Unstuck);
        app.world_mut()
            .resource_mut::<EngineSettings>()
            .plugins
            .clear();
        assert_eq!(step(&mut app).tactic, Tactic::Idle);
    }

    #[test]
    fn hazards_take_priority_over_recovery() {
        let hazards = [Hazard {
            area: Rect {
                min: [0., -3.],
                max: [1., 3.],
            },
            dangerous: true,
        }];
        let mut w = world(robot(0, 0, 0.95, 0.), &[], &[], &hazards);
        w.objective = Some(Rect {
            min: [-1., -1.],
            max: [1., 1.],
        });
        w.hold = Some(hold);
        w.counting_out = true;
        assert_eq!(Tactics::new(0).decide(&w, 0.1).tactic, Tactic::Avoid);
    }
    #[test]
    fn hill_warning_resumes_the_stroke_even_with_an_opponent_and_no_clear_route() {
        let enemies = [robot(1, 1, 3.0, 0.0)];
        let walls = [
            Rect {
                min: [-3., 1.],
                max: [3., 1.2],
            },
            Rect {
                min: [-3., -1.2],
                max: [3., -1.],
            },
            Rect {
                min: [1., -3.],
                max: [1.2, 3.],
            },
            Rect {
                min: [-1.2, -3.],
                max: [-1., 3.],
            },
        ];
        let mut w = world(robot(0, 0, 0., 0.), &enemies, &walls, &[]);
        w.hold = Some(hold);
        w.objective = Some(Rect {
            min: [-2., -2.],
            max: [2., 2.],
        });
        assert_eq!(steer(&w, [-1., 0.], None), [0., 0.]);
        let mut ai = Tactics::new(0);
        for tick in 0..33 {
            if tick == 8 {
                w.counting_out = false;
                assert_ne!(ai.decide(&w, 0.125).tactic, Tactic::Unstuck);
            }
            w.counting_out = true;
            let d = ai.decide(&w, 0.125);
            assert_eq!(d.tactic, Tactic::Unstuck);
            assert_eq!(d.direction[0], if tick % 32 < 16 { -1. } else { 1. });
        }
    }

    #[test]
    fn hill_holder_moves_in_then_faces_the_nearest_enemy_until_warned() {
        let robots = [
            robot(1, 1, 0., -12.),
            robot(2, 0, 5., 0.),
            robot(3, 2, 0., 9.),
        ];
        let mut w = world(robot(0, 0, 2.3, 0.), &robots, &[], &[]);
        w.hold = Some(hold);
        w.objective = Some(Rect {
            min: [-2.5, -2.5],
            max: [2.5, 2.5],
        });
        let mut ai = Tactics::new(0);
        assert!(ai.decide(&w, 0.1).direction[0] < -0.99);
        w.me.position = [0., 0.];
        for _ in 0..40 {
            let d = ai.decide(&w, 0.1);
            assert_eq!((d.tactic, d.direction), (Tactic::Face, [0., 1.]));
        }
        w.me.forward = [0.25, 1.];
        assert_eq!(ai.decide(&w, 0.1).tactic, Tactic::Idle);
        w.counting_out = true;
        assert_eq!(ai.decide(&w, 0.1).tactic, Tactic::Unstuck);
        w.objective = None;
        assert_ne!(ai.decide(&w, 0.1).tactic, Tactic::Unstuck);
    }
}
