//! A floating drive stick: the finger goes down anywhere in a zone and drags a vector.
//!
//! The vector is a *direction on the ground as seen through the camera*. [`drive`] turns it into
//! the two numbers the robot wiring understands (forward and turn), so the stick works the same
//! for every chassis: tank, skid-steer or car-like. Everything here is pure maths.

/// Fraction of the radius that is ignored, so a resting thumb does not drive.
pub const DEAD_ZONE: f32 = 0.12;
/// The target is "behind" the robot beyond this cosine and it then reverses instead of turning.
const REVERSE_ENTER: f32 = -0.55;
const REVERSE_LEAVE: f32 = -0.25;
/// How hard the robot steers per unit of sine of the heading error.
const TURN_GAIN: f32 = 2.4;
/// Minimum throttle that lets a car-like chassis (steering without differential drive) turn.
const STEERING_CREEP: f32 = 0.45;

/// One finger on the stick. Positions are window pixels (y down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stick {
    pub origin: [f32; 2],
    pub finger: [f32; 2],
    pub radius: f32,
}

impl Stick {
    pub fn new(at: [f32; 2], radius: f32) -> Self {
        Self {
            origin: at,
            finger: at,
            radius: radius.max(1.0),
        }
    }

    /// Moves the finger. Past the rim the origin follows, so the thumb never runs out of room.
    pub fn move_to(&mut self, p: [f32; 2]) {
        self.finger = p;
        let d = [p[0] - self.origin[0], p[1] - self.origin[1]];
        let len = d[0].hypot(d[1]);
        if len > self.radius {
            let k = (len - self.radius) / len;
            self.origin = [self.origin[0] + d[0] * k, self.origin[1] + d[1] * k];
        }
    }

    /// Offset of the finger from the origin, clamped to the radius (for drawing).
    pub fn offset(&self) -> [f32; 2] {
        let d = [
            self.finger[0] - self.origin[0],
            self.finger[1] - self.origin[1],
        ];
        let len = d[0].hypot(d[1]);
        if len > self.radius {
            [d[0] / len * self.radius, d[1] / len * self.radius]
        } else {
            d
        }
    }

    /// Screen-space deflection: unit disk, +x right, +y down, dead zone removed and rescaled so
    /// the output grows smoothly from zero.
    pub fn deflection(&self) -> [f32; 2] {
        let o = self.offset();
        let len = o[0].hypot(o[1]) / self.radius;
        if len <= DEAD_ZONE {
            return [0.0, 0.0];
        }
        let scaled = ((len - DEAD_ZONE) / (1.0 - DEAD_ZONE)).clamp(0.0, 1.0);
        let k = scaled / len;
        [o[0] / self.radius * k, o[1] / self.radius * k]
    }
}

/// Ground directions (x, z) of the screen's right and up, from the camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Basis {
    pub right: [f32; 2],
    pub up: [f32; 2],
}

impl Basis {
    /// Screen deflection -> ground direction, magnitude preserved.
    pub fn ground(&self, v: [f32; 2]) -> [f32; 2] {
        // Screen y points down, the stick's "up" is the camera's up on the ground.
        let (x, up) = (v[0], -v[1]);
        [
            self.right[0] * x + self.up[0] * up,
            self.right[1] * x + self.up[1] * up,
        ]
    }

    /// Ground direction -> screen offset direction (for drawing the robot's heading).
    pub fn screen(&self, g: [f32; 2]) -> [f32; 2] {
        let x = g[0] * self.right[0] + g[1] * self.right[1];
        let up = g[0] * self.up[0] + g[1] * self.up[1];
        [x, -up]
    }
}

/// Persistent steering state (reversing has hysteresis so the robot does not flip-flop).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Steer {
    pub reversing: bool,
}

/// Forward and turn requests in -1..=1 (turn > 0 is left), as the wiring analysis expects.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Drive {
    pub forward: f32,
    pub turn: f32,
}

