use super::{Part, PartOf, Surface, box_for, font_for, set_size, tint};
use crate::{
    battle::Session,
    garage::Garage,
    multiplayer::{Multiplayer, prediction::Prediction},
};
use arena_input::Spec;
use bevy::prelude::*;

#[derive(Component)]
pub(crate) struct Switch {
    controller: usize,
    slot: usize,
    knob: Entity,
    label: Entity,
}

pub(super) fn spawn(parent: &mut ChildSpawnerCommands, spec: &Spec, min: f32, line: Color) {
    let part = |part| PartOf {
        id: spec.id.clone(),
        part,
    };
    let sized = |part| {
        let mut node = Node {
            flex_shrink: 0.,
            border: UiRect::all(Val::Px(1.3)),
            ..default()
        };
        let (w, h, radius) = box_for(part, min);
        set_size(&mut node, w, h, radius);
        node
    };
    let knob = parent
        .commands()
        .spawn((
            part(Part::SwitchDot),
            sized(Part::SwitchDot),
            BorderColor::all(line),
            BackgroundColor(Color::NONE),
        ))
        .id();
    let label = parent
        .commands()
        .spawn((
            part(Part::SwitchLabel),
            Text::new("OFF"),
            TextLayout::no_wrap(),
            TextFont {
                font_size: FontSize::Px(font_for(Part::SwitchLabel, min)),
                weight: bevy::text::FontWeight::BOLD,
                ..default()
            },
            TextColor(tint(spec.group, 0.8, 0.92, 1.0)),
        ))
        .id();
    parent
        .spawn((
            Switch {
                controller: spec.group as usize,
                slot: spec.slot,
                knob,
                label,
            },
            part(Part::SwitchPill),
            Node {
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceEvenly,
                ..sized(Part::SwitchPill)
            },
            BackgroundColor(tint(spec.group, 0.28, 0.11, 0.92)),
            BorderColor::all(line.with_alpha(0.85)),
        ))
        .add_children(&[knob, label]);
}

pub(crate) fn update(
    surface: Res<Surface>,
    garage: Res<Garage>,
    session: Res<Session>,
    net: Res<Multiplayer>,
    prediction: NonSend<Prediction>,
    mut tracks: Query<(&Switch, &mut Node)>,
    mut knobs: Query<(&mut BackgroundColor, &BorderColor)>,
    mut labels: Query<&mut Text>,
) {
    let controls = surface.stick.body.and_then(|body| {
        if garage.bodies.first() == Some(&body) {
            return Some(&garage.controls);
        }
        let robot = session
            .robots
            .iter()
            .find(|r| r.bodies.first() == Some(&body))?;
        if session.network && !net.host {
            prediction.local_controls(net.epoch, net.local)
        } else {
            Some(&robot.controls)
        }
    });
    for (switch, mut node) in &mut tracks {
        let on = controls.is_some_and(|c| c.switch_on(switch.controller, switch.slot));
        let (direction, caption) = if on {
            (FlexDirection::RowReverse, "ON")
        } else {
            (FlexDirection::Row, "OFF")
        };
        if node.flex_direction == direction {
            continue;
        }
        node.flex_direction = direction;
        let (mut fill, outline) = knobs.get_mut(switch.knob).unwrap();
        fill.0 = if on { outline.top } else { Color::NONE };
        labels.get_mut(switch.label).unwrap().0 = caption.into();
    }
}

#[cfg(test)]
mod tests;
