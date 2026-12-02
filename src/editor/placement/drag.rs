use super::{Catalog, Editor, chassis_mount_normal, selected_socket};
use bevy::prelude::*;

/// Cursor travel is measured from the chassis, independently of camera zoom.
pub(in crate::editor) struct DragBounds {
    min: Vec3,
    max: Vec3,
    margin: f32,
}

impl DragBounds {
    pub fn for_editor(editor: &Editor) -> Self {
        let chassis = &editor.document.robot.chassis;
        let (min, max) = chassis.model.as_ref().and_then(|m| m.bounds()).unwrap_or((
            Vec3::new(-0.5, 0., -0.5),
            Vec3::new(0.5, chassis.height, 0.5),
        ));
        Self::new(min, max)
    }

    fn new(min: Vec3, max: Vec3) -> Self {
        let margin = ((max - min).xz().max_element() * 0.12).clamp(0.08, 0.20);
        Self {
            min: min - margin,
            max: max + margin,
            margin,
        }
    }

    /// Restrict ray depth before projecting onto the drag plane. Even a ray
    /// skimming the horizon can only travel as far as the back of the work area.
    pub fn floor_point(&self, origin: Vec3, ray: Vec3, height: f32) -> Vec3 {
        let center = (self.min + self.max) * 0.5;
        let half = (self.max - self.min) * 0.5;
        let plane_center = Vec3::new(center.x, height, center.z);
        let depth = (plane_center - origin).dot(ray);
        let radius = half.xz().dot(ray.xz().abs());
        let near = (depth - radius).max(0.);
        let far = (depth + radius).max(near);
        let rise = height - origin.y;
        let distance = if ray.y.abs() > 1e-6 && ray.y * rise > 0. {
            (rise / ray.y).clamp(near, far)
        } else if rise.abs() < 1e-6 {
            depth.clamp(near, far)
        } else {
            far
        };
        let p = (origin + ray * distance).clamp(self.min, self.max);
        Vec3::new(p.x, 0., p.z)
    }

    /// Allowed signed travel along a chassis mount, including underside mounts.
    fn panel_offset(&self, anchor: Vec3, axis: Vec3, offset: f32) -> f32 {
        let (mut lo, mut hi) = (f32::NEG_INFINITY, f32::INFINITY);
        for i in 0..3 {
            if axis[i].abs() < 1e-6 {
                continue;
            }
            let a = (self.min[i] - anchor[i]) / axis[i];
            let b = (self.max[i] - anchor[i]) / axis[i];
            lo = lo.max(a.min(b));
            hi = hi.min(a.max(b));
        }
        if lo <= hi { offset.clamp(lo, hi) } else { 0. }
    }

    pub fn offset(&self, editor: &Editor, catalog: &Catalog, offset: f32) -> f32 {
        if let Some(pick) = &editor.ghost_pick
            && pick.component == 0
            && let Some(asset) = editor
                .pending
                .as_ref()
                .and_then(|key| catalog.components.get(key))
            && let Some(socket) = selected_socket(&asset.model, editor.selected_socket)
        {
            let axis = chassis_mount_normal(asset, socket, pick.normal);
            let mut anchor = pick.position;
            if axis.y.abs() > 0.999 {
                anchor.y = 0.;
            }
            return self.panel_offset(anchor, axis, offset);
        }
        // A wheel or weapon may be mounted well outside the chassis. Keep
        // its travel local to the actual connector wherever that connector is.
        offset.clamp(-self.margin, self.margin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_picks_track_the_cursor_and_grazing_rays_stay_near_the_robot() {
        let bounds = DragBounds::new(Vec3::new(-0.6, 0., -0.3), Vec3::new(0.4, 0.25, 0.5));
        let target = Vec3::new(-0.4, 0.16, 0.3);
        for eye in [Vec3::new(0.1, 0.17, 12.), Vec3::new(0.2, -1., 1.)] {
            let p = bounds.floor_point(eye, (target - eye).normalize(), target.y);
            assert!(p.xz().abs_diff_eq(target.xz(), 1e-4));
            for slope in [-1e-5, 0., 1e-5] {
                let p = bounds.floor_point(eye, Vec3::new(0.3, slope, -1.).normalize(), target.y);
                assert!(p.cmpge(bounds.min).all() && p.cmple(bounds.max).all());
            }
        }
        assert_eq!(bounds.panel_offset(Vec3::ZERO, Vec3::Y, 20.), bounds.max.y);
        assert_eq!(
            bounds.panel_offset(Vec3::ZERO, -Vec3::Y, 20.),
            -bounds.min.y
        );
        assert_eq!(bounds.panel_offset(Vec3::ZERO, Vec3::X, 20.), bounds.max.x);
    }
}
