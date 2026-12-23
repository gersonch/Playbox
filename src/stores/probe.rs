//! Per-request installation checks. Store metadata can change during downloads.
use super::*;
use std::{
    collections::HashMap,
    time::{Duration, Instant, SystemTime},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Storage::FileSystem::{
        FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
        FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
    },
    System::Threading::WaitForSingleObject,
};

pub(crate) struct InstallProbe {
    root: PathBuf,
    epic: EpicProbe,
    ea: EaProbe,
}

impl InstallProbe {
    pub(crate) fn new() -> Self {
        Self {
            root: program_data().unwrap_or_else(|| PathBuf::from(r"C:\ProgramData")),
            epic: EpicProbe::default(),
            ea: EaProbe::default(),
        }
    }

    pub(crate) fn find(&mut self, wanted: &Game) -> Option<Game> {
        match wanted.source.store? {
            Store::Steam => steam::installed_game(&wanted.source.product_id),
            Store::Epic => self.epic.find(&self.root, wanted),
            Store::Gog => {
                let id = wanted.source.product_id.parse::<u64>().ok()?;
                let db = self.root.join("GOG.com/Galaxy/storage/galaxy-2.0.db");
                Db::read_external_with(
                    &db,
                    "SELECT installationPath FROM InstalledBaseProducts WHERE productId=?1",
                    &[&id.to_string()],
                )
                .ok()?
                .into_iter()
                .find_map(|row| gog_game(id, &row[0]))
            }
            Store::Riot => {
                let product = wanted.source.product_id.as_str();
                let (id, name, exe) = RIOT.into_iter().find(|(id, _, _)| *id == product)?;
                riot_game(&self.root, &riot_client(&self.root)?, id, name, exe)
            }
            Store::Ea => self.ea.find(wanted),
        }
    }
}

type Stamp = (SystemTime, u64);
fn stamp(metadata: fs::Metadata) -> Option<Stamp> {
    Some((metadata.modified().ok()?, metadata.len()))
}

#[derive(Default)]
struct EpicProbe {
    manifests: HashMap<PathBuf, (Stamp, Option<Value>)>,
    watch: Option<ManifestWatch>,
    ledger_stamp: Option<Stamp>,
    ledger_record: Option<Value>,
}

impl EpicProbe {
    fn find(&mut self, root: &Path, wanted: &Game) -> Option<Game> {
        let directory = root.join("Epic/EpicGamesLauncher/Data/Manifests");
        let ledger = crate::catalog::epic_root().map(|root| root.join("installations.jsonl"));
        self.find_at(&directory, ledger.as_deref(), wanted)
    }

    fn find_at(&mut self, directory: &Path, ledger: Option<&Path>, wanted: &Game) -> Option<Game> {
        let mut id = wanted.source.product_id.split(':');
        let identity = (id.next()?, id.next()?, id.next()?);
        if id.next().is_some() {
            return None;
        }
        let refresh = match self.watch.as_ref().and_then(ManifestWatch::changed) {
            Some(refresh) => refresh,
            None => {
                self.watch = ManifestWatch::open(directory);
                true
            }
        };
        if refresh {
            self.refresh_manifests(directory, identity);
        }
        let mut matches = self
            .manifests
            .values()
            .filter_map(|(_, v)| v.as_ref())
            .peekable();
        if matches.peek().is_some() {
            // The exact manifest takes precedence, including when incomplete.
            return matches.find_map(epic_game);
        }

        // The compact ledger is shared by all games. Re-read it only on change,
        // ignore unrelated records and use the title already in Playbox.
        self.ledger_game(ledger?, identity, &wanted.name)
    }

    fn refresh_manifests(&mut self, directory: &Path, identity: (&str, &str, &str)) {
        let mut files = HashSet::new();
        if let Ok(entries) = fs::read_dir(directory) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("item"))
                {
                    continue;
                }
                let Some(version) = entry.metadata().ok().and_then(stamp) else {
                    continue;
                };
                files.insert(path.clone());
                if self
                    .manifests
                    .get(&path)
                    .is_some_and(|(old, _)| *old == version)
                {
                    continue;
                }
                self.manifests.remove(&path);
                if let Some(value) = json_file(&path) {
                    let matches =
                        epic_identity(&value, ["CatalogNamespace", "CatalogItemId", "AppName"])
                            == Some(identity);
                    self.manifests
                        .insert(path, (version, matches.then_some(value)));
                }
            }
        }
        self.manifests.retain(|path, _| files.contains(path));
    }

    fn ledger_game(
        &mut self,
        ledger: &Path,
        identity: (&str, &str, &str),
        name: &str,
    ) -> Option<Game> {
        let version = fs::metadata(ledger).ok().and_then(stamp);
        if version != self.ledger_stamp {
            self.ledger_record = None;
            self.ledger_stamp = None;
            if let Some(bytes) = version.and_then(|_| crate::catalog::small(ledger)) {
                for row in bytes
                    .split(|&byte| byte == b'\n')
                    .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
                {
                    if epic_identity(&row, ["namespace", "itemId", "artifactId"]) == Some(identity)
                    {
                        self.ledger_record = Some(row);
                    }
                }
                self.ledger_stamp = version;
            }
        }
        let row = self.ledger_record.as_ref()?;
        if row["complete"] != true {
            return None;
        }
        epic_game(&serde_json::json!({
            "AppCategories":["games"], "DisplayName":name, "CatalogNamespace":identity.0,
            "CatalogItemId":identity.1, "AppName":identity.2, "InstallLocation":row["dir"],
            "LaunchExecutable":row["launchExecutable"]
        }))
    }
}

