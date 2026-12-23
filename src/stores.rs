use crate::{
    db::{Db, Game},
    os, steam,
};
pub(crate) mod probe;
use serde_json::Value;
use std::{
    collections::HashSet,
    env, fs,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Store {
    Steam,
    Gog,
    Epic,
    Riot,
    Ea,
}

impl Store {
    pub const ALL: [Self; 5] = [Self::Steam, Self::Gog, Self::Epic, Self::Riot, Self::Ea];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Steam => "steam",
            Self::Gog => "gog",
            Self::Epic => "epic",
            Self::Riot => "riot",
            Self::Ea => "ea",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|store| store.key() == key)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Steam => "Steam",
            Self::Gog => "GOG",
            Self::Epic => "Epic Games",
            Self::Riot => "Riot Games",
            Self::Ea => "EA app",
        }
    }

    pub fn executable(self) -> Option<PathBuf> {
        if self == Self::Steam {
            return os::steam_path().map(|p| p.join("steam.exe"));
        }
        let candidates: &[(&str, &str)] = match self {
            Self::Gog => &[
                ("ProgramFiles", "GOG Galaxy/GalaxyClient.exe"),
                ("ProgramFiles(x86)", "GOG Galaxy/GalaxyClient.exe"),
            ],
            Self::Epic => &[
                ("LOCALAPPDATA", "Epic Games/Launcher/EpicGamesLauncher.exe"),
                (
                    "ProgramFiles(x86)",
                    "Epic Games/Launcher/Portal/Binaries/Win64/EpicGamesLauncher.exe",
                ),
                (
                    "ProgramFiles",
                    "Epic Games/Launcher/Portal/Binaries/Win64/EpicGamesLauncher.exe",
                ),
            ],
            Self::Ea => &[(
                "ProgramFiles",
                "Electronic Arts/EA Desktop/EA Desktop/EADesktop.exe",
            )],
            _ => &[],
        };
        if self == Self::Riot {
            program_data().and_then(|root| riot_client(&root))
        } else {
            candidates
                .iter()
                .filter_map(|(var, path)| {
                    env::var_os(var).map(|root| PathBuf::from(root).join(path))
                })
                .find(|path| path.is_file())
        }
    }
    pub fn open(self) -> Result<(), String> {
        if self == Self::Steam {
            return os::launch("steam://open/games", "", "").map(|_| ());
        }
        if let Some(client) = self.executable() {
            return os::launch(&client.to_string_lossy(), "", "").map(|_| ());
        }
        if self == Self::Epic {
            return os::launch("com.epicgames.launcher://library", "", "").map(|_| ());
        }
        Err(format!("No se encontró el cliente de {}.", self.name()))
    }
}

#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub struct GameSource {
    pub store: Option<Store>,
    pub product_id: String,
}

impl GameSource {
    pub fn new(store: Store, product_id: impl Into<String>) -> Self {
        Self {
            store: Some(store),
            product_id: product_id.into(),
        }
    }

    pub fn from_parts(store: &str, product_id: String) -> Self {
        Self {
            store: Store::from_key(store),
            product_id,
        }
    }

    pub fn store_key(&self) -> &'static str {
        self.store.map_or("", Store::key)
    }

    pub fn is_local(&self) -> bool {
        self.store.is_none() && self.product_id.is_empty()
    }

    // Preserve existing SQLite keys and their references during the migration.
    pub fn legacy_key(&self) -> String {
        match self.store {
            None | Some(Store::Steam) => self.product_id.clone(),
            Some(store) => format!("{}:{}", store.key(), self.product_id),
        }
    }
}

#[cfg(test)]
impl From<&str> for GameSource {
    fn from(key: &str) -> Self {
        if !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()) {
            return Self::new(Store::Steam, key);
        }
        if let Some((prefix, id)) = key.split_once(':')
            && let Some(store) = Store::from_key(prefix).filter(|s| *s != Store::Steam)
        {
            return Self::new(store, id);
        }
        Self::from_parts("", key.into())
    }
}

pub struct Discovery {
    pub installed: Vec<Game>,
    pub collections: Vec<(Store, Vec<Game>)>,
    pub unavailable: HashSet<GameSource>,
}

fn program_data() -> Option<PathBuf> {
    env::var_os("ProgramData").map(PathBuf::from)
}

