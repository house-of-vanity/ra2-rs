use super::{
    import::{import_zip, imported_game},
    validate_game,
};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSModalResponseCancel, NSModalResponseOK,
    NSOpenPanel, NSWindowAnimationBehavior,
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSDictionary, NSNumber, NSString, NSURL,
    NSURLBookmarkCreationOptions, NSURLBookmarkResolutionOptions, NSUserDefaults, ns_string,
};
use objc2_uniform_type_identifiers::{UTType, UTTypeFolder, UTTypeZIP};
use std::path::PathBuf;

fn remember(url: &NSURL, defaults: &NSUserDefaults, key: &NSString) {
    match url.bookmarkDataWithOptions_includingResourceValuesForKeys_relativeToURL_error(
        NSURLBookmarkCreationOptions::WithSecurityScope,
        None,
        None,
    ) {
        Ok(data) => {
            // SAFETY: NSData is a property-list value accepted by NSUserDefaults.
            unsafe { defaults.setObject_forKey(Some(&data), key) };
        }
        Err(error) => eprintln!("Cannot remember the game folder: {error}"),
    }
}

fn remembered_folder(defaults: &NSUserDefaults, key: &NSString) -> Option<PathBuf> {
    let bookmark = defaults.dataForKey(key)?;
    // SAFETY: The stale flag is optional. Refresh the bookmark after validation.
    let url = unsafe {
        NSURL::URLByResolvingBookmarkData_options_relativeToURL_bookmarkDataIsStale_error(
            &bookmark,
            NSURLBookmarkResolutionOptions::WithSecurityScope
                | NSURLBookmarkResolutionOptions::WithoutUI
                | NSURLBookmarkResolutionOptions::WithoutMounting,
            None,
            std::ptr::null_mut(),
        )
    }
    .ok()?;
    let path = url.to_file_path()?;
    // SAFETY: This URL came from an app-scoped bookmark. The game needs the
    // selected folder for the lifetime of the process.
    if !unsafe { url.startAccessingSecurityScopedResource() } {
        return None;
    }
    if let Ok(game) = validate_game(&path) {
        remember(&url, defaults, key);
        return Some(game);
    }
    // SAFETY: Balance the successful start for a folder we won't use.
    unsafe { url.stopAccessingSecurityScopedResource() };
    None
}

/// The app's own folder, inside its container when it is sandboxed.
fn support_folder() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    home.is_absolute()
        .then(|| home.join("Library/Application Support/BobotArena2"))
}

pub(super) fn choose_game_files() -> Result<PathBuf, String> {
    let support = support_folder();
    if let Some(game) = support.as_deref().and_then(imported_game) {
        return Ok(game);
    }
    let defaults = NSUserDefaults::standardUserDefaults();
    let key = NSString::from_str("GameFolderBookmark");
    if let Some(game) = remembered_folder(&defaults, &key) {
        return Ok(game);
    }
    let main = MainThreadMarker::new().ok_or("Choose the game files on the main thread")?;
    // Restoring a backgrounded chooser session can hide winit's game window.
    let registration = NSDictionary::<NSString>::from_slices(
        &[ns_string!("ApplePersistenceIgnoreState")],
        &[&NSNumber::new_bool(true)],
    );
    // SAFETY: The dictionary maps an NSString key to an NSNumber property-list value.
    unsafe { defaults.registerDefaults(&registration) };
    let app = NSApplication::sharedApplication(main);
    if app.activationPolicy() == NSApplicationActivationPolicy::Prohibited {
        // The standalone executable starts without a Dock icon, before winit can activate it.
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
    }
    let panel = NSOpenPanel::openPanel(main);
    panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
    panel.setCanChooseDirectories(true);
    panel.setCanChooseFiles(true);
    // SAFETY: These constants exist on every macOS version that runs on Apple Silicon.
    let types: [&UTType; 2] = unsafe { [UTTypeFolder, UTTypeZIP] };
    panel.setAllowedContentTypes(&NSArray::from_slice(&types));
    panel.setPrompt(Some(&NSString::from_str("Use Game Files")));
    panel.setMessage(Some(&NSString::from_str(
        "Choose your Robot Arena 2 folder containing RA2.cfz and Components.cfz, or a ZIP of it.",
    )));
    loop {
        let response = panel.runModal();
        if response == NSModalResponseCancel {
            std::process::exit(0);
        }
        if response != NSModalResponseOK {
            return Err("Could not open the game files chooser".into());
        }
        let Some(url) = panel.URL() else { continue };
        let Some(path) = url.to_file_path() else {
            continue;
        };
        let selection = if path.is_dir() {
            validate_game(&path)
                .inspect(|_| remember(&url, &defaults, &key))
                .map_err(|_| "That folder is missing game files.".to_string())
        } else if let Some(support) = &support {
            import_zip(&path, support)
        } else {
            Err("Cannot locate the user data folder.".into())
        };
        match selection {
            Ok(game) => return Ok(game),
            Err(error) => panel.setMessage(Some(&NSString::from_str(&format!(
                "{error} Choose a folder or ZIP containing RA2.cfz, Components.cfz, UI, Components and Arenas.",
            )))),
        }
    }
}
