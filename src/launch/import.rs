use super::{is_game, validate_game};
use std::{
    fs,
    io::BufReader,
    path::{Path, PathBuf},
};

const GAME_DIR: &str = "RobotArena2";

pub(super) fn imported_game(support: &Path) -> Option<PathBuf> {
    validate_game(&support.join(GAME_DIR)).ok()
}

pub(super) fn import_zip(archive: &Path, support: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(support).map_err(|e| format!("{}: {e}", support.display()))?;
    let lock = fs::File::create(support.join(".import.lock")).map_err(|e| e.to_string())?;
    lock.try_lock().map_err(|error| match error {
        fs::TryLockError::WouldBlock => {
            "Another copy of the game is already importing files.".into()
        }
        fs::TryLockError::Error(error) => error.to_string(),
    })?;
    if let Some(game) = imported_game(support) {
        return Ok(game);
    }
    let staging = support.join(".import");
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir(&staging).map_err(|e| format!("{}: {e}", staging.display()))?;
    let result = unpack_and_publish(archive, &staging, &support.join(GAME_DIR));
    let _ = fs::remove_dir_all(&staging);
    result
}

fn unpack_and_publish(archive: &Path, staging: &Path, target: &Path) -> Result<PathBuf, String> {
    let file = fs::File::open(archive).map_err(|e| format!("Cannot open that file: {e}."))?;
    crate::unzip::unpack(BufReader::with_capacity(1 << 20, file), staging).map_err(|error| {
        eprintln!("Cannot unpack {}: {error}", archive.display());
        "Could not unpack that ZIP."
    })?;
    let found = find_game(staging, 3).ok_or("That ZIP is missing game files.")?;
    let backup =
        preserve_incomplete_game(target).map_err(|e| format!("{}: {e}", target.display()))?;
    if let Err(error) = fs::rename(&found, target) {
        if let Some(old) = backup {
            let _ = fs::rename(old, target);
        }
        return Err(format!("{}: {error}", target.display()));
    }
    validate_game(target)
}

fn preserve_incomplete_game(target: &Path) -> std::io::Result<Option<PathBuf>> {
    if !target.try_exists()? {
        return Ok(None);
    }
    let mut n = 1;
    loop {
        let backup = target.with_extension(format!("old-{n}"));
        if !backup.try_exists()? {
            fs::rename(target, &backup)?;
            return Ok(Some(backup));
        }
        n += 1;
    }
}

fn find_game(root: &Path, depth: u32) -> Option<PathBuf> {
    if is_game(root) {
        return Some(root.to_owned());
    }
    let depth = depth.checked_sub(1)?;
    let mut folders: Vec<_> = fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    folders.sort();
    folders.iter().find_map(|folder| find_game(folder, depth))
}

#[cfg(test)]
mod tests {
    use super::{super::tests::Sandbox, *};
    use std::io::Write;

    const FILES: [&str; 5] = [
        "Components.cfz",
        "RA2.cfz",
        "UI/menu.bmp",
        "Components/part.txt",
        "Arenas/arena.txt",
    ];