pub fn discover(saved: &[Game]) -> Discovery {
    let mut result = Discovery {
        installed: vec![],
        collections: Vec::new(),
        unavailable: HashSet::new(),
    };
    for store in Store::ALL {
        let scan = discover_store(store, saved);
        result.installed.extend(scan.installed);
        result.unavailable.extend(scan.unavailable);
        result.collections.extend(scan.collections);
    }
    result
        .installed
        .sort_by_cached_key(|g| g.name.to_lowercase());
    result
}

pub fn discover_store(store: Store, saved: &[Game]) -> Discovery {
    let mut installed = Vec::new();
    let mut collection = None;
    let root = program_data().unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    match store {
        Store::Steam => {
            installed = steam::discover().unwrap_or_default();
            installed.retain(|game| game.source.product_id != "228980");
            collection = crate::catalog::steam_library();
        }
        Store::Epic => {
            installed.extend(read_epic(
                &root.join("Epic/EpicGamesLauncher/Data/Manifests"),
            ));
            installed.extend(crate::catalog::epic_installed());
            let mut unique = HashSet::new();
            installed.retain(|game| unique.insert(game.source.clone()));
            collection = crate::catalog::epic();
        }
        Store::Ea => installed = ea_installed(),
        Store::Riot => installed = read_riot(&root),
        Store::Gog => {
            let database = root.join("GOG.com/Galaxy/storage/galaxy-2.0.db");
            collection = gog_owned(&database);
            installed.extend(gog_installed(&database).into_iter().map(|mut game| {
                if let Some(owned) = collection
                    .as_ref()
                    .and_then(|games| games.iter().find(|owned| owned.source == game.source))
                {
                    game.auto_cover.clone_from(&owned.auto_cover);
                }
                game
            }));
        }
    }
    for game in &mut installed {
        if game.auto_background.is_empty() && !game.folder.is_empty() {
            game.auto_background = steam::local_background(Path::new(&game.folder));
        }
    }
    let keys: HashSet<_> = installed.iter().map(|game| &game.source).collect();
    let missing = |path: &Path| {
        fs::metadata(path).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    };
    let unavailable = saved
        .iter()
        .filter(|game| {
            let folder = Path::new(&game.folder);
            let executable = Path::new(&game.launch);
            game.source.store == Some(store)
                && !keys.contains(&game.source)
                && folder.is_absolute()
                && folder.ancestors().last().is_some_and(Path::is_dir)
                && (missing(folder) || (executable.is_absolute() && missing(executable)))
        })
        .map(|game| game.source.clone())
        .collect();
    installed.sort_by_cached_key(|game| game.name.to_lowercase());
    Discovery {
        installed,
        collections: collection.into_iter().map(|games| (store, games)).collect(),
        unavailable,
    }
}

fn json_file(path: &Path) -> Option<Value> {
    if fs::metadata(path).ok()?.len() > 2 * 1024 * 1024 {
        return None;
    }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

pub fn gog_owns(id: u64) -> bool {
    let root = program_data().unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    Db::read_external_with(
        &root.join("GOG.com/Galaxy/storage/galaxy-2.0.db"),
        "SELECT 1 FROM LicensedReleases lic
         JOIN LibraryReleases l ON l.id=lic.libraryId
         JOIN ReleaseProperties props ON props.releaseKey=l.releaseKey
         JOIN GamePieces piece ON piece.releaseKey=l.releaseKey
         JOIN GamePieceTypes kind ON kind.id=piece.gamePieceTypeId
         WHERE l.releaseKey=?1 AND lic.isOwned=1 AND props.isDlc=0 AND props.isVisibleInLibrary=1
           AND kind.type='title' AND (piece.userId=l.userId OR piece.userId IS NULL)
         LIMIT 1",
        &[&format!("gog_{id}")],
    )
    .is_ok_and(|rows| !rows.is_empty())
}

fn gog_owned(path: &Path) -> Option<Vec<Game>> {
    let rows = Db::read_external(
        path,
        "SELECT l.releaseKey, piece.value, (
            SELECT image.value FROM GamePieces image JOIN GamePieceTypes imageKind ON imageKind.id=image.gamePieceTypeId
            WHERE image.releaseKey=l.releaseKey AND imageKind.type='originalImages'
              AND (image.userId=l.userId OR image.userId IS NULL)
            ORDER BY image.userId IS NULL, image.languageId IS NOT NULL LIMIT 1)
         FROM LicensedReleases lic JOIN LibraryReleases l ON l.id=lic.libraryId
         JOIN ReleaseProperties props ON props.releaseKey=l.releaseKey
         JOIN GamePieces piece ON piece.releaseKey=l.releaseKey
         JOIN GamePieceTypes kind ON kind.id=piece.gamePieceTypeId
         WHERE lic.isOwned=1 AND props.isDlc=0 AND props.isVisibleInLibrary=1
           AND kind.type='title' AND l.releaseKey LIKE 'gog_%'
           AND (piece.userId=l.userId OR piece.userId IS NULL)
         ORDER BY l.releaseKey, piece.userId IS NULL, piece.languageId IS NOT NULL",
    )
    .ok()?;
    let mut seen = HashSet::new();
    Some(
        rows.into_iter()
            .filter_map(|row| {
                let id = row[0].strip_prefix("gog_")?.parse::<u64>().ok()?;
                let title: Value = serde_json::from_str(&row[1]).ok()?;
                let name = title["title"].as_str()?.trim();
                if name.is_empty() || !seen.insert(id) {
                    return None;
                }
                Some(Game {
                    source: GameSource::new(Store::Gog, id.to_string()),
                    name: name.into(),
                    auto_cover: serde_json::from_str::<Value>(&row[2])
                        .ok()
                        .and_then(|images| images["verticalCover"].as_str().map(str::to_owned))
                        .unwrap_or_default(),
                    ..Game::default()
                })
            })
            .collect(),
    )
}