/// `nose` is the robot's forward direction on the ground, `want` the requested ground direction
/// (its length is the throttle). `steering` marks car-like chassis that cannot pivot in place.
pub fn drive(nose: [f32; 2], want: [f32; 2], steering: bool, state: &mut Steer) -> Drive {
    let throttle = want[0].hypot(want[1]).min(1.0);
    let nose_len = nose[0].hypot(nose[1]);
    if throttle < 1e-3 || nose_len < 1e-6 {
        state.reversing = false;
        return Drive::default();
    }
    let f = [nose[0] / nose_len, nose[1] / nose_len];
    let d = [want[0] / throttle.max(1e-6), want[1] / throttle.max(1e-6)];
    let d_len = d[0].hypot(d[1]);
    let d = [d[0] / d_len, d[1] / d_len];
    let cos = f[0] * d[0] + f[1] * d[1];
    // Positive when the target is to the robot's left (matches the wiring's turn sign).
    let sin = f[1] * d[0] - f[0] * d[1];

    if state.reversing {
        if cos > REVERSE_LEAVE {
            state.reversing = false;
        }
    } else if cos < REVERSE_ENTER {
        state.reversing = true;
    }

    if state.reversing {
        // Back up, steering the tail toward the target.
        return Drive {
            forward: -throttle * (0.5 + 0.5 * (-cos).clamp(0.0, 1.0)),
            turn: (-sin * TURN_GAIN).clamp(-1.0, 1.0),
        };
    }
    // Drive when roughly aligned, pivot when the target is off to the side.
    let alignment = ((cos - 0.15) / 0.7).clamp(0.0, 1.0);
    let mut forward = throttle * alignment;
    if steering {
        forward = forward.max(throttle * STEERING_CREEP);
    }
    Drive {
        forward,
        turn: (sin * TURN_GAIN).clamp(-1.0, 1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ground axes: +x right, +z toward the camera; "forward" of a robot facing away is -z.
    const NORTH: [f32; 2] = [0.0, -1.0];
    const TOP_DOWN: Basis = Basis {
        right: [1.0, 0.0],
        up: [0.0, -1.0],
    };

    #[test]
    fn the_dead_zone_ignores_a_resting_thumb_and_the_rim_saturates() {
        let mut s = Stick::new([100.0, 100.0], 80.0);
        s.move_to([105.0, 100.0]);
        assert_eq!(s.deflection(), [0.0, 0.0]);
        s.move_to([180.0, 100.0]);
        let d = s.deflection();
        assert!((d[0] - 1.0).abs() < 1e-4 && d[1].abs() < 1e-4, "{d:?}");
    }

    #[test]
    fn the_origin_follows_a_finger_dragged_past_the_rim() {
        let mut s = Stick::new([100.0, 100.0], 50.0);
        s.move_to([300.0, 100.0]);
        assert_eq!(s.origin, [250.0, 100.0]);
        assert_eq!(s.offset(), [50.0, 0.0]);
    }

    #[test]
    fn screen_up_maps_to_the_cameras_ground_direction_and_back() {
        let g = TOP_DOWN.ground([0.0, -1.0]);
        assert_eq!(g, [0.0, -1.0]);
        assert_eq!(TOP_DOWN.screen(g), [0.0, -1.0]);
        // Camera turned a quarter: its right is now ground +z.
        let b = Basis {
            right: [0.0, 1.0],
            up: [1.0, 0.0],
        };
        assert_eq!(b.ground([1.0, 0.0]), [0.0, 1.0]);
    }

    #[test]
    fn pushing_toward_the_nose_drives_straight() {
        let mut st = Steer::default();
        let d = drive(NORTH, [0.0, -1.0], false, &mut st);
        assert!(
            (d.forward - 1.0).abs() < 1e-5 && d.turn.abs() < 1e-5,
            "{d:?}"
        );
    }

    #[test]
    fn a_target_on_the_right_steers_right_and_on_the_left_steers_left() {
        let mut st = Steer::default();
        // Facing -z, +x is to the right: turn must be negative (positive = left).
        assert!(drive(NORTH, [1.0, 0.0], false, &mut st).turn < -0.9);
        assert!(drive(NORTH, [-1.0, 0.0], false, &mut st).turn > 0.9);
    }

    #[test]
    fn a_target_beside_the_robot_pivots_in_place_unless_it_steers_like_a_car() {
        let mut st = Steer::default();
        let tank = drive(NORTH, [1.0, 0.0], false, &mut st);
        assert_eq!(tank.forward, 0.0);
        let car = drive(NORTH, [1.0, 0.0], true, &mut st);
        assert!(car.forward > 0.4);
    }

    #[test]
    fn a_target_behind_reverses_with_hysteresis_and_steers_the_tail() {
        let mut st = Steer::default();
        let back = drive(NORTH, [0.1, 1.0], false, &mut st);
        assert!(st.reversing && back.forward < -0.5);
        // Tail swings toward the target on the right: robot turns left while backing.
        assert!(back.turn > 0.0);
        // Still reversing just inside the hysteresis band, then driving once clearly forward.
        let band = drive(NORTH, [0.9, 0.5], false, &mut st);
        assert!(st.reversing && band.forward < 0.0);
        drive(NORTH, [0.0, -1.0], false, &mut st);
        assert!(!st.reversing);
    }

    #[test]
    fn throttle_scales_the_forward_request_and_no_input_stops() {
        let mut st = Steer::default();
        assert!((drive(NORTH, [0.0, -0.4], false, &mut st).forward - 0.4).abs() < 1e-5);
        assert_eq!(drive(NORTH, [0.0, 0.0], false, &mut st), Drive::default());
    }
}
