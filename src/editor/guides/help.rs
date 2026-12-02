use super::{Drawing, MUTED, TEAL, WHITE};
use crate::{
    editor::{Editor, Mode, catalog::Catalog},
    frontend::{MenuCamera, Navigation, Page},
    legacy_ui::{Output, State, layout::Hit},
};
use bevy::{
    asset::RenderAssetUsages,
    image::ImageSampler,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

pub(in crate::editor) const TOGGLE: &str = "placement help toggle";
pub(in crate::editor) const BODY: &str = "placement help text";
const WIDTH: f32 = 157.;
const BUTTON_WIDTH: f32 = 42.;
const BUTTON_HEIGHT: f32 = 18.;
const BODY_TOP: f32 = 21.;
const HEIGHT: f32 = 153.;

#[derive(Component)]
pub(in crate::editor) struct HelpLayer;

pub(in crate::editor) fn setup(
    mut commands: Commands,
    cameras: Query<Entity, With<MenuCamera>>,
    mut images: ResMut<Assets<Image>>,
) {
    let mut image = Image::new_fill(
        Extent3d::default(),
        TextureDimension::D2,
        &[0; 4],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::linear();
    commands.spawn((
        HelpLayer,
        UiTargetCamera(cameras.single().unwrap()),
        GlobalZIndex(19),
        Node {
            position_type: PositionType::Absolute,
            display: Display::None,
            ..default()
        },
        ImageNode::new(images.add(image)).with_mode(bevy::ui::widget::NodeImageMode::Stretch),
        bevy::picking::Pickable::IGNORE,
    ));
}

fn artwork(scale: f32, hover: bool, open: bool, underside: bool) -> Drawing {
    let mut d = Drawing::with_scale(
        (WIDTH * scale).ceil() as usize,
        (HEIGHT * scale).ceil() as usize,
        scale,
    );
    let x = WIDTH - BUTTON_WIDTH;
    d.plate(
        Vec2::new(x + 0.5, 0.5),
        Vec2::new(WIDTH - 0.5, BUTTON_HEIGHT - 0.5),
    );
    let tint = if hover || open { TEAL } else { WHITE };
    d.text(Vec2::new(x + 7., 12.8), "Help", 12., 26., tint);
    let y = if open { 10.5 } else { 7.5 };
    let delta = if open { -3. } else { 3. };
    let center = Vec2::new(WIDTH - 8., y + delta);
    d.stroke(Vec2::new(center.x - 3., y), center, 1., tint);
    d.stroke(center, Vec2::new(center.x + 3., y), 1., tint);
    d.plate(
        Vec2::new(0.5, BODY_TOP + 0.5),
        Vec2::new(WIDTH - 0.5, HEIGHT - 0.5),
    );
    let rows = [
        ("Move part", "Double-click, drag"),
        (
            if underside {
                "Align underneath"
            } else {
                "Align to floor"
            },
            "2× middle click",
        ),
        ("Adjust height", "Ctrl + move"),
        ("Next placement", "Ctrl + A"),
        ("Rotate part", "Shift + move"),
        ("Remove", "Del"),
        ("Cancel", "Esc"),
        ("Orbit / zoom", "Right drag / wheel"),
    ];
    for (i, (action, key)) in rows.into_iter().enumerate() {
        let y = BODY_TOP + 14. + i as f32 * 15. + if i == 7 { 6. } else { 0. };
        if i == 7 {
            d.stroke(
                Vec2::new(8., y - 12.),
                Vec2::new(WIDTH - 8., y - 12.),
                0.55,
                [92, 111, 115, 180],
            );
        }
        d.text(Vec2::new(8., y), action, 10.8, 72., WHITE);
        let w = d.text_width(key, 10.);
        d.text(
            Vec2::new(WIDTH - 8. - w, y),
            key,
            10.,
            w + 1.,
            if i == 1 { TEAL } else { MUTED },
        );
    }
    d
}

#[derive(Default)]
pub(in crate::editor) struct Animation {
    phase: f32,
    art: Option<(f32, bool, bool, bool)>,
}

pub(in crate::editor) fn update(
    mut editor: ResMut<Editor>,
    catalog: Res<Catalog>,
    nav: Res<Navigation>,
    ui: Res<State>,
    time: Res<Time<Real>>,
    mut output: ResMut<Output>,
    windows: Query<&Window>,
    mut layer: Single<(&mut Node, &mut ImageNode), With<HelpLayer>>,
    mut images: ResMut<Assets<Image>>,
    mut animation: Local<Animation>,
) {
    // Use the same input stack as the viewport. The read-only sheet shields
    // precisely its visible area, including intermediate animation frames.
    output.hits.retain(|h| h.owner != TOGGLE);
    let (node, image) = &mut *layer;
    let active =
        nav.page == Page::Workshop && editor.mode == Mode::Components && editor.dialog.is_none();
    let Some(rect) = output
        .regions
        .get(super::REGION)
        .copied()
        .filter(|_| active)
    else {
        node.display = Display::None;
        if editor.placement_help_open {
            editor.placement_help_open = false;
        }
        animation.phase = 0.;
        return;
    };
    let open = editor.placement_help_open;
    let step = time.delta_secs() / 0.16;
    animation.phase = (animation.phase + if open { step } else { -step }).clamp(0., 1.);
    let t = animation.phase;
    let height = BUTTON_HEIGHT + (HEIGHT - BUTTON_HEIGHT) * t * t * (3. - 2. * t);
    let origin = Vec2::new(rect.max.x - WIDTH - 6., rect.min.y + 6.);
    let physical_scale =
        output.scale * windows.single().map_or(1., |w| w.resolution.scale_factor());
    let art_scale = physical_scale.clamp(1., 6.);
    let underside = editor.pending.as_ref().unwrap_or(&editor.component);
    let underside = catalog
        .components
        .get(underside)
        .is_some_and(|a| a.mounts_under_floor());
    let stamp = (art_scale, ui.hover == TOGGLE, open, underside);
    if animation.art != Some(stamp) {
        let pixels = artwork(art_scale, stamp.1, open, underside).pixels;
        if let Some(mut target) = images.get_mut(&image.image) {
            if target.width() != pixels.width as u32 || target.height() != pixels.height as u32 {
                target.resize(Extent3d {
                    width: pixels.width as u32,
                    height: pixels.height as u32,
                    depth_or_array_layers: 1,
                });
            }
            target.data = Some(pixels.rgba);
        }
        animation.art = Some(stamp);
    }
    let at = output.origin + origin * output.scale;
    node.display = Display::Flex;
    node.left = px(at.x);
    node.top = px(at.y);
    node.width = px(WIDTH * output.scale);
    node.height = px(height * output.scale);
    image.rect = Some(Rect::new(0., 0., WIDTH * art_scale, height * art_scale));
    let mut hit = |name: &str, area: Rect| {
        output.hits.push(Hit {
            name: name.into(),
            owner: TOGGLE.into(),
            kind: if name == TOGGLE { "Button" } else { "Group" }.into(),
            rect: Rect::from_corners(origin + area.min, origin + area.max),
            clip: rect,
            editable: false,
            max_chars: 0,
            horizontal: false,
            reversed: false,
        })
    };
    hit(
        TOGGLE,
        Rect::new(WIDTH - BUTTON_WIDTH, 0., WIDTH, BUTTON_HEIGHT),
    );
    if height > BODY_TOP {
        hit(BODY, Rect::new(0., BODY_TOP, WIDTH, height));
    }
}
