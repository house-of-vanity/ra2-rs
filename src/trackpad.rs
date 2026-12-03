//! Mac trackpad multitouch: raw finger positions (the same data the phone gives) so a pinch and
//! an orbit can happen in one gesture. macOS never delivers scroll and magnify events together,
//! so the editor derives pan, zoom and twist from the touches themselves.
use std::sync::Mutex;

/// Motion accumulated since the last [`take`]; pan is in right-drag pixels, zoom in wheel
/// lines, twist in radians (counter-clockwise positive).
#[derive(Default, Clone, Copy)]
pub(crate) struct Pad {
    pub pan: [f32; 2],
    pub zoom: f32,
    pub twist: f32,
    /// Two or more fingers are down: the OS scroll/pinch/rotate events duplicate this motion.
    pub touching: bool,
}

#[derive(Default)]
struct Shared {
    pad: Pad,
    /// Finger count, centroid, spread and angle of the previous sample.
    last: Option<(usize, [f32; 2], f32, f32)>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    pad: Pad {
        pan: [0.; 2],
        zoom: 0.,
        twist: 0.,
        touching: false,
    },
    last: None,
});

/// Pad pixels per full trackpad width, equivalent to a right-button drag.
const ORBIT_PER_PAD: f32 = 700.0;
/// Wheel lines per unit of relative spread change (as the phone's pinch).
const ZOOM_GAIN: f32 = 20.0;
/// Trackpad width / height, so a diagonal measures the same in both axes.
const ASPECT: f32 = 1.6;

pub(crate) fn take() -> Pad {
    let mut s = SHARED.lock().unwrap();
    let pad = s.pad;
    s.pad = Pad {
        touching: pad.touching,
        ..Pad::default()
    };
    pad
}

/// Folds one set of finger positions (normalised 0..1, y up) into the shared motion.
fn sample(points: &[[f32; 2]]) {
    let mut s = SHARED.lock().unwrap();
    if points.len() < 2 {
        s.last = None;
        s.pad.touching = false;
        return;
    }
    let n = points.len() as f32;
    let centroid = points
        .iter()
        .fold([0.; 2], |a, p| [a[0] + p[0] / n, a[1] + p[1] / n]);
    let (mut spread, mut angle) = (0f32, 0f32);
    for (i, a) in points.iter().enumerate() {
        for b in &points[i + 1..] {
            let (dx, dy) = ((b[0] - a[0]) * ASPECT, b[1] - a[1]);
            let d = dx.hypot(dy);
            if d > spread {
                (spread, angle) = (d, dy.atan2(dx));
            }
        }
    }
    if let Some((count, c, sp, an)) = s.last
        && count == points.len()
    {
        s.pad.pan[0] += (centroid[0] - c[0]) * ORBIT_PER_PAD;
        s.pad.pan[1] -= (centroid[1] - c[1]) * ORBIT_PER_PAD;
        if sp > 0.02 {
            s.pad.zoom += (spread / sp - 1.0) * ZOOM_GAIN;
        }
        // The farthest pair may swap between samples: wrap to the shortest turn.
        let turn = (angle - an + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        s.pad.twist += turn;
    }
    s.pad.touching = true;
    s.last = Some((points.len(), centroid, spread, angle));
}

#[cfg(target_os = "macos")]
pub(crate) struct TrackpadPlugin;

#[cfg(target_os = "macos")]
impl bevy::prelude::Plugin for TrackpadPlugin {
    fn build(&self, app: &mut bevy::prelude::App) {
        app.add_systems(bevy::prelude::Update, enable);
    }
}

/// Asks the window's view for raw touches and listens for them (once the window exists).
#[cfg(target_os = "macos")]
fn enable(_: bevy::ecs::system::NonSendMarker, mut done: bevy::prelude::Local<bool>) {
    use block2::RcBlock;
    use objc2_app_kit::{NSApplication, NSEvent, NSEventMask, NSTouchPhase, NSTouchTypeMask};
    use objc2_foundation::MainThreadMarker;
    use std::ptr::NonNull;

    if *done {
        return;
    }
    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    let application = NSApplication::sharedApplication(main_thread);
    let Some(view) = application
        .mainWindow()
        .or_else(|| application.keyWindow())
        .and_then(|w| w.contentView())
    else {
        return;
    };
    view.setAllowedTouchTypes(NSTouchTypeMask::Indirect);
    let handler = RcBlock::new(|event: NonNull<NSEvent>| -> *mut NSEvent {
        // SAFETY: AppKit passes a live event for the duration of the callback.
        let touches =
            unsafe { event.as_ref() }.touchesMatchingPhase_inView(NSTouchPhase::Touching, None);
        let points: Vec<[f32; 2]> = touches
            .to_vec()
            .iter()
            .map(|t| {
                let p = t.normalizedPosition();
                [p.x as f32, p.y as f32]
            })
            .collect();
        sample(&points);
        event.as_ptr()
    });
    // SAFETY: the handler returns the event it was given.
    unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::Gesture, &handler)
    };
    *done = true;
}