struct ManifestWatch(HANDLE);

impl ManifestWatch {
    fn open(directory: &Path) -> Option<Self> {
        let handle = unsafe {
            FindFirstChangeNotificationW(
                os::wide(directory).as_ptr(),
                0,
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_LAST_WRITE
                    | FILE_NOTIFY_CHANGE_SIZE,
            )
        };
        (handle != INVALID_HANDLE_VALUE && !handle.is_null()).then(|| Self(handle))
    }

    fn changed(&self) -> Option<bool> {
        match unsafe { WaitForSingleObject(self.0, 0) } {
            WAIT_TIMEOUT => Some(false),
            WAIT_OBJECT_0 => (unsafe { FindNextChangeNotification(self.0) } != 0).then_some(true),
            _ => None,
        }
    }
}

impl Drop for ManifestWatch {
    fn drop(&mut self) {
        unsafe { FindCloseChangeNotification(self.0) };
    }
}

fn epic_identity<'a>(value: &'a Value, fields: [&str; 3]) -> Option<(&'a str, &'a str, &'a str)> {
    Some((
        value[fields[0]].as_str()?,
        value[fields[1]].as_str()?,
        value[fields[2]].as_str()?,
    ))
}

#[derive(Default)]
struct EaProbe {
    watch: Option<[os::UninstallWatch; 2]>,
    candidates: Vec<(String, String, String)>,
    retry_at: Option<Instant>,
}

impl EaProbe {
    fn find(&mut self, wanted: &Game) -> Option<Game> {
        let now = Instant::now();
        let mut refresh = false;
        if let Some(watches) = &self.watch {
            let changes = watches.each_ref().map(os::UninstallWatch::changed);
            refresh = changes.contains(&Some(true));
            if changes.contains(&None) {
                self.watch = None;
                self.retry_at = None;
            }
        }
        if self.watch.is_none() && self.retry_at.is_none_or(|next| now >= next) {
            // Arm notifications before reading so a concurrent write isn't missed.
            self.watch = os::UninstallWatch::open();
            self.retry_at = Some(now + Duration::from_secs(10));
            refresh = true;
        }
        let by_name = wanted.source.product_id.starts_with("library:");
        if refresh {
            self.candidates = os::ea_uninstall_entries(by_name.then_some(wanted.name.as_str()));
            if !by_name {
                self.candidates.retain(|(_, _, icon)| {
                    let launcher = icon
                        .trim_start_matches('"')
                        .split(['"', ','])
                        .next()
                        .unwrap_or_default();
                    wanted.source.product_id == launcher.to_lowercase()
                });
            }
        }
        let mut candidates = self
            .candidates
            .iter()
            .cloned()
            .filter_map(|(name, folder, icon)| ea_game(name, folder, icon));
        let candidate = candidates.next()?;
        // Registry entries can appear in both views. Different paths with the
        // same title are ambiguous, so wait for explicit client confirmation.
        candidates
            .all(|other| other.source == candidate.source)
            .then_some(candidate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epic_probe_waits_for_the_exact_game_and_observes_manifest_changes() {
        let folder = env::temp_dir().join(format!("playbox-epic-probe-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let manifest_path = folder.join("target.item");
        let other_path = folder.join("other.item");
        let mut manifest = serde_json::json!({
            "CatalogNamespace":"test", "CatalogItemId":"one", "AppName":"target",
            "AppCategories":["games"], "DisplayName":"Demo", "bIsIncompleteInstall": true,
            "InstallLocation":folder, "LaunchExecutable":"Demo.exe"
        });
        let mut other = manifest.clone();
        other["CatalogItemId"] = serde_json::json!("two");
        other["bIsIncompleteInstall"] = serde_json::json!(false);
        fs::write(folder.join("Demo.exe"), []).unwrap();
        fs::write(&manifest_path, manifest.to_string()).unwrap();
        fs::write(&other_path, other.to_string()).unwrap();
        let wanted = Game {
            source: "epic:test:one:target".into(),
            name: "Demo".into(),
            ..Game::default()
        };
        let mut probe = EpicProbe::default();
        assert!(probe.find_at(&folder, None, &wanted).is_none());
        assert!(probe.manifests[&other_path].1.is_none());
        manifest["bIsIncompleteInstall"] = serde_json::json!(false);
        fs::write(&manifest_path, manifest.to_string()).unwrap();
        let start = Instant::now();
        let found = loop {
            if let Some(game) = probe.find_at(&folder, None, &wanted) {
                break Some(game);
            }
            if start.elapsed() >= Duration::from_secs(2) {
                break None;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        drop(probe);
        fs::remove_file(manifest_path).unwrap();
        fs::remove_file(other_path).unwrap();
        fs::remove_file(folder.join("Demo.exe")).unwrap();
        fs::remove_dir(folder).unwrap();
        assert_eq!(found.unwrap().source, wanted.source);
    }
}
