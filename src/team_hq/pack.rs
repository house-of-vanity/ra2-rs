use ra2_formats::bot;
use std::{
    fs,
    io::{self, BufReader, Read},
    path::{Path, PathBuf},
};

#[derive(Debug, Default)]
pub(super) struct Installed {
    pub(super) robots: Vec<String>,
    pub(super) parts: usize,
    kept: usize,
}

impl Installed {
    pub(super) fn summary(&self) -> String {
        let mut text = match self.robots.as_slice() {
            [] => "No robots added".into(),
            [one] => format!("{one} added"),
            many => format!("{} robots added", many.len()),
        };
        if self.parts > 0 {
            text += &format!(". New part files: {}", self.parts);
        }
        if self.kept > 0 {
            text += &format!(". Existing part files kept: {}", self.kept);
        }
        text + "."
    }
}

struct Staging(PathBuf);

impl Staging {
    fn new() -> Result<Self, String> {
        let stamp = std::time::UNIX_EPOCH
            .elapsed()
            .map_err(|e| e.to_string())?
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("ra2-robot-import-{}-{stamp}", std::process::id()));
        fs::create_dir(&path).map_err(|e| e.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn is_bot(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("bot"))
}

pub(super) fn install_file(source: &Path, game: &Path) -> Result<Installed, String> {
    if is_bot(source) {
        return install(source, &[source.to_owned()], game);
    }
    let file = fs::File::open(source).map_err(|e| format!("Cannot open that file: {e}."))?;
    let staging = Staging::new()?;
    crate::unzip::unpack(BufReader::new(file), &staging.0)
        .map_err(|_| "That ZIP file can't be read.".to_string())?;
    let mut files = Vec::new();
    crate::content::scan(&staging.0, &mut files)?;
    files.retain(|path| {
        !path.strip_prefix(&staging.0).unwrap().iter().any(|part| {
            part == "__MACOSX" || part == ".DS_Store" || part.to_string_lossy().starts_with("._")
        })
    });
    files.sort();
    install(&staging.0, &files, game)
}

fn install(root: &Path, files: &[PathBuf], game: &Path) -> Result<Installed, String> {
    let mut robots = Vec::new();
    for path in files.iter().filter(|path| is_bot(path)) {
        let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if let Ok(robot) = bot::decode(&bytes) {
            let name = design_name(&robot.name)
                .or_else(|| design_name(&path.file_stem()?.to_string_lossy()))
                .unwrap_or_else(|| "Imported robot".into());
            robots.push((name, bytes));
        }
    }
    if robots.is_empty() {
        return Err("No Robot Arena 2 robot (.bot file) was found in what you picked.".into());
    }

    let mut installed = Installed::default();
    for path in files {
        let relative = path.strip_prefix(root).unwrap();
        if let Some(target) = part_target(game, relative) {
            let file = fs::File::open(path).map_err(|e| e.to_string())?;
            if write_new(&target, file)? {
                installed.parts += 1;
            } else {
                installed.kept += 1;
            }
        }
    }
    let designs = game.join("Robot Designs");
    for (name, bytes) in robots {
        let mut stem = name.clone();
        let mut n = 2;
        loop {
            let target = designs.join(format!("{stem}.bot"));
            if write_new(&target, bytes.as_slice())?
                || fs::read(&target).is_ok_and(|old| old == bytes)
            {
                break;
            }
            stem = format!("{name} {n}");
            n += 1;
        }
        if !installed.robots.contains(&stem) {
            installed.robots.push(stem);
        }
    }
    Ok(installed)
}

fn write_new(path: &Path, mut source: impl Read) -> Result<bool, String> {
    fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    let mut file = match fs::File::create_new(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    if let Err(e) = io::copy(&mut source, &mut file) {
        let _ = fs::remove_file(path);
        return Err(format!("{}: {e}", path.display()));
    }
    Ok(true)
}

fn part_target(game: &Path, relative: &Path) -> Option<PathBuf> {
    let mut parts = relative.iter();
    parts.find(|part| part.eq_ignore_ascii_case("Components"))?;
    parts.as_path().file_name()?;
    let mut target = game.to_owned();
    for part in Path::new("Components").iter().chain(parts) {
        let existing = fs::read_dir(&target).ok().and_then(|entries| {
            entries
                .flatten()
                .map(|e| e.file_name())
                .find(|name| name.eq_ignore_ascii_case(part))
        });
        target.push(existing.as_deref().unwrap_or(part));
    }
    Some(target)
}

fn design_name(name: &str) -> Option<String> {
    let clean: String = name
        .trim()
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | ':') && !c.is_control())
        .collect();
    let mut stem = clean.trim_matches(['.', ' ']);
    while let Some((base, ext)) = stem.rsplit_once('.')
        && ext.eq_ignore_ascii_case("bot")
    {
        stem = base.trim_end_matches(['.', ' ']);
    }
    (!stem.is_empty()).then(|| stem.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn robot(name: &str) -> Vec<u8> {
        let mut robot = arena_core::editor::Workshop::new().robot;
        robot.name = name.into();
        bot::encode(&robot).unwrap()
    }

    fn archive(root: &Path, entries: &[(&str, &[u8])]) -> PathBuf {
        let path = root.join("robots.ZIP");
        let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        for &(name, bytes) in entries {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        path
    }

    #[test]
    fn a_single_robot_keeps_other_designs_and_reuses_an_identical_import() {
        let dir = Staging::new().unwrap();
        let game = &dir.0;
        let source = game.join("robot.BOT");
        let bytes = robot("../Élan.BOT.bot");
        fs::write(&source, &bytes).unwrap();
        let designs = game.join("Robot Designs");
        fs::create_dir(&designs).unwrap();
        fs::write(designs.join("Élan.bot"), b"older").unwrap();
        for _ in 0..2 {
            let installed = install_file(&source, game).unwrap();
            assert_eq!(installed.robots, ["Élan 2"]);
            assert_eq!(installed.summary(), "Élan 2 added.");
        }
        assert_eq!(fs::read(designs.join("Élan.bot")).unwrap(), b"older");
        assert_eq!(fs::read(designs.join("Élan 2.bot")).unwrap(), bytes);
        assert!(!game.join("Teams").exists());
    }

    #[test]
    fn a_pack_installs_designs_and_only_new_parts_without_finder_metadata() {
        let dir = Staging::new().unwrap();
        let game = &dir.0;
        let styles = game.join("Components/Styles");
        fs::create_dir_all(&styles).unwrap();
        fs::write(styles.join("Anchor.txt"), b"stock").unwrap();
        let bytes = robot("Spinner");
        let source = archive(
            game,
            &[
                ("Pack/Robot Designs/a.bot", &bytes),
                ("Pack/b.bot", &bytes),
                ("Pack/c.bot", &robot("Wedge")),
                ("Pack/components/styles/anchor.txt", b"mod"),
                ("Pack/components/styles/disc/disc.txt", b"new"),
                ("Pack/components/styles/._anchor.txt", b"metadata"),
                ("Pack/components/.DS_Store", b"metadata"),
                ("__MACOSX/Pack/Components/ignored.txt", b"metadata"),
            ],
        );
        let installed = install_file(&source, game).unwrap();
        assert_eq!(installed.robots, ["Spinner", "Wedge"]);
        assert_eq!((installed.parts, installed.kept), (1, 1));
        assert_eq!(
            fs::read(game.join("Robot Designs/Spinner.bot")).unwrap(),
            bytes
        );
        assert_eq!(fs::read(styles.join("Anchor.txt")).unwrap(), b"stock");
        assert_eq!(fs::read(styles.join("disc/disc.txt")).unwrap(), b"new");
    }

    #[test]
    fn a_pack_without_a_valid_design_copies_nothing() {
        let dir = Staging::new().unwrap();
        let game = &dir.0;
        let source = archive(
            game,
            &[
                ("broken.bot", b"not a robot"),
                ("__MACOSX/ignored.bot", &robot("Ignored")),
                ("Components/wheel.txt", b"new"),
            ],
        );
        assert!(install_file(&source, game).is_err());
        assert!(!game.join("Components").exists());
        assert!(!game.join("Robot Designs").exists());
        fs::write(&source, b"not a ZIP").unwrap();
        assert!(install_file(&source, game).is_err());
    }
}
