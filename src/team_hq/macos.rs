use objc2_app_kit::{NSModalResponseCancel, NSModalResponseOK, NSOpenPanel};
use objc2_foundation::{MainThreadMarker, NSArray, NSString};
use objc2_uniform_type_identifiers::{UTType, UTTypeZIP};
use std::path::PathBuf;

pub(super) fn pick() -> Result<Option<PathBuf>, String> {
    let main = MainThreadMarker::new().ok_or("Choose the robot on the main thread")?;
    let robot = UTType::typeWithFilenameExtension(&NSString::from_str("bot"))
        .ok_or("Could not open the robot chooser")?;
    let panel = NSOpenPanel::openPanel(main);
    let types: [&UTType; 2] = [&robot, unsafe { UTTypeZIP }];
    panel.setAllowedContentTypes(&NSArray::from_slice(&types));
    panel.setMessage(Some(&NSString::from_str(
        "Choose a robot (.bot) or a ZIP of a robot and its parts.",
    )));
    let response = panel.runModal();
    if response == NSModalResponseCancel {
        return Ok(None);
    }
    if response != NSModalResponseOK {
        return Err("Could not open the robot chooser".into());
    }
    let path = panel
        .URL()
        .and_then(|url| url.to_file_path())
        .ok_or("Could not read the chosen file")?;
    Ok(Some(path))
}
