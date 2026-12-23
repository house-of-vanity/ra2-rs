//! Match camera hotkeys, the arena's own cameras, and occlusion around the shared follow rig.
use super::*;
use crate::gameplay::camera::focus;
use arena_core::camera::View;

/// Text for the native camera name box.
pub(super) fn label(s: &Session) -> &str {
    if matches!(s.phase, Phase::Introduction(_)) {
        return "Arena Introduction";
    }
    match s.cameras.view() {
        View::Player => s.follow.mode.label(),
        View::Static(c) => &c.name,
        View::Watch(c) => &c.name,
    }
}

/// F2 returns to the orbit camera, then toggles it with the automatic one.
/// F3 and F4 cycle the arena's static and watch cameras.
fn hotkeys(s: &mut Session, keys: &ButtonInput<KeyCode>) {
    if keys.just_pressed(KeyCode::F2) {
        if s.cameras.view() == View::Player {
            s.follow.cycle();
        } else {
            s.cameras.player();
            s.follow.select_player();
        }
        s.revision += 1;
    }
    if keys.just_pressed(KeyCode::F3) {
        s.cameras.next_static();
        s.revision += 1;
    }
    if keys.just_pressed(KeyCode::F4) {
        s.cameras.next_watch();
        s.revision += 1;
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn update(
    mut s: ResMut<Session>,
    nav: Res<Navigation>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<bevy::input::mouse::AccumulatedMouseMotion>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut wheel: MessageReader<bevy::input::mouse::MouseWheel>,
    time: Res<Time>,
    mut cameras: Query<(&Camera, &mut Transform, &mut Projection), With<MatchCamera>>,
    poses: Query<(&Transform, &Velocity), (With<RobotBody>, Without<MatchCamera>)>,
    context: ReadRapierContext<With<MatchContext>>,
) {
    if let Phase::Introduction(age) = s.phase {
        wheel.clear();
        if let Some((position, rotation, fov)) = s.presentation.camera(age)
            && let Ok((camera, mut pose, mut projection)) = cameras.get_mut(s.camera)
            && camera.is_active
        {
            *pose = Transform::from_translation(position).with_rotation(rotation);
            if let Projection::Perspective(p) = &mut *projection {
                p.fov = fov;
            }
        }
        return;
    }
    if nav.page == Page::Match {
        hotkeys(&mut s, &keys);
    }
    if nav.page == Page::Match && s.cameras.view() == View::Player {
        if buttons.pressed(MouseButton::Right) {
            s.follow.orbit(mouse.delta);
        }
        for e in wheel.read() {
            s.follow.zoom(e.y);
        }
    } else {
        wheel.clear();
    }
    let robot = s
        .local_robot()
        .and_then(|r| poses.get(*r.bodies.first()?).ok());
    let shot = match s.cameras.view() {
        View::Player => None,
        View::Static(c) => Some((
            Transform::from_translation(c.position).with_rotation(c.rotation),
            c.fov,
        )),
        View::Watch(c) => {
            let Some((robot, _)) = robot else { return };
            let target = focus(robot);
            Some((
                Transform::from_translation(c.position).looking_at(target, Vec3::Y),
                c.fov_at(c.position.distance(target)),
            ))
        }
    };
    if let Some((next, fov)) = shot {
        if let Ok((camera, mut pose, mut projection)) = cameras.get_mut(s.camera)
            && camera.is_active
        {
            *pose = next;
            if let Projection::Perspective(p) = &mut *projection {
                p.fov = fov;
            }
        }
        return;
    }
    if let Some((p, v)) = robot
        && let Ok((camera, mut camera_pose, mut projection)) = cameras.get_mut(s.camera)
        && camera.is_active
    {
        if let Projection::Perspective(p) = &mut *projection {
            p.fov = std::f32::consts::FRAC_PI_4;
        }
        let dt = if nav.page == Page::Match {
            time.delta_secs()
        } else {
            0.
        };
        let frame = s.follow.sample(p, v.linear, dt);
        let focus = frame.focus;
        let context = context.single().ok();
        let clip = |eye: Vec3| {
            let eye = if let Some((min, max)) = s.arena_state.bounds {
                Vec3::new(
                    eye.x.clamp(min.x + 0.25, max.x - 0.25),
                    eye.y,
                    eye.z.clamp(min.z + 0.25, max.z - 0.25),
                )
            } else {
                eye
            };
            let offset = eye - focus;
            let direction = offset.normalize_or_zero();
            let mut distance = offset.length();
            if let Some(context) = &context
                && let Some((_, hit)) = context.cast_ray(
                    focus,
                    direction,
                    distance,
                    true,
                    QueryFilter::default()
                        .exclude_sensors()
                        .groups(CollisionGroups::new(Group::ALL, Group::GROUP_1)),
                )
            {
                distance = (hit - 0.25).max(0.2);
            }
            if let Some(shell) = &s.arena_state.camera_shell
                && let Some(hit) = shell.cast_ray(
                    Vec3::ZERO,
                    Quat::IDENTITY,
                    focus,
                    direction,
                    distance,
                    false,
                )
            {
                distance = (hit - 0.25).max(0.2);
            }
            focus + direction * distance
        };
        // Raise the boom at walls rather than forcing it into a close-up inside
        // the robot. Try a bounded number of BVH rays; never add world colliders.
        let mut best = focus + Vec3::Y * 0.2;
        let mut best_distance = 0.;
        for attempt in 0..5 {
            let pitch = (frame.pitch + attempt as f32 * 0.3).min(1.5);
            let eye = clip(frame.eye(pitch));
            let distance = eye.distance(focus);
            if distance > best_distance {
                best = eye;
                best_distance = distance;
            }
            if distance >= frame.distance * 0.9 {
                break;
            }
        }
        *camera_pose = Transform::from_translation(best).looking_at(focus, Vec3::Y);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arena_core::camera::{ArenaCameras, Selector, StaticCamera, WatchCamera};

    fn cameras() -> ArenaCameras {
        let fixed = |name: &str, x| StaticCamera {
            name: name.into(),
            position: Vec3::new(x, 20., 0.),
            rotation: arena_core::camera::rotation(1., x),
            fov: 0.7,
        };
        ArenaCameras {
            fixed: vec![fixed("Overhead", 1.), fixed("Side", 2.)],
            watch: vec![WatchCamera {
                name: "Pole".into(),
                position: Vec3::new(0., 0.45, 0.),
                distance: [5., 15.],
                fov: [1., 0.5],
            }],
        }
    }

    struct Match {
        app: App,
        camera: Entity,
        body: Entity,
    }
    impl Match {
        fn new() -> Self {
            let mut app = App::new();
            let camera = app
                .world_mut()
                .spawn((
                    MatchCamera,
                    Camera::default(),
                    Transform::default(),
                    Projection::Perspective(default()),
                ))
                .id();
            let body = app
                .world_mut()
                .spawn((
                    RobotBody,
                    Transform::from_xyz(10., 0., 0.),
                    Velocity::zero(),
                ))
                .id();
            let mut robot = RobotInstance::new(1, Entity::PLACEHOLDER, default());
            robot.bodies.push(body);
            app.insert_resource(Session {
                camera,
                robots: vec![robot],
                cameras: Selector::new(cameras()),
                phase: Phase::Playing,
                ..default()
            })
            .insert_resource(Navigation {
                page: Page::Match,
                back: Page::Main,
            })
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<bevy::input::mouse::AccumulatedMouseMotion>()
            .init_resource::<Time>()
            .add_message::<bevy::input::mouse::MouseWheel>()
            .add_systems(Update, update);
            Self { app, camera, body }
        }
        fn press(&mut self, key: KeyCode) -> String {
            self.app
                .world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(key);
            self.app.update();
            let mut keys = self.app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.release(key);
            keys.clear();
            label(self.app.world().resource::<Session>()).into()
        }
        fn pose(&self) -> Transform {
            *self.app.world().get::<Transform>(self.camera).unwrap()
        }
        fn fov(&self) -> f32 {
            match self.app.world().get::<Projection>(self.camera).unwrap() {
                Projection::Perspective(p) => p.fov,
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn hotkeys_cycle_each_kind_of_camera_and_name_it() {
        let mut m = Match::new();
        use KeyCode::*;
        for (key, name) in [
            (F2, "Player Camera"),
            (F2, "Automatic Camera"),
            (F3, "Overhead"),
            (F3, "Side"),
            (F4, "Pole"),
            (F4, "Pole"),
            (F3, "Overhead"),
            (F2, "Player Camera"),
            (F3, "Side"),
        ] {
            assert_eq!(m.press(key), name, "{key:?}");
        }
        assert_eq!(m.pose().translation, Vec3::new(2., 20., 0.));
        assert_eq!(m.fov(), 0.7);
        assert_eq!(m.press(F2), "Player Camera");
        assert_eq!(m.fov(), std::f32::consts::FRAC_PI_4);
    }

    #[test]
    fn watch_camera_stays_put_while_it_turns_and_zooms_after_the_robot() {
        let mut m = Match::new();
        m.press(KeyCode::F4);
        assert_eq!(m.pose().translation, Vec3::new(0., 0.45, 0.));
        assert!(m.pose().forward().abs_diff_eq(Vec3::X, 1e-5));
        assert!((m.fov() - 0.75).abs() < 1e-5);
        m.app
            .world_mut()
            .get_mut::<Transform>(m.body)
            .unwrap()
            .translation = Vec3::new(0., 0., 20.);
        m.app.update();
        assert_eq!(m.pose().translation, Vec3::new(0., 0.45, 0.));
        assert!(m.pose().forward().abs_diff_eq(Vec3::Z, 1e-5));
        assert!((m.fov() - 0.5).abs() < 1e-5);
    }

    #[test]
    fn camera_keys_are_ignored_outside_play() {
        let mut m = Match::new();
        m.app.world_mut().resource_mut::<Navigation>().page = Page::Pause;
        assert_eq!(m.press(KeyCode::F3), "Automatic Camera");
        m.app.world_mut().resource_mut::<Navigation>().page = Page::Match;
        m.app.world_mut().resource_mut::<Session>().phase = Phase::Introduction(0.);
        assert_eq!(m.press(KeyCode::F3), "Arena Introduction");
        m.app.world_mut().resource_mut::<Session>().phase = Phase::Countdown(3.);
        assert_eq!(m.press(KeyCode::F3), "Overhead");
    }
}
