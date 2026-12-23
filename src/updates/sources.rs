use super::{Phase, Sample};
use crate::{db::Game, os, steam, stores::Store};
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::SystemTime,
};

struct Tail {
    path: PathBuf,
    offset: u64,
}
impl Tail {
    fn existing(path: PathBuf) -> Self {
        let offset = fs::metadata(&path).map_or(0, |m| m.len());
        Self { path, offset }
    }
    // Ignore history before Play, handle rotation and partial final lines.
    fn read(&mut self) -> Option<String> {
        let mut f = File::open(&self.path).ok()?;
        let end = f.metadata().ok()?.len();
        if end == self.offset {
            return None;
        }
        if end < self.offset {
            self.offset = 0;
        }
        self.offset = self.offset.max(end.saturating_sub(128 * 1024));
        f.seek(SeekFrom::Start(self.offset)).ok()?;
        let mut buf = Vec::new();
        f.take(end - self.offset).read_to_end(&mut buf).ok()?;
        let n = buf.iter().rposition(|&b| b == b'\n')? + 1;
        self.offset += n as u64;
        Some(String::from_utf8_lossy(&buf[..n]).into_owned())
    }
}

pub struct Source {
    id: String,
    manifest: Option<PathBuf>,
    modified: Option<SystemTime>,
    manifest_sample: Option<Sample>,
    log: Option<Tail>,
    riot_dir: Option<PathBuf>,
    phase: Option<Phase>,
}

impl Source {
    pub fn new(game: &Game, store: Option<Store>) -> Self {
        let mut s = Self {
            id: game.source.product_id.clone(),
            manifest: None,
            modified: None,
            manifest_sample: None,
            log: None,
            riot_dir: None,
            phase: None,
        };
        match store {
            Some(Store::Steam) => {
                s.manifest = Path::new(&game.folder)
                    .ancestors()
                    .find(|p| {
                        p.file_name()
                            .is_some_and(|n| n.eq_ignore_ascii_case("steamapps"))
                    })
                    .map(|p| p.join(format!("appmanifest_{}.acf", s.id)));
                s.log = os::steam_path().map(|p| Tail::existing(p.join("logs/content_log.txt")));
            }
            Some(Store::Riot) => {
                s.id = format!("{}.live", game.source.product_id);
                s.riot_dir = std::env::var_os("LOCALAPPDATA")
                    .map(|p| PathBuf::from(p).join("Riot Games/Riot Client/Logs/Riot Client Logs"));
                s.log = s.riot_log().map(Tail::existing);
            }
            _ => {}
        }
        s
    }
    fn riot_log(&self) -> Option<PathBuf> {
        fs::read_dir(self.riot_dir.as_ref()?)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().ends_with("_Riot Client.log"))
            })
            .max()
    }
    pub fn sample(&mut self) -> Sample {
        if let Some(path) = self.riot_log()
            && self.log.as_ref().is_none_or(|l| l.path != path)
        {
            self.log = Some(Tail { path, offset: 0 });
        }
        if let Some(path) = &self.manifest {
            let time = fs::metadata(path).and_then(|m| m.modified()).ok();
            if time != self.modified
                && let Some(doc) = steam::read(path)
                && let Some(state) = doc.get("AppState")
                && state.text("appid") == Some(&self.id)
            {
                self.manifest_sample = steam_sample(|k| state.text(k).and_then(|s| s.parse().ok()));
                self.modified = time;
                self.phase = None;
            }
        }
        if let Some(lines) = self.log.as_mut().and_then(Tail::read) {
            for line in lines.lines() {
                let phase = if self.riot_dir.is_some() {
                    riot_phase(line, &self.id)
                } else {
                    steam_phase(line, &self.id)
                };
                if let Some(p) = phase {
                    self.phase = Some(p);
                }
            }
        }
        let mut sample = self
            .manifest_sample
            .clone()
            .unwrap_or_else(|| Sample::new(Phase::Waiting));
        if let Some(phase) = self.phase
            && phase != sample.phase
        {
            if phase == Phase::Downloading && sample.phase == Phase::Updating {
                sample.phase = phase;
            } else {
                sample = Sample::new(phase);
            }
        }
        sample
    }
}

