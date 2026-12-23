use crate::{
    db::Game,
    os,
    stores::{GameSource, Store},
};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

pub(crate) enum Value {
    Text(String),
    Object(Vec<(String, Value)>),
}

impl Value {
    pub(crate) fn text(&self, key: &str) -> Option<&str> {
        let Self::Text(text) = self.get(key)? else {
            return None;
        };
        Some(text)
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        let Self::Object(pairs) = self else {
            return None;
        };
        pairs
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    }
}

enum Token {
    Word(String),
    Open,
    Close,
}

fn tokens(content: &str) -> Vec<Token> {
    let mut chars = content.trim_start_matches('\u{feff}').chars().peekable();
    let mut result = Vec::new();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {}
            '/' if chars.peek() == Some(&'/') => {
                for ch in chars.by_ref() {
                    if ch == '\n' {
                        break;
                    }
                }
            }
            '{' => result.push(Token::Open),
            '}' => result.push(Token::Close),
            '"' => {
                let mut word = String::new();
                while let Some(ch) = chars.next() {
                    match ch {
                        '"' => break,
                        '\\' if matches!(chars.peek(), Some('\\' | '"')) => {
                            word.push(chars.next().unwrap_or_default());
                        }
                        _ => word.push(ch),
                    }
                }
                result.push(Token::Word(word));
            }
            _ => {
                let mut word = String::from(c);
                while let Some(ch) =
                    chars.next_if(|c| !c.is_whitespace() && !matches!(c, '{' | '}' | '"'))
                {
                    word.push(ch);
                }
                result.push(Token::Word(word));
            }
        }
    }
    result
}

fn parse(tokens: &mut impl Iterator<Item = Token>, depth: u8) -> Option<Value> {
    if depth > 32 {
        return None;
    }
    let mut pairs = Vec::new();
    while let Some(token) = tokens.next() {
        let key = match token {
            Token::Word(key) => key,
            Token::Close if depth > 0 => return Some(Value::Object(pairs)),
            _ => return None,
        };
        let value = match tokens.next()? {
            Token::Word(value) => Value::Text(value),
            Token::Open => parse(tokens, depth + 1)?,
            Token::Close => return None,
        };
        pairs.push((key, value));
    }
    (depth == 0).then_some(Value::Object(pairs))
}

pub(crate) fn read(path: &Path) -> Option<Value> {
    if fs::metadata(path).ok()?.len() > 16 * 1024 * 1024 {
        return None;
    }
    let source = fs::read_to_string(path).ok()?;
    parse(&mut tokens(&source).into_iter(), 0)
}

pub(crate) fn cover(steam: &Path, id: &str) -> String {
    let cache = steam.join("appcache/librarycache");
    let legacy = cache.join(format!("{id}_library_600x900.jpg"));
    if legacy.is_file() {
        return legacy.to_string_lossy().into_owned();
    }
    let modern = cache.join(id);
    let candidates = fs::read_dir(&modern)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path());
    std::iter::once(modern)
        .chain(candidates)
        .flat_map(|path| {
            [
                "library_600x900.jpg",
                "library_600x900.png",
                "library_600x900_2x.jpg",
                "header.jpg",
            ]
            .map(|name| path.join(name))
        })
        .find(|path| path.is_file())
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn valid_background(path: &Path) -> bool {
    image::image_dimensions(path).is_ok_and(|(width, height)| {
        width >= 960 && height >= 540 && width as f64 / height as f64 >= 1.5
    })
}

