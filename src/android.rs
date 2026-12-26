//! Android entry point: unpack the bundled game data once, then start the workshop.
use crate::Options;
use bevy::android::{ANDROID_APP, android_activity::AndroidApp};
use std::{
    ffi::CStr,
    fs,
    io::{self, BufReader, Read},
    path::{Path, PathBuf},
};

const CONTENT_ASSET: &CStr = c"content.zip";
const CONTENT_ID_ASSET: &CStr = c"content.id";
const GAME_DIR: &str = "RobotArena2";
const MARKER: &str = ".installed";

#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    let data_dir = app
        .internal_data_path()
        .expect("Android did not provide an internal data path");
    // multiplayer/contacts.rs derives its storage location from HOME.
    // SAFETY: set before any other thread of ours exists.
    unsafe { std::env::set_var("HOME", &data_dir) };
    let game_dir = install_content(&app, &data_dir).unwrap_or_else(|e| {
        panic!("Cannot unpack the bundled game data: {e}");
    });
    multicast_lock(&app);
    let _ = ANDROID_APP.set(app);
    crate::run(Options {
        smoke_test: false,
        config: "@embedded".into(),
        settings_file: data_dir.join("settings.ron"),
        game_dir,
        editor: false,
        editor_file: None,
        editor_smoke_test: false,
        workshop_check: false,
        exhibition_check: false,
        multiplayer_check: false,
        destruction: false,
        destruction_check: false,
        damage_demo: false,
        damage_check: false,
        plugins: Default::default(),
    });
    // Quit means quit: end the process instead of leaving it cached in the background.
    std::process::exit(0);
}

/// Returns the game directory, unpacking `assets/content.zip` when the marker is stale.
fn install_content(app: &AndroidApp, data_dir: &Path) -> Result<PathBuf, String> {
    let manager = app.asset_manager();
    let mut archive = manager
        .open(CONTENT_ASSET)
        .ok_or("assets/content.zip is missing from the APK")?;
    // Cheap identity written by the build script; avoids hashing 65 MB on every launch.
    let mut id = String::new();
    if let Some(mut asset) = manager.open(CONTENT_ID_ASSET) {
        asset.read_to_string(&mut id).map_err(|e| e.to_string())?;
    }
    let id = format!("{}:{}", id.trim(), archive.length());

    let target = data_dir.join(GAME_DIR);
    let marker = target.join(MARKER);
    if fs::read_to_string(&marker).is_ok_and(|m| m == id) {
        return Ok(target);
    }

    let started = std::time::Instant::now();
    let temporary = data_dir.join(format!("{GAME_DIR}.tmp"));
    remove_dir(&temporary)?;
    // Keep user data (settings, saves, multiplayer contacts) outside the game directory.
    unpack(BufReader::with_capacity(1 << 20, &mut archive), &temporary)?;
    fs::write(temporary.join(MARKER), &id).map_err(|e| e.to_string())?;
    remove_dir(&target)?;
    fs::rename(&temporary, &target).map_err(|e| e.to_string())?;
    eprintln!("ra2: unpacked game data in {:.1?}", started.elapsed());
    Ok(target)
}

fn remove_dir(path: &Path) -> Result<(), String> {
    match fs::remove_dir_all(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(format!("{}: {e}", path.display())),
        _ => Ok(()),
    }
}

fn unpack(reader: impl Read + io::Seek, destination: &Path) -> Result<(), String> {
    let mut zip = zip::ZipArchive::new(reader).map_err(|e| e.to_string())?;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(|e| e.to_string())?;
        let Some(relative) = entry.enclosed_name() else {
            continue;
        };
        let path = destination.join(relative);
        if entry.is_dir() {
            fs::create_dir_all(&path).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut file = fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        io::copy(&mut entry, &mut file).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// Without a multicast lock the Wi-Fi chip drops incoming broadcasts while the screen is dim,
/// which hides games hosted on this phone from LAN searches.
fn multicast_lock(app: &AndroidApp) {
    use jni::{
        JavaVM,
        objects::{JObject, JValue},
    };
    let result = (|| -> jni::errors::Result<()> {
        // SAFETY: the pointers come from the running NativeActivity and outlive this call.
        let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast())? };
        let mut env = vm.attach_current_thread()?;
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
        let name = env.new_string("wifi")?;
        let wifi = env
            .call_method(
                &activity,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[JValue::Object(&name)],
            )?
            .l()?;
        let tag = env.new_string("ra2-lan")?;
        let lock = env
            .call_method(
                &wifi,
                "createMulticastLock",
                "(Ljava/lang/String;)Landroid/net/wifi/WifiManager$MulticastLock;",
                &[JValue::Object(&tag)],
            )?
            .l()?;
        env.call_method(&lock, "setReferenceCounted", "(Z)V", &[JValue::Bool(0)])?;
        env.call_method(&lock, "acquire", "()V", &[])?;
        // Keep the lock alive for the life of the process.
        std::mem::forget(env.new_global_ref(&lock)?);
        Ok(())
    })();
    if let Err(e) = result {
        bevy::log::warn!("could not acquire the multicast lock: {e}");
    }
}
