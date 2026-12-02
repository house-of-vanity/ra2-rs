use super::{Drawing, Editor, Ink, View, hull};
use bevy::prelude::*;
use ra2_formats::components::normalize;
use std::collections::BTreeMap;

pub(super) fn clearance(
    d: &mut Drawing,
    frame: Frame,
    floor: &[Vec3],
    right: Vec3,
    slice: Option<(Rect, &Image)>,
) {
    let outline: Vec<_> = floor
        .iter()
        .map(|&v| frame.map(project(v, right, true)))
        .collect();
    d.fill(&outline, [53, 61, 64, 248]);
    if let Some((area, image)) = slice {
        let across = right.xz().normalize_or_zero();
        let down = Vec2::new(-across.y, across.x);
        d.slice(frame.viewport, image, |pixel| {
            let p = frame.center + (pixel - frame.viewport.center()) / frame.scale;
            (across * p.x + down * p.y - area.min) / area.size()
        });
    }
    d.outline(&outline, 0.65, [148, 166, 169, 205]);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Variant(u32);

impl Variant {
    pub(super) fn new(
        definition: &str,
        class: &str,
        settings: Option<&BTreeMap<String, String>>,
    ) -> Self {
        // Hash only the catalog variant and its tuning. Position and BOT index never affect the ink.
        let mut hash = 2166136261_u32;
        let mut mix = |bytes: &[u8]| {
            for b in bytes.iter().copied().chain([0xff]) {
                hash = (hash ^ u32::from(b)).wrapping_mul(16777619);
            }
        };
        mix(normalize(definition).as_bytes());
        if class == "BurstMotor" {
            for (key, default) in [("start_angle", 0.0_f32), ("stop_angle", 2.4)] {
                let value = settings
                    .and_then(|s| s.get(key))
                    .and_then(|s| s.parse::<f32>().ok())
                    .unwrap_or(default);
                mix(&(if value == 0. { 0. } else { value }).to_le_bytes());
            }
        } else if class == "SmartZone" {
            mix(settings
                .and_then(|s| s.get("zone"))
                .map_or("Zone", String::as_str)
                .as_bytes());
        }
        Self(hash)
    }

    pub(super) fn ink(self, alpha: u8) -> Ink {
        let hue = ((self.0 ^ (self.0 >> 16)) % 360) as f32;
        let rgb: Srgba = Hsla::new(hue, 0.46, 0.69, 1.).into();
        [
            (rgb.red * 255.) as u8,
            (rgb.green * 255.) as u8,
            (rgb.blue * 255.) as u8,
            alpha,
        ]
    }
}

struct Part {
    ring: [Vec<Vec2>; 2],
    center: Vec3,
    carried: bool,
    kind: Variant,
}

#[derive(Default)]
pub(in crate::editor) struct Layout {
    stamp: Option<(u64, Option<usize>, [Vec3; 2], Mat4)>,
    parts: Vec<Part>,
    installed: [Rect; 2],
}

#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub viewport: Rect,
    center: Vec2,
    scale: f32,
}

impl Frame {
    pub fn map(&self, p: Vec2) -> Vec2 {
        self.viewport.center() + (p - self.center) * self.scale
    }
}

/// Chassis-local views: nose up in plan, nose right in profile.
pub(super) fn diagram_axes(heading: f32) -> [Vec3; 2] {
    let orientation = Quat::from_rotation_y(-heading);
    [orientation * Vec3::X, orientation * Vec3::NEG_Z]
}

pub(super) fn project(p: Vec3, right: Vec3, top: bool) -> Vec2 {
    Vec2::new(
        p.dot(right),
        if top {
            p.dot(right.cross(Vec3::Y))
        } else {
            -p.y
        },
    )
}

