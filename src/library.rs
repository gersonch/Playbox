use crate::db::Game;
use std::{
    fs,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};

pub struct Scan {
    pub candidates: Vec<PathBuf>,
    pub limited: bool,
}

pub fn scan(root: &Path) -> Result<Scan, String> {
    let mut pending = vec![(root.to_owned(), 0)];
    let mut candidates = Vec::new();
    let mut limited = false;
    let mut examined = 0;
    'search: while let Some((folder, depth)) = pending.pop() {
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if depth == 0 => return Err(format!("No se pudo leer la carpeta: {error}")),
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            examined += 1;
            if examined > 30_000 || candidates.len() >= 500 {
                limited = true;
                break 'search;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                let name = entry.file_name();
                if name.to_string_lossy().starts_with('.')
                    || entry
                        .metadata()
                        .map_or(true, |metadata| metadata.file_attributes() & 0x400 != 0)
                {
                    continue;
                }
                if depth < 8 {
                    pending.push((path, depth + 1));
                } else {
                    limited = true;
                }
            } else if kind.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("lnk")
                    })
            {
                let stem = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_lowercase();
                if ![
                    "unins",
                    "setup",
                    "install",
                    "crashreport",
                    "unitycrash",
                    "vcredist",
                    "dxsetup",
                    "easyanticheat",
                    "unrealprereq",
                ]
                .iter()
                .any(|prefix| stem.starts_with(prefix))
                {
                    candidates.push(path);
                }
            }
        }
    }
    candidates.sort_by_cached_key(|path| path.to_string_lossy().to_lowercase());
    Ok(Scan {
        candidates,
        limited,
    })
}

fn path_key(path: &str) -> String {
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn name_key(name: &str) -> String {
    name.chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn duplicates(first: &Game, second: &Game) -> bool {
    if first.id == second.id {
        return false;
    }
    let a = path_key(&first.launch);
    let b = path_key(&second.launch);
    if !a.is_empty() && a == b {
        return true;
    }

    let first_local = first.source.is_local();
    let second_local = second.source.is_local();
    let first_folder = path_key(&first.folder);
    let second_folder = path_key(&second.folder);
    if first_local != second_local {
        let (install, executable) = if first_local {
            (&second_folder, &a)
        } else {
            (&first_folder, &b)
        };
        if !install.is_empty()
            && executable
                .strip_prefix(install)
                .is_some_and(|tail| tail.starts_with('\\'))
        {
            return true;
        }
    }
    let name = name_key(&first.name);
    let same_location = !first_folder.is_empty() && first_folder == second_folder;
    name.chars().count() >= 3
        && name == name_key(&second.name)
        && (!first_local || !second_local || same_location)
}

pub fn already_added(candidate: &Game, existing: &Game) -> bool {
    if candidate.source == existing.source {
        return true;
    }
    if !existing.source.is_local() {
        return false;
    }
    let launch = path_key(&existing.launch);
    let detected = path_key(if candidate.process.is_empty() {
        &candidate.launch
    } else {
        &candidate.process
    });
    let folder = path_key(&candidate.folder);
    !launch.is_empty()
        && (launch == detected
            || (!folder.is_empty()
                && launch
                    .strip_prefix(&folder)
                    .is_some_and(|tail| tail.starts_with('\\'))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_games_in_nested_folders_and_skips_installers() {
        let root = std::env::temp_dir().join(format!("playbox-scan-{}", std::process::id()));
        let nested = root.join("Star Runner").join("bin");
        fs::create_dir(&root).unwrap();
        fs::create_dir_all(&nested).unwrap();
        let game = nested.join("StarRunner.exe");
        let installer = nested.join("uninstall.exe");
        fs::write(&game, b"").unwrap();
        fs::write(&installer, b"").unwrap();
        let results = scan(&root).unwrap();
        fs::remove_file(&game).unwrap();
        fs::remove_file(&installer).unwrap();
        fs::remove_dir(&nested).unwrap();
        fs::remove_dir(nested.parent().unwrap()).unwrap();
        fs::remove_dir(&root).unwrap();
        assert!(!results.limited);
        assert_eq!(results.candidates, [game]);
    }

    #[test]
    fn matches_an_executable_in_the_store_install_but_not_in_a_similarly_named_folder() {
        let store = Game {
            id: 1,
            source: "42".into(),
            folder: "C:/Games/Star Runner".into(),
            name: "Star Runner".into(),
            ..Game::default()
        };
        let mut local = Game {
            id: 2,
            name: "StarRunner64".into(),
            launch: "c:/games/star runner/bin/StarRunner64.exe".into(),
            ..Game::default()
        };
        assert!(duplicates(&store, &local));
        local.launch = "c:/games/star runner demo/bin/StarRunner64.exe".into();
        assert!(!duplicates(&store, &local));
    }
}
