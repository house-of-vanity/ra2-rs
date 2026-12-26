use crate::battle::{DrivePriority, Session};
use bevy::prelude::*;

pub(super) const ID: &str = "countout-drive";

pub(super) fn add(app: &mut App) {
    app.init_resource::<DrivePriority>()
        .add_systems(FixedFirst, |mut priority: ResMut<DrivePriority>| {
            *priority = default();
        })
        .add_systems(FixedPreUpdate, super::while_on(ID, drive));
}

fn drive(session: Res<Session>, mut priority: ResMut<DrivePriority>) {
    priority.0 = session.immobility_countdown.map(|seconds| seconds > 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Options, settings::EngineSettings};

    #[test]
    fn only_warned_slots_override_the_pause_and_only_while_enabled() {
        let mut app = App::new();
        app.init_resource::<Options>()
            .init_resource::<EngineSettings>()
            .insert_resource(Session {
                immobility_countdown: [0, 8, 0, 1],
                ..default()
            });
        add(&mut app);
        let world = app.world_mut();
        let step = |world: &mut World| {
            world.run_schedule(FixedFirst);
            world.run_schedule(FixedPreUpdate);
            world.resource::<DrivePriority>().0
        };
        assert_eq!(step(world), [false; 4]);
        world
            .resource_mut::<EngineSettings>()
            .plugins
            .insert(ID.into());
        assert_eq!(step(world), [false, true, false, true]);
        world.resource_mut::<Session>().immobility_countdown[1] = 0;
        assert_eq!(step(world), [false, false, false, true]);
        world.resource_mut::<EngineSettings>().plugins.clear();
        assert_eq!(step(world), [false; 4]);
    }
}
