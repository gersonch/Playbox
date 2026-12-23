//! Read only the local playtime counters. No login, client launch or network access.
use crate::{
    catalog,
    db::Db,
    steam,
    stores::{GameSource, Store},
};
use std::{collections::HashMap, env, path::PathBuf};

pub struct Snapshot {
    pub store: Store,
    pub profile: String,
    pub seconds: HashMap<GameSource, u64>,
}

pub fn read() -> Vec<Snapshot> {
    [steam_times(), epic_times(), galaxy_times()]
        .into_iter()
        .flatten()
        .collect()
}

// Windows' built-in SQLite can omit localtime/utc modifiers. Build local
// calendar dates first, converting each boundary to Unix time individually.
pub fn week_bounds() -> Option<[u64; 8]> {
    use windows_sys::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::{SystemInformation::GetLocalTime, Time::*},
    };
    const TICKS: u64 = 10_000_000;
    const DAY: u64 = 86_400 * TICKS;
    fn ticks(time: &SYSTEMTIME) -> Option<u64> {
        let mut file = FILETIME::default();
        (unsafe { SystemTimeToFileTime(time, &mut file) } != 0)
            .then_some(((file.dwHighDateTime as u64) << 32) | file.dwLowDateTime as u64)
    }
    let mut now = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut now) };
    let first_day = ticks(&now)? / DAY - 6;
    let mut bounds = [0; 8];
    for (n, bound) in bounds.iter_mut().enumerate() {
        let date = (first_day + n as u64) * DAY;
        let file = FILETIME {
            dwLowDateTime: date as u32,
            dwHighDateTime: (date >> 32) as u32,
        };
        let mut local = SYSTEMTIME::default();
        let mut utc = SYSTEMTIME::default();
        if unsafe { FileTimeToSystemTime(&file, &mut local) } == 0 {
            return None;
        }
        if unsafe { TzSpecificLocalTimeToSystemTimeEx(std::ptr::null(), &local, &mut utc) } == 0 {
            // A spring-forward change can skip midnight entirely.
            local.wHour = 1;
            if unsafe { TzSpecificLocalTimeToSystemTimeEx(std::ptr::null(), &local, &mut utc) } == 0
            {
                return None;
            }
        }
        *bound = ticks(&utc)? / TICKS - 11_644_473_600;
    }
    Some(bounds)
}

fn minutes(s: &str) -> Option<u64> {
    u64::from(s.parse::<u32>().ok()?).checked_mul(60)
}

fn steam_times() -> Option<Snapshot> {
    let root = catalog::steam_account()?;
    let doc = steam::read(&root.join("config/localconfig.vdf"))?;
    let mut node = &doc;
    for key in ["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"] {
        node = node.get(key)?;
    }
    let steam::Value::Object(apps) = node else {
        return None;
    };
    let seconds = apps
        .iter()
        .filter_map(|(id, game)| {
            let id = id.parse::<u32>().ok()?;
            Some((
                GameSource::new(Store::Steam, id.to_string()),
                minutes(game.text("Playtime")?)?,
            ))
        })
        .collect();
    Some(Snapshot {
        store: Store::Steam,
        profile: root.file_name()?.to_str()?.into(),
        seconds,
    })
}

fn epic_times() -> Option<Snapshot> {
    let root = catalog::epic_account()?;
    let profile = root.file_name()?.to_str()?;
    let cache = catalog::json_file(&root.join("playtime-cache.json"))?;
    let library = catalog::json_file(&root.join("library-cache.json"))?;
    let counters: HashMap<_, _> = cache["items"]
        .as_array()?
        .iter()
        .filter_map(|item| {
            if item["accountId"].as_str()? != profile {
                return None;
            }
            Some((item["artifactId"].as_str()?, item["totalTime"].as_u64()?))
        })
        .collect();
    let seconds = library["items"]
        .as_array()?
        .iter()
        .filter_map(|item| {
            if item["owned"] != true || item["recordType"] != "APPLICATION" {
                return None;
            }
            let app = &item["appId"];
            let artifact = app["appName"].as_str()?;
            let source = format!(
                "{}:{}:{artifact}",
                app["namespaceId"].as_str()?,
                app["itemId"].as_str()?
            );
            Some((
                GameSource::new(Store::Epic, source),
                *counters.get(artifact)?,
            ))
        })
        .collect();
    Some(Snapshot {
        store: Store::Epic,
        profile: profile.into(),
        seconds,
    })
}

fn galaxy_times() -> Option<Snapshot> {
    let root = env::var_os("ProgramData").map(PathBuf::from)?;
    let rows = Db::read_external(
        &root.join("GOG.com/Galaxy/storage/galaxy-2.0.db"),
        "SELECT userId,releaseKey,minutesInGame FROM GameTimes WHERE releaseKey GLOB 'gog_[0-9]*'",
    )
    .ok()?;
    let profile = rows.first()?[0].clone();
    // Don't mix accounts or Galaxy's mirrored totals from other stores.
    if rows.iter().any(|r| r[0] != profile) {
        return None;
    }
    let seconds = rows
        .iter()
        .filter_map(|r| {
            let id = r[1].strip_prefix("gog_")?.parse::<u64>().ok()?;
            Some((GameSource::new(Store::Gog, id.to_string()), minutes(&r[2])?))
        })
        .collect();
    Some(Snapshot {
        store: Store::Gog,
        profile,
        seconds,
    })
}