fn gog_installed(path: &Path) -> Vec<Game> {
    let Ok(rows) = Db::read_external(
        path,
        "SELECT productId,installationPath FROM InstalledBaseProducts",
    ) else {
        return Vec::new();
    };
    rows.into_iter()
        .filter_map(|row| gog_game(row[0].parse().ok()?, &row[1]))
        .collect()
}

fn gog_game(id: u64, location: &str) -> Option<Game> {
    let folder = Path::new(location);
    if !folder.is_absolute() {
        return None;
    }
    let info = json_file(&folder.join(format!("goggame-{id}.info")))?;
    let name = info["name"].as_str()?.trim();
    let tasks = info["playTasks"].as_array()?;
    let task = tasks
        .iter()
        .find(|task| task["isPrimary"].as_bool() == Some(true))?;
    let exe = Path::new(task["path"].as_str()?);
    if !exe
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    let exe = folder.join(exe);
    if name.is_empty()
        || !exe.is_file()
        || !exe
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return None;
    }
    Some(Game {
        source: GameSource::new(Store::Gog, id.to_string()),
        name: name.into(),
        launch: exe.to_string_lossy().into_owned(),
        folder: location.to_owned(),
        args: task["arguments"].as_str().unwrap_or("").into(),
        process: exe.to_string_lossy().into_owned(),
        ..Game::default()
    })
}

const RIOT: [(&str, &str, &str); 3] = [
    ("league_of_legends", "League of Legends", "LeagueClient.exe"),
    ("teamfighttactics", "Teamfight Tactics", "LeagueClient.exe"),
    (
        "valorant",
        "VALORANT",
        "ShooterGame/Binaries/Win64/VALORANT-Win64-Shipping.exe",
    ),
];

pub fn riot_catalog() -> Vec<Game> {
    RIOT.into_iter()
        .map(|(id, name, _)| Game {
            source: GameSource::new(Store::Riot, id),
            name: name.into(),
            ..Game::default()
        })
        .collect()
}

fn riot_client(root: &Path) -> Option<PathBuf> {
    let info = json_file(&root.join("Riot Games/RiotClientInstalls.json"))?;
    let path = PathBuf::from(info["rc_live"].as_str()?);
    (path.is_absolute() && path.is_file()).then_some(path)
}

fn read_riot(root: &Path) -> Vec<Game> {
    let Some(client) = riot_client(root) else {
        return Vec::new();
    };
    RIOT.into_iter()
        .filter_map(|(id, name, exe)| riot_game(root, &client, id, name, exe))
        .collect()
}

fn riot_game(root: &Path, client: &Path, id: &str, name: &str, exe: &str) -> Option<Game> {
    let metadata = root.join("Riot Games/Metadata");
    let patch = format!("{id}.live");
    let settings = metadata
        .join(&patch)
        .join(format!("{patch}.product_settings.yaml"));
    if fs::metadata(&settings).ok()?.len() > 128 * 1024 {
        return None;
    }
    let yaml = fs::read_to_string(settings).ok()?;
    let install = yaml.lines().find_map(|line| {
        line.trim_start()
            .strip_prefix("product_install_full_path:")
            .map(|value| value.trim().trim_matches(['\'', '"']))
    })?;
    let folder = Path::new(install);
    let process = folder.join(exe);
    if !folder.is_absolute() || !process.is_file() {
        return None;
    }
    Some(Game {
        source: GameSource::new(Store::Riot, id),
        name: name.into(),
        launch: client.to_string_lossy().into_owned(),
        folder: install.into(),
        args: format!("--launch-product={id} --launch-patchline=live"),
        process: process.to_string_lossy().into_owned(),
        ..Game::default()
    })
}