impl Layout {
    pub(super) fn prepare(&mut self, editor: &Editor, view: &View, axes: [Vec3; 2], pose: Mat4) {
        let Some(assembly) = &view.assembly else {
            *self = Self::default();
            return;
        };
        let mut rotation = if editor.moving.is_some() {
            pose
        } else {
            Mat4::IDENTITY
        };
        rotation.w_axis = Vec4::W;
        let stamp = (editor.document.revision, editor.moving, axes, rotation);
        if self.stamp == Some(stamp) {
            return;
        }
        self.parts.clear();
        self.installed = [Rect::EMPTY; 2];
        let delta = editor
            .moving
            .and_then(|i| assembly.parts.get(i))
            .map(|p| rotation * p.transform.inverse());
        for p in assembly
            .parts
            .iter()
            .filter(|p| p.visible && p.component != 0)
        {
            let Some(model) = view.models.get(&p.model) else {
                continue;
            };
            // Only the saved assembly frames the map, including the original
            // position of the moving part and its children until the edit commits.
            for v in model
                .objects
                .iter()
                .filter(|o| o.visible)
                .flat_map(|o| o.positions())
            {
                let at = p.transform.transform_point3(v);
                for (i, &axis) in axes.iter().enumerate() {
                    self.installed[i] = self.installed[i].union_point(project(at, axis, i == 0));
                }
            }
            if Some(p.component) == editor.moving {
                continue;
            }
            let carried = editor.moving_contains(p.component);
            let world = if carried {
                delta.unwrap_or(Mat4::IDENTITY) * p.transform
            } else {
                p.transform
            };
            let vertices: Vec<_> = model
                .objects
                .iter()
                .filter(|o| o.visible)
                .flat_map(|o| o.positions())
                .map(|v| world.transform_point3(v))
                .collect();
            if vertices.is_empty() {
                continue;
            }
            let bounds = vertices.iter().fold(
                (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
                |(lo, hi), &v| (lo.min(v), hi.max(v)),
            );
            let component = &editor.document.robot.components[p.component];
            self.parts.push(Part {
                ring: [true, false].map(|top| {
                    hull(
                        vertices
                            .iter()
                            .map(|&v| project(v, axes[usize::from(!top)], top))
                            .collect(),
                    )
                }),
                center: (bounds.0 + bounds.1) * 0.5,
                carried,
                kind: Variant::new(
                    &component.definition,
                    &component.class,
                    Some(&component.settings),
                ),
            });
        }
        self.stamp = Some(stamp);
    }

    pub(super) fn frame(&self, viewport: Rect, shell: &[Vec3], right: Vec3, top: bool) -> Frame {
        let mut bounds = self.installed[usize::from(!top)];
        let (mut lo, mut hi) = (shell[0], shell[0]);
        for &p in shell {
            lo = lo.min(p);
            hi = hi.max(p);
            bounds = bounds.union_point(project(p, right, top));
        }
        let center = project((lo + hi) * 0.5, right, top);
        let half = (center - bounds.min)
            .max(bounds.max - center)
            .max(Vec2::splat(0.001));
        let scale = ((viewport.size() * 0.5 - 1.5) / half).min_element();
        Frame {
            viewport,
            center,
            scale,
        }
    }

    pub(super) fn paint(
        &self,
        d: &mut Drawing,
        right: Vec3,
        top: bool,
        translation: Vec3,
        selected: Option<Variant>,
        active_center: Vec3,
        map: impl Fn(Vec2) -> Vec2,
    ) {
        let mut layers: Vec<_> = self.parts.iter().collect();
        let center = |p: &Part| p.center + if p.carried { translation } else { Vec3::ZERO };
        let front = if top { Vec3::Y } else { right.cross(Vec3::Y) };
        layers.sort_by(|a, b| center(a).dot(front).total_cmp(&center(b).dot(front)));
        for p in layers {
            let offset = if p.carried {
                project(translation, right, top)
            } else {
                Vec2::ZERO
            };
            let ring: Vec<_> = p.ring[usize::from(!top)]
                .iter()
                .map(|&v| map(v + offset))
                .collect();
            let matched = Some(p.kind) == selected;
            d.fill(&ring, p.kind.ink(if matched { 108 } else { 51 }));
            d.outline(
                &ring,
                if matched { 0.8 } else { 0.5 },
                p.kind.ink(if matched { 231 } else { 148 }),
            );
            if top && matched {
                let c = map(project(center(p), right, true));
                d.stroke(c, c, 1.65, p.kind.ink(230));
            }
        }
        if !top {
            return;
        }
        let Some(selected) = selected else { return };
        let a = map(project(active_center, right, true));
        // One nearest reference per chassis axis, even if a robot has many identical motors.
        for axis in [Vec3::X, Vec3::Z] {
            let dir = project(axis, right, true).normalize_or_zero();
            let neighbor = self
                .parts
                .iter()
                .filter(|p| p.kind == selected && !p.carried)
                .map(|p| map(project(center(p), right, true)) - a)
                .filter(|v| v.perp_dot(dir).abs() <= 1.1 && v.dot(dir).abs() >= 5.)
                .min_by(|p, q| p.length_squared().total_cmp(&q.length_squared()));
            if let Some(v) = neighbor {
                let len = v.length();
                let direction = v / len;
                let mut t = 2.;
                while t < len - 2. {
                    d.stroke(
                        a + direction * t,
                        a + direction * (t + 2.).min(len - 1.),
                        0.55,
                        selected.ink(198),
                    );
                    t += 4.;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distant_preview_cannot_move_the_chassis_or_draw_into_the_other_pane() {
        let viewport = Rect::new(8., 10., 78., 80.);
        let base = [
            Vec3::new(0.1, 0., 0.2),
            Vec3::new(0.9, 0., 0.2),
            Vec3::new(0.9, 0., 0.8),
            Vec3::new(0.1, 0., 0.8),
        ];
        let shell: Vec<_> = base
            .into_iter()
            .chain(base.map(|p| p + Vec3::Y * 0.4))
            .collect();
        let layout = Layout {
            installed: [Rect::new(-0.2, -0.5, 1.3, 1.); 2],
            ..Default::default()
        };
        for top in [true, false] {
            let frame = layout.frame(viewport, &shell, Vec3::X, top);
            assert!(
                frame
                    .map(project(Vec3::new(0.5, 0.2, 0.5), Vec3::X, top))
                    .abs_diff_eq(viewport.center(), 1e-5)
            );
            let render = |part: &[Vec3]| {
                let mut d = Drawing::with_scale(100, 100, 1.);
                d.clipped(viewport, |d| {
                    super::super::diagram(
                        d,
                        frame,
                        &shell,
                        part,
                        &[],
                        &layout,
                        Variant(0),
                        Vec3::ZERO,
                        part.first().copied().unwrap_or_default(),
                        Vec3::X,
                        top,
                        false,
                    )
                });
                d.pixels.rgba
            };
            let without = render(&[]);
            let distant = base.map(|p| p + Vec3::splat(4.));
            assert_eq!(render(&distant), without);
            let crossing = shell.iter().map(|p| *p + Vec3::X * 0.9).collect::<Vec<_>>();
            let rgba = render(&crossing);
            assert_ne!(rgba, without);
            for (i, pixel) in rgba.chunks_exact(4).enumerate() {
                if !viewport.contains(Vec2::new((i % 100) as f32 + 0.5, (i / 100) as f32 + 0.5)) {
                    assert_eq!(pixel[3], 0);
                }
            }
        }
    }

    #[test]
    fn diagrams_keep_the_nose_up_in_plan_and_right_in_profile() {
        for heading in [0., 0.67, -1.5, std::f32::consts::PI] {
            let nose = Quat::from_rotation_y(-heading) * Vec3::NEG_Z;
            let [plan, profile] = diagram_axes(heading);
            assert!(project(nose, plan, true).abs_diff_eq(Vec2::NEG_Y, 1e-5));
            assert!(project(nose, profile, false).abs_diff_eq(Vec2::X, 1e-5));
            assert_eq!(project(Vec3::Y, profile, false), Vec2::NEG_Y);
        }
    }

    #[test]
    fn variant_follows_tier_and_tuning_across_loads() {
        let base = Variant::new("Components\\Styles\\Burst.txt", "BurstMotor", None);
        let mut settings = BTreeMap::from([
            ("start_angle".into(), "-0.0".into()),
            ("stop_angle".into(), "2.400000".into()),
        ]);
        assert!(base == Variant::new("components/styles/burst.txt", "BurstMotor", Some(&settings)));
        settings.insert("stop_angle".into(), "1.2".into());
        assert!(base != Variant::new("components/styles/burst.txt", "BurstMotor", Some(&settings)));
        assert!(base != Variant::new("components/styles/burst2.txt", "BurstMotor", None));
    }
}
