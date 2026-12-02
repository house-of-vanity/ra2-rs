//! Shared native team/robot picker. Callers supply view data, not game services.
use super::{
    Cell, State,
    assets::LegacyAssets,
    widgets::{image, text},
};
use ra2_formats::gib::Widget;
use std::sync::Arc;
pub(crate) struct Team<'a> {
    pub key: &'a str,
    pub label: &'a str,
    pub motto: &'a str,
    pub logo: &'a str,
}
pub(crate) struct Robot<'a> {
    pub index: usize,
    pub team: &'a str,
    pub name: &'a str,
    pub weight: u32,
}
pub(crate) struct Picker<'a> {
    pub computer: bool,
    pub team: &'a str,
    pub selected: Option<usize>,
    pub weight: Option<u32>,
}
impl Picker<'_> {
    pub fn bind<'a>(
        &self,
        assets: &LegacyAssets,
        state: &mut State,
        teams: &[Team<'_>],
        robots: impl IntoIterator<Item = Robot<'a>>,
    ) -> Result<Widget, String> {
        let mut dialog = (*assets.widget(if self.computer {
            "exhibition/selectbot_computer.gib"
        } else {
            "exhibition/selectbot_player.gib"
        })?)
        .clone();
        state.choices.insert(
            "team dropdown".into(),
            teams.iter().map(|t| t.label.into()).collect(),
        );
        if let Some(team) = teams.iter().find(|t| t.key == self.team) {
            state
                .values
                .insert("team dropdown".into(), team.label.into());
            state.values.insert("team motto".into(), team.motto.into());
            image(&mut dialog, "team logo img", team.logo);
        }
        text(&mut dialog, "robot name", "");
        let mut valid = false;
        let mut cells = vec![];
        for robot in robots
            .into_iter()
            .filter(|r| r.team == self.team && self.weight.is_none_or(|w| w == r.weight))
        {
            let mut cell = (*assets.widget("exhibition/choosebot_cell.gib")?).clone();
            image(
                &mut cell,
                "bot preview",
                &format!("exhibition/bot-{}.tga", robot.index),
            );
            image(
                &mut cell,
                "weight icon",
                match robot.weight {
                    0 => "exhibition/light_icon.bmp",
                    1 => "exhibition/medium_icon.bmp",
                    _ => "exhibition/heavy_icon.bmp",
                },
            );
            let selected = self.selected == Some(robot.index);
            if selected {
                text(&mut dialog, "robot name", robot.name);
                valid = true;
            }
            cells.push(Cell {
                key: format!("robot:{}", robot.index),
                selected,
                template: Some(Arc::new(cell)),
                ..Default::default()
            });
        }
        state.cells.insert("robots grid".into(), cells);
        if !valid {
            state.disabled.insert("ok button".into());
        }
        Ok(dialog)
    }
}