fn ea_installed() -> Vec<Game> {
    let mut seen = HashSet::new();
    os::ea_uninstall_entries(None)
        .into_iter()
        .filter_map(|(name, folder, icon)| ea_game(name, folder, icon))
        .filter(|game| seen.insert(game.source.clone()))
        .collect()
}

fn ea_game(name: String, folder: String, icon: String) -> Option<Game> {
    let folder = PathBuf::from(folder);
    let launcher = icon.trim_start_matches('"').split(['"', ',']).next()?;
    let exe = PathBuf::from(launcher);
    if !folder.is_absolute()
        || !folder.join("__Installer/installerdata.xml").is_file()
        || !exe.is_absolute()
        || !exe.is_file()
        || !exe
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        || !exe
            .canonicalize()
            .ok()?
            .starts_with(folder.canonicalize().ok()?)
    {
        return None;
    }
    let key = exe.to_string_lossy().to_lowercase();
    Some(Game {
        source: GameSource::new(Store::Ea, key),
        name,
        launch: exe.to_string_lossy().into_owned(),
        folder: folder.to_string_lossy().into_owned(),
        process: exe.to_string_lossy().into_owned(),
        ..Game::default()
    })
}

fn read_epic(directory: &Path) -> Vec<Game> {
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("item"))
                || entry.metadata().ok()?.len() > 2 * 1024 * 1024
            {
                return None;
            }
            let content = fs::read(path).ok()?;
            let value = serde_json::from_slice(&content).ok()?;
            epic_game(&value)
        })
        .collect()
}

pub(crate) fn epic_game(value: &Value) -> Option<Game> {
    if value["bIsIncompleteInstall"].as_bool() == Some(true)
        || !value["AppCategories"]
            .as_array()?
            .iter()
            .any(|category| category.as_str() == Some("games"))
    {
        return None;
    }
    let field = |name: &str| value[name].as_str().filter(|text| !text.trim().is_empty());
    let token = |name: &str| {
        field(name).filter(|id| {
            id.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        })
    };
    let namespace = token("CatalogNamespace")?;
    let item = token("CatalogItemId")?;
    let artifact = token("AppName")?;
    let name = field("DisplayName")?;
    let install = Path::new(field("InstallLocation")?);
    let executable = Path::new(field("LaunchExecutable")?);
    if !install.is_absolute()
        || !executable
            .components()
            .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
        || !install.join(executable).is_file()
    {
        return None;
    }
    // Epic's Red Dead manifest points to the Rockstar bootstrapper.
    let rdr = install.join("RDR2.exe");
    let process = if artifact.eq_ignore_ascii_case("Heather") && rdr.is_file() {
        rdr.to_string_lossy().into_owned()
    } else {
        String::new()
    };
    Some(Game {
        source: GameSource::new(Store::Epic, format!("{namespace}:{item}:{artifact}")),
        name: name.into(),
        launch: format!(
            "com.epicgames.launcher://apps/{namespace}%3A{item}%3A{artifact}?action=launch&silent=true"
        ),
        folder: install.to_string_lossy().into_owned(),
        process,
        ..Game::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epic_requires_an_installed_game_and_uses_the_store_protocol() {
        let executable = env::current_exe().unwrap();
        let mut manifest = serde_json::json!({
            "DisplayName": "Juego Epic", "AppName": "Artifact", "CatalogNamespace": "Space",
            "CatalogItemId": "Item", "AppCategories": ["applications", "games"],
            "InstallLocation": executable.parent().unwrap(),
            "LaunchExecutable": executable.file_name().unwrap().to_string_lossy(),
            "bIsIncompleteInstall": false, "bIsManaged": false
        });
        let game = epic_game(&manifest).unwrap();
        assert_eq!(game.source.legacy_key(), "epic:Space:Item:Artifact");
        assert_eq!(
            game.launch,
            "com.epicgames.launcher://apps/Space%3AItem%3AArtifact?action=launch&silent=true"
        );
        manifest["bIsIncompleteInstall"] = Value::Bool(true);
        assert!(epic_game(&manifest).is_none());
        manifest["bIsIncompleteInstall"] = Value::Bool(false);
        manifest["AppCategories"] = serde_json::json!(["engines"]);
        assert!(epic_game(&manifest).is_none());
    }
}