pub fn local_background(folder: &Path) -> String {
    let mut dirs = vec![folder.to_path_buf()];
    for child in ["assets", "images", "media", "Screenshots"] {
        dirs.push(folder.join(child));
    }
    dirs.into_iter()
        .flat_map(|dir| {
            [
                "background.webp",
                "background.jpg",
                "background.png",
                "wallpaper.webp",
                "wallpaper.jpg",
                "wallpaper.png",
                "library_hero.webp",
                "library_hero.jpg",
                "library_hero.png",
                "hero.webp",
                "hero.jpg",
                "banner.webp",
                "banner.jpg",
            ]
            .map(|name| dir.join(name))
        })
        .find(|path| path.is_file() && valid_background(path))
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn steam_background(steam: &Path, id: &str, folder: &Path) -> String {
    let cache = steam.join("appcache/librarycache");
    let modern = cache.join(id);
    let mut dirs = vec![modern.clone()];
    if let Ok(entries) = fs::read_dir(&modern) {
        dirs.extend(
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_dir()),
        );
    }
    let names = [
        "library_hero.webp",
        "library_hero.jpg",
        "library_hero.png",
        "library_hero_2x.jpg",
        "hero.webp",
        "hero.jpg",
        "library_header.webp",
        "library_header.jpg",
    ];
    if let Some(path) = dirs
        .into_iter()
        .flat_map(|dir| names.map(|name| dir.join(name)))
        .find(|path| path.is_file() && valid_background(path))
    {
        return path.to_string_lossy().into_owned();
    }
    local_background(folder)
}

pub fn discover() -> Result<Vec<Game>, String> {
    let steam = os::steam_path().ok_or("Windows no reporta una instalación de Steam.")?;
    discover_at(&steam)
}

fn libraries(steam: &Path) -> Vec<PathBuf> {
    let mut libraries = vec![steam.to_path_buf()];
    if let Some(Value::Object(entries)) = read(&steam.join("steamapps/libraryfolders.vdf"))
        .and_then(|doc| match doc {
            Value::Object(mut entries) => entries.pop().map(|(_, value)| value),
            _ => None,
        })
    {
        for (key, value) in entries {
            if key.parse::<u32>().is_err() {
                continue;
            }
            let path = match &value {
                Value::Text(path) => Some(path.as_str()),
                _ => value.text("path"),
            };
            if let Some(path) = path {
                let path = PathBuf::from(path);
                if path.is_absolute() && !libraries.contains(&path) {
                    libraries.push(path);
                }
            }
        }
    }

    libraries
}

pub fn install_sample(id: &str) -> Option<crate::updates::Sample> {
    use crate::updates::{Phase, Sample, sources};
    let id = id.parse::<u32>().ok()?;
    for root in libraries(&os::steam_path()?) {
        let path = root.join("steamapps").join(format!("appmanifest_{id}.acf"));
        let Some(doc) = read(&path) else { continue };
        let Some(state) = doc.get("AppState") else {
            continue;
        };
        if state.text("appid")?.parse::<u32>().ok()? != id {
            continue;
        }
        let number = |key: &str| state.text(key)?.parse::<u64>().ok();
        if let Some(sample) = sources::steam_sample(number) {
            return Some(sample);
        }
        if number("StateFlags") == Some(4) {
            return Some(Sample::new(Phase::Completed));
        }
    }
    None
}

pub fn installed_game(id: &str) -> Option<Game> {
    let id = id.parse::<u32>().ok()?.to_string();
    if id == "228980" {
        return None;
    }
    let steam = os::steam_path()?;
    libraries(&steam).into_iter().find_map(|root| {
        let apps = root.join("steamapps");
        let doc = read(&apps.join(format!("appmanifest_{id}.acf")))?;
        let state = doc.get("AppState")?;
        if state.text("appid")? != id || state.text("StateFlags")?.parse::<u32>().ok()? != 4 {
            return None;
        }
        manifest_game(&steam, &apps, state)
    })
}

fn manifest_game(steam: &Path, apps: &Path, state: &Value) -> Option<Game> {
    use std::path::Component;
    let id = state.text("appid")?;
    id.parse::<u32>().ok()?;
    let name = state.text("name")?;
    let directory = Path::new(state.text("installdir")?);
    let mut parts = directory.components();
    if name.trim().is_empty()
        || !matches!(parts.next(), Some(Component::Normal(_)))
        || parts.next().is_some()
        || state.text("StateFlags")?.parse::<u32>().ok()? & 4 == 0
    {
        return None;
    }
    let folder = apps.join("common").join(directory);
    if !folder.is_dir() {
        return None;
    }
    Some(Game {
        source: GameSource::new(Store::Steam, id),
        name: name.into(),
        launch: format!("steam://rungameid/{id}"),
        folder: folder.to_string_lossy().into_owned(),
        auto_cover: cover(steam, id),
        auto_background: steam_background(steam, id, &folder),
        ..Game::default()
    })
}