    fn zip(sandbox: &Sandbox, name: &str, prefix: &str, files: &[&str]) -> PathBuf {
        let path = sandbox.0.join(name);
        let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        for file in files {
            zip.start_file(
                format!("{prefix}{file}"),
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            zip.write_all(file.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        path
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name != ".import.lock")
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_zip_of_the_files_or_of_their_folder_is_found_again_without_the_zip() {
        for prefix in ["", "Robot Arena 2/", "a/b/Игра/"] {
            let s = Sandbox::new();
            let support = s.0.join("Application Support/app");
            assert_eq!(imported_game(&support), None);
            let archive = zip(&s, "game.zip", prefix, &FILES);
            let game = import_zip(&archive, &support).unwrap();
            fs::remove_file(archive).unwrap();
            for file in FILES {
                assert_eq!(fs::read_to_string(game.join(file)).unwrap(), file);
            }
            assert_eq!(imported_game(&support), Some(game));
            assert_eq!(names(&support), ["RobotArena2"]);
        }
    }

    #[test]
    fn an_unusable_zip_leaves_nothing_behind_and_the_next_choice_works() {
        let s = Sandbox::new();
        let support = s.0.join("support");
        let text = s.0.join("text.zip");
        fs::write(&text, "not a ZIP").unwrap();
        let truncated = zip(&s, "truncated.zip", "", &FILES);
        let bytes = fs::read(&truncated).unwrap();
        fs::write(&truncated, &bytes[..bytes.len() / 2]).unwrap();
        let corrupt = zip(&s, "corrupt.zip", "", &FILES);
        let mut bytes = fs::read(&corrupt).unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
        let offset = archive.by_name("Arenas/arena.txt").unwrap().data_start();
        bytes[offset as usize] ^= 0xff;
        fs::write(&corrupt, bytes).unwrap();
        for archive in [
            s.0.join("gone.zip"),
            text,
            truncated,
            corrupt,
            zip(&s, "empty.zip", "", &[]),
            zip(&s, "marker-only.zip", "", &FILES[..1]),
            zip(&s, "no-arenas.zip", "game/", &FILES[..4]),
            zip(&s, "too-deep.zip", "a/b/c/d/", &FILES),
            zip(&s, "outside.zip", "../", &FILES),
        ] {
            assert!(import_zip(&archive, &support).is_err(), "{archive:?}");
            assert!(names(&support).is_empty(), "{archive:?}");
            assert_eq!(imported_game(&support), None);
        }
        let good = zip(&s, "good.zip", "", &FILES);
        assert!(import_zip(&good, &support).is_ok());
    }

    #[test]
    fn an_incomplete_earlier_import_keeps_its_files_and_is_not_merged() {
        let s = Sandbox::new();
        let support = s.0.join("support");
        let good = zip(&s, "good.zip", "", &FILES);
        for n in 1..=2 {
            let game = import_zip(&good, &support).unwrap();
            fs::write(game.join("save"), format!("save {n}")).unwrap();
            fs::remove_file(game.join("RA2.cfz")).unwrap();
            assert_eq!(imported_game(&support), None);

            let bad = zip(&s, "bad.zip", "", &FILES[..1]);
            assert!(import_zip(&bad, &support).is_err());
            let save = fs::read_to_string(game.join("save")).unwrap();
            assert_eq!(save, format!("save {n}"));
        }
        let game = import_zip(&good, &support).unwrap();
        assert!(!game.join("save").exists());
        for n in 1..=2 {
            let old = support.join(format!("RobotArena2.old-{n}/save"));
            assert_eq!(fs::read_to_string(old).unwrap(), format!("save {n}"));
        }
    }

    #[test]
    fn a_complete_earlier_import_is_used_as_it_is() {
        let s = Sandbox::new();
        let support = s.0.join("support");
        let good = zip(&s, "good.zip", "", &FILES);
        let game = import_zip(&good, &support).unwrap();
        fs::write(game.join("save"), "save").unwrap();
        assert_eq!(import_zip(&good, &support), Ok(game.clone()));
        assert_eq!(fs::read_to_string(game.join("save")).unwrap(), "save");
        assert_eq!(names(&support), ["RobotArena2"]);
    }

    #[test]
    fn files_from_an_interrupted_import_do_not_reach_the_game() {
        let s = Sandbox::new();
        let support = s.game("support/.import").parent().unwrap().to_owned();
        fs::write(support.join(".import/partial"), "partial").unwrap();
        assert_eq!(imported_game(&support), None);
        let bad = zip(&s, "bad.zip", "", &FILES[..1]);
        assert!(import_zip(&bad, &support).is_err());

        s.game("support/.import");
        fs::write(support.join(".import/partial"), "partial").unwrap();
        let game = import_zip(&zip(&s, "good.zip", "", &FILES), &support).unwrap();
        assert!(!game.join("partial").exists());
        assert_eq!(names(&support), ["RobotArena2"]);
    }

    #[test]
    fn two_copies_of_the_game_cannot_import_at_once() {
        let s = Sandbox::new();
        let good = zip(&s, "good.zip", "", &FILES);
        let other = fs::File::create(s.0.join(".import.lock")).unwrap();
        other.lock().unwrap();
        assert!(import_zip(&good, &s.0).is_err());
        drop(other);
        assert!(import_zip(&good, &s.0).is_ok());
    }
}
