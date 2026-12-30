//! Game rules are loaded independently of the asset importers and physics adapters.
use serde::Deserialize;
use std::path::Path;

#[derive(bevy::prelude::Resource, Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub version: u32,
    #[serde(default)]
    pub garage: GarageConfig,
}
/// Conversion from the original motor's gameplay force units to this solver's SI units.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GarageConfig {
    pub motor_force_scale: f32,
    pub motor_damping: f32,
    // Version 1 files can still contain these. Neither affects the new drive model.
    #[serde(rename = "wheel_drive_acceleration")]
    _wheel_drive_acceleration: serde::de::IgnoredAny,
    #[serde(rename = "wheel_motor_damping")]
    _wheel_motor_damping: serde::de::IgnoredAny,
    pub servo_stiffness: f32,
    pub servo_damping: f32,
    pub strike_speed_scale: f32,
    pub strike_force_scale: f32,
    pub smooth_wheel_contacts: bool,
    /// Native impact strength -> HP in this solver; independent of mesh density.
    pub impact_damage_scale: f32,
}
impl Default for GarageConfig {
    fn default() -> Self {
        Self {
            motor_force_scale: 40.0,
            motor_damping: 20.0,
            _wheel_drive_acceleration: serde::de::IgnoredAny,
            _wheel_motor_damping: serde::de::IgnoredAny,
            servo_stiffness: 400.0,
            servo_damping: 35.0,
            strike_speed_scale: 1.35,
            strike_force_scale: 1.6,
            smooth_wheel_contacts: true,
            impact_damage_scale: 0.25,
        }
    }
}
impl Config {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = if path == Path::new("@embedded") {
            include_str!("../config/game.ron").to_owned()
        } else {
            std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?
        };
        let config: Self = ron::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        if config.version != 1 {
            return Err(format!(
                "Unsupported game configuration version {}",
                config.version
            ));
        }
        let positive = [
            config.garage.motor_force_scale,
            config.garage.motor_damping,
            config.garage.servo_stiffness,
            config.garage.servo_damping,
            config.garage.strike_speed_scale,
            config.garage.strike_force_scale,
            config.garage.impact_damage_scale,
        ];
        if positive.iter().any(|v| !v.is_finite() || *v <= 0.) {
            return Err("Invalid scene/robot parameters in configuration".into());
        }
        Ok(config)
    }
}

#[test]
fn version_one_accepts_retired_wheel_settings_but_not_typos() {
    let old = "(version:1,garage:(motor_damping:12.0,wheel_drive_acceleration:8.0,wheel_motor_damping:100.0))";
    let config: Config = ron::from_str(old).unwrap();
    assert_eq!(config.garage.motor_damping, 12.0);
    assert!(ron::from_str::<Config>(&old.replace("wheel_motor_damping", "motor_dampin")).is_err());
}