pub(crate) fn steam_sample(number: impl Fn(&str) -> Option<u64>) -> Option<Sample> {
    let flags = number("StateFlags")?;
    let phase = match flags {
        f if f & 512 != 0 => Phase::Paused,
        f if f & 131072 != 0 => Phase::Verifying,
        f if f & 1048576 != 0 => Phase::Downloading,
        f if f & (2097152 | 4194304) != 0 => Phase::Installing,
        f if f & (256 | 1024) != 0 => Phase::Updating,
        f if f & 2 != 0 => Phase::Required,
        _ => return None,
    };
    let mut s = Sample::new(phase);
    // Installed manifests keep the byte counters of the previous update.
    let pair = match phase {
        Phase::Downloading | Phase::Paused => Some(("BytesDownloaded", "BytesToDownload")),
        Phase::Updating
            if flags & 1024 != 0 && number("BytesDownloaded") < number("BytesToDownload") =>
        {
            Some(("BytesDownloaded", "BytesToDownload"))
        }
        Phase::Installing if flags & 2097152 != 0 => Some(("BytesStaged", "BytesToStage")),
        _ => None,
    };
    if let Some((done, total)) = pair
        && let (Some(d), Some(t)) = (number(done), number(total))
    {
        s.progress(d, t)
    }
    Some(s)
}

fn steam_phase(line: &str, id: &str) -> Option<Phase> {
    let rest = line
        .split_once("] AppID ")?
        .1
        .strip_prefix(id)?
        .strip_prefix(' ')?;
    if rest.starts_with("finished update,") {
        return Some(Phase::Completed);
    }
    if rest.starts_with("App update changed : ") {
        if rest.contains("Downloading") {
            return Some(Phase::Downloading);
        }
        if rest.contains("Validating") {
            return Some(Phase::Verifying);
        }
        if rest.contains("Staging") || rest.contains("Committing") {
            return Some(Phase::Installing);
        }
    }
    if rest.starts_with("state changed : ") {
        if rest.contains("Update Paused") {
            return Some(Phase::Paused);
        }
        if rest.contains("Update Required") && !rest.contains("Update Running") {
            return Some(Phase::Required);
        }
    }
    None
}

fn riot_phase(line: &str, id: &str) -> Option<Phase> {
    let rest = line
        .split_once("TransitionToCombinedPatchState: install '")?
        .1
        .strip_prefix(id)?
        .strip_prefix("' switching states ")?;
    match rest.split_once(" -> '")?.1.split_once('\'')?.0 {
        "OutOfDate" => Some(Phase::Required),
        "Updating" => Some(Phase::Updating),
        "UpToDate" => Some(Phase::Completed),
        "Paused" => Some(Phase::Paused),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn completed_manifest_does_not_display_old_download() {
        let sample = |flags| {
            steam_sample(|k| match k {
                "StateFlags" => Some(flags),
                "BytesDownloaded" => Some(64),
                "BytesToDownload" => Some(100),
                _ => None,
            })
        };
        assert!(sample(4).is_none());
        assert_eq!(sample(6).unwrap().percent, None);
        assert_eq!(sample(1048576 | 4).unwrap().percent, Some(64));
        assert_eq!(sample(512).unwrap().phase, Phase::Paused);
        assert_eq!(sample(2097152).unwrap().percent, None);
    }
    #[test]
    fn log_events_are_specific_to_a_game() {
        let line = "[time] AppID 2694490 App update changed : Running Update,Downloading,Staging,";
        assert_eq!(steam_phase(line, "2694490"), Some(Phase::Downloading));
        assert_eq!(steam_phase(line, "26944"), None);
        let line = "rnet-product-registry: TransitionToCombinedPatchState: install 'valorant.live' switching states 'OutOfDate' -> 'Updating' because";
        assert_eq!(riot_phase(line, "valorant.live"), Some(Phase::Updating));
        assert_eq!(riot_phase(line, "lol.live"), None);
    }
}
