//! Input records of BOT controllers.
//!
//! The original executable writes `device joystick code flag` (0x4818f0 / 0x481860). BOT files
//! older than 1.11 have no joystick column. Device 0 is the keyboard and `code` is a DirectInput
//! key; device 1 is a joystick and `code` is one of the 64 inputs named at 0x5d9590, in the order
//! of the DIJOYSTATE fields read at 0x5d7330. The flag is 0 in every known file.

/// Eight axes in both directions, 32 buttons and four hats in four directions.
pub const JOYSTICK_INPUTS: usize = 64;

/// What one controller slot listens to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BotInput {
    /// DirectInput keyboard code.
    Key(i32),
    /// Joystick in connection order, and one of its [`JOYSTICK_INPUTS`].
    Joystick { device: usize, code: usize },
}

impl BotInput {
    /// A field that the player left empty, saved as `0 0 0 0`.
    pub const EMPTY: Self = Self::Key(0);

    /// `None` for unknown devices and inputs. Such records are kept but never fire.
    pub fn parse(record: &[i32]) -> Option<Self> {
        let (kind, device, code) = match *record {
            [kind, code, _] => (kind, 0, code),
            [kind, device, code, _] => (kind, device, code),
            _ => return None,
        };
        match kind {
            0 => Some(Self::Key(code)),
            1 => Some(Self::Joystick {
                device: device.try_into().ok()?,
                code: code.try_into().ok().filter(|c| *c < JOYSTICK_INPUTS)?,
            }),
            _ => None,
        }
    }

    /// The four-column record of BOT 1.11 and 1.12.
    pub fn record(self) -> Vec<i32> {
        match self {
            Self::Key(code) => vec![0, 0, code, 0],
            Self::Joystick { device, code } => vec![1, device as i32, code as i32, 0],
        }
    }
}

/// What the original shows for a joystick input (0x481620), e.g. `J0: -Y axis` or `J1: Button 5`.
pub fn joystick_name(device: usize, code: usize) -> String {
    const AXES: [&str; 6] = ["X", "Y", "Z", "RX", "RY", "RZ"];
    let sign = ["+", "-"][code % 2];
    let input = match code {
        0..12 => format!("{sign}{} axis", AXES[code / 2]),
        12..16 => format!("{sign}Slider {}", (code - 12) / 2),
        16..48 => format!("Button {}", code - 16),
        _ => format!("POV{} {}", (code - 48) / 4, ["N", "E", "S", "W"][code % 4]),
    };
    format!("J{device}: {input}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_of_every_joystick_input_survive_parsing() {
        for (device, code) in (0..2).flat_map(|d| (0..JOYSTICK_INPUTS).map(move |c| (d, c))) {
            let input = BotInput::Joystick { device, code };
            assert_eq!(input.record(), [1, device as i32, code as i32, 0]);
            assert_eq!(BotInput::parse(&input.record()), Some(input));
        }
        assert_eq!(BotInput::parse(&[0, 57, 0]), Some(BotInput::Key(57)));
        for unknown in [
            &[1, 0, 64, 0][..],
            &[1, 0, -1, 0],
            &[1, -1, 0, 0],
            &[2, 0, 0, 0],
            &[],
        ] {
            assert_eq!(BotInput::parse(unknown), None, "{unknown:?}");
        }
    }

    #[test]
    fn names_match_the_table_of_the_original_executable() {
        for (code, native) in [
            (0, "J0: +X axis"),
            (3, "J0: -Y axis"),
            (5, "J0: -Z axis"),
            (9, "J0: -RY axis"),
            (11, "J0: -RZ axis"),
            (12, "J0: +Slider 0"),
            (15, "J0: -Slider 1"),
            (16, "J0: Button 0"),
            (47, "J0: Button 31"),
            (48, "J0: POV0 N"),
            (51, "J0: POV0 W"),
            (63, "J0: POV3 W"),
        ] {
            assert_eq!(joystick_name(0, code), native);
        }
    }
}