pub fn busy(root: &Path) -> bool {
    for library in libraries(root) {
        let Ok(entries) = fs::read_dir(library.join("steamapps")) else {
            continue;
        };
        for entry in entries.flatten() {
            if !entry
                .file_name()
                .to_string_lossy()
                .starts_with("appmanifest_")
                || entry.path().extension().is_none_or(|v| v != "acf")
            {
                continue;
            }
            let flags = read(&entry.path())
                .and_then(|v| v.get("AppState")?.text("StateFlags")?.parse::<u32>().ok());
            if flags
                .is_none_or(|f| f & (256 | 512 | 1024 | 131072 | 1048576 | 2097152 | 4194304) != 0)
            {
                return true;
            }
        }
    }
    false
}
fn discover_at(steam: &Path) -> Result<Vec<Game>, String> {
    let libraries = libraries(steam);
    let mut games = Vec::new();
    let mut seen = HashSet::new();
    for library in libraries {
        let apps = library.join("steamapps");
        let Ok(entries) = fs::read_dir(&apps) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !entry
                .file_name()
                .to_string_lossy()
                .starts_with("appmanifest_")
                || path.extension().is_none_or(|x| x != "acf")
            {
                continue;
            }
            let Some(doc) = read(&path) else { continue };
            let Some(state) = doc.get("AppState") else {
                continue;
            };
            if let Some(game) = manifest_game(steam, &apps, state)
                && seen.insert(game.source.clone())
            {
                games.push(game);
            }
        }
    }
    Ok(games)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_installed_games_in_a_second_library_and_finds_their_covers() {
        let root = std::env::temp_dir().join(format!(
            "medula-steam-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                if let (Ok(temp), Ok(fixture)) =
                    (std::env::temp_dir().canonicalize(), self.0.canonicalize())
                    && fixture.parent() == Some(temp.as_path())
                    && fixture.file_name() == self.0.file_name()
                {
                    let _ = fs::remove_dir_all(fixture);
                }
            }
        }
        let fixture = Fixture(root);
        let steam = fixture.0.join("Steam");
        let second = fixture.0.join("Biblioteca 2");
        let cache = steam.join("appcache/librarycache/42/carpeta");
        fs::create_dir_all(steam.join("steamapps")).unwrap();
        fs::create_dir_all(second.join("steamapps/common/Juego local")).unwrap();
        fs::create_dir_all(&cache).unwrap();
        fs::write(
            steam.join("steamapps/libraryfolders.vdf"),
            format!(
                r#""libraryfolders" {{ "1" {{ "path" "{}" }} }}"#,
                second.display().to_string().replace('\\', "\\\\"),
            ),
        )
        .unwrap();
        fs::write(second.join("steamapps/appmanifest_42.acf"),
            r#""AppState" { "appid" "42" "name" "Juego local" "installdir" "Juego local" "StateFlags" "4" }"#,
        ).unwrap();
        fs::write(second.join("steamapps/appmanifest_43.acf"),
            r#""AppState" { "appid" "43" "name" "Descarga incompleta" "installdir" "Juego local" "StateFlags" "2" }"#,
        ).unwrap();
        let cover = cache.join("library_600x900.png");
        fs::write(&cover, b"placeholder for the path test").unwrap();

        let games = discover_at(&steam).unwrap();
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].launch, "steam://rungameid/42");
        assert_eq!(Path::new(&games[0].auto_cover), cover);
    }

    #[test]
    fn library_format_accepts_spaces_and_escaped_windows_paths() {
        let source = r#"// local comment
            "libraryfolders" { "0" { "path" "D:\\Video Games\\Steam" } "1" "E:\\Steam" }"#;
        let doc = parse(&mut tokens(source).into_iter(), 0).unwrap();
        let library = doc.get("libraryfolders").unwrap();
        assert_eq!(
            library.get("0").unwrap().text("path"),
            Some(r"D:\Video Games\Steam")
        );
        assert_eq!(library.text("1"), Some(r"E:\Steam"));
    }
}
