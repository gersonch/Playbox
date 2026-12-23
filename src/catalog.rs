//! Local, account-scoped metadata. A store's global product index alone
//! is never a list of titles to add.
use crate::{db::Game, os, steam, stores};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
};

pub(crate) fn small(path: &Path) -> Option<Vec<u8>> {
    (fs::metadata(path).ok()?.len() <= 32 * 1024 * 1024).then(|| fs::read(path).ok())?
}
pub(crate) fn json_file(path: &Path) -> Option<Value> {
    serde_json::from_slice(&small(path)?).ok()
}

pub(crate) fn epic_root() -> Option<PathBuf> {
    Some(PathBuf::from(env::var_os("LOCALAPPDATA")?).join("com.epicgames.eglv2"))
}

fn epic_product<'a>(index: &'a Value, namespace: &str, item: &str) -> Option<&'a Value> {
    let product = &index["items"].get(item)?["item"];
    (product["namespace"].as_str()? == namespace
        && product["mainGameItem"].is_null()
        && product["categories"]
            .as_array()?
            .iter()
            .any(|c| c["path"] == "games")
        && !product["categories"].as_array()?.iter().any(|c| {
            matches!(
                c["path"].as_str(),
                Some("addons" | "digitalextras" | "engines" | "plugins")
            )
        }))
    .then_some(product)
}

fn art(product: &Value) -> String {
    product["keyImages"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|i| i["type"] == "DieselGameBoxTall")
        .and_then(|i| i["url"].as_str())
        .unwrap_or_default()
        .to_owned()
}

pub fn epic_installed() -> Vec<Game> {
    let Some(root) = epic_root() else {
        return vec![];
    };
    let Some(lines) = small(&root.join("installations.jsonl")) else {
        return vec![];
    };
    let Some(catalog) = json_file(&root.join("cache/prod/catalog-cache.json")) else {
        return vec![];
    };
    lines
        .split(|b| *b == b'\n')
        .filter_map(|line| {
            let r: Value = serde_json::from_slice(line).ok()?;
            if r["complete"] != true {
                return None;
            }
            let p = epic_product(&catalog, r["namespace"].as_str()?, r["itemId"].as_str()?)?;
            let mut game = stores::epic_game(&json!({
                "AppCategories":["games"], "DisplayName":p["title"],"CatalogItemId":r["itemId"],
                "AppName":r["artifactId"],"CatalogNamespace":r["namespace"],
                "InstallLocation":r["dir"],"LaunchExecutable":r["launchExecutable"]
            }))?;
            game.auto_cover = art(p);
            Some(game)
        })
        .collect()
}

pub(crate) fn epic_account() -> Option<PathBuf> {
    fs::read_dir(epic_root()?.join("cache/prod/account"))
        .ok()?
        .flatten()
        .map(|e| e.path().join("library-cache.json"))
        .filter(|p| p.is_file())
        .max_by_key(|p| fs::metadata(p).ok()?.modified().ok())?
        .parent()
        .map(Path::to_path_buf)
}
pub fn epic() -> Option<Vec<Game>> {
    let root = epic_root()?.join("cache/prod");
    let path = epic_account()?.join("library-cache.json");
    epic_library(
        &json_file(&path)?,
        &json_file(&root.join("catalog-cache.json"))?,
    )
}
fn epic_library(library: &Value, catalog: &Value) -> Option<Vec<Game>> {
    let mut seen = HashSet::new();
    Some(
        library["items"]
            .as_array()?
            .iter()
            .filter_map(|r| {
                if r["owned"] != true || r["recordType"] != "APPLICATION" {
                    return None;
                }
                let app = &r["appId"];
                let namespace = app["namespaceId"].as_str()?;
                let item = app["itemId"].as_str()?;
                let artifact = app["appName"].as_str()?;
                let p = epic_product(catalog, namespace, item)?;
                let name = p["title"].as_str()?.trim();
                let key = format!("{namespace}:{item}:{artifact}");
                if name.is_empty() || !seen.insert(key.clone()) {
                    return None;
                }
                Some(Game {
                    source: stores::GameSource::new(stores::Store::Epic, key),
                    name: name.into(),
                    auto_cover: art(p),
                    ..Game::default()
                })
            })
            .collect(),
    )
}

pub(crate) fn steam_account() -> Option<PathBuf> {
    let root = os::steam_path()?;
    let accounts = root.join("userdata");
    steam::read(&root.join("config/loginusers.vdf"))
        .and_then(|v| {
            let steam::Value::Object(users) = v.get("users")? else {
                return None;
            };
            let (id, _) = users
                .iter()
                .find(|(_, u)| u.text("MostRecent") == Some("1"))?;
            Some(accounts.join((id.parse::<u64>().ok()? as u32).to_string()))
        })
        .or_else(|| {
            let mut dirs = fs::read_dir(&accounts)
                .ok()?
                .flatten()
                .map(|d| d.path())
                .filter(|p| p.join("config/librarycache").is_dir());
            let only = dirs.next()?;
            dirs.next().is_none().then_some(only)
        })
}

pub fn steam_library() -> Option<Vec<Game>> {
    let root = os::steam_path()?;
    let selected = steam_account()?;
    let ids: HashSet<u32> = fs::read_dir(selected.join("config/librarycache"))
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".json")?.parse().ok())
        .collect();
    let mut games = vec![];
    for e in fs::read_dir(root.join("appcache/appinfo")).ok()?.flatten() {
        if e.path().extension().is_some_and(|ext| ext == "vdf")
            && let Some(bytes) = small(&e.path())
        {
            steam_shard(&bytes, &ids, &mut games);
        }
    }
    for game in &mut games {
        game.auto_cover = steam::cover(&root, &game.source.product_id);
    }
    Some(games)
}

fn number(buf: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(buf.get(i..i + 4)?.try_into().ok()?))
}

// Steam appinfo v42: variable-length index entries, shared key table,
// and one binary KeyValues payload per app following its 20-byte hash.
fn steam_shard(buf: &[u8], ids: &HashSet<u32>, games: &mut Vec<Game>) -> Option<()> {
    if number(buf, 0)? != 0x0756442a {
        return None;
    }
    let end = 44 + number(buf, 20)? as usize;
    let data = end + number(buf, 28)? as usize;
    let mut index = buf.get(44..end)?;
    let names = buf.get(end..data)?;
    let key = names.split(|b| *b == 0).position(|k| k == b"name")? as u32;
    let mut tag = [1u8; 5];
    tag[1..].copy_from_slice(&key.to_le_bytes());
    let records = buf.get(data..)?;
    while !index.is_empty() {
        let id = number(index, 0)?;
        let start = number(index, 4)? as usize;
        let len = number(index, 8)? as usize;
        let size = 16 + number(index, 12)? as usize;
        let row = index.get(..size)?;
        index = index.get(size..)?;
        if !ids.contains(&id) || number(row, 53) != Some(1) {
            continue;
        }
        let entry = records.get(start + 20..start + len)?;
        let Some(pos) = entry.windows(5).position(|w| w == tag) else {
            continue;
        };
        let name = entry[pos + 5..].split(|b| *b == 0).next()?;
        if let Ok(name) = std::str::from_utf8(name)
            && !name.trim().is_empty()
            && name.len() < 512
            && !name.contains(char::is_control)
        {
            games.push(Game {
                source: stores::GameSource::new(stores::Store::Steam, id.to_string()),
                name: name.trim().into(),
                ..Game::default()
            });
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn epic_requires_ownership_and_skips_addons() {
        let row = json!({"owned":true,"recordType":"APPLICATION","appId":{"namespaceId":"ns","itemId":"x","appName":"a"}});
        let mut other = row.clone();
        other["owned"] = json!(false);
        other["appId"]["appName"] = json!("b");
        let lib = json!({"items":[row,row,other]});
        let mut cache = json!({"items":{"x":{"item":{"namespace":"ns","categories":[{"path":"games"}],"title":"Juego"}}}});
        let games = epic_library(&lib, &cache).unwrap();
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].source.legacy_key(), "epic:ns:x:a");
        cache["items"]["x"]["item"]["categories"][0]["path"] = json!("addons");
        assert!(epic_library(&lib, &cache).unwrap().is_empty());
    }

    #[test]
    fn steam_limits_catalog_to_user_games_and_ignores_partial_files() {
        let mut bytes = vec![0u8; 44 + 80];
        for (i, v) in [
            (0, 0x0756442au32),
            (20, 80),
            (28, 5),
            (44, 7),
            (52, 31),
            (56, 64),
            (97, 1),
        ] {
            bytes[i..i + 4].copy_from_slice(&v.to_le_bytes());
        }
        bytes.extend_from_slice(b"name\0");
        bytes.extend([0u8; 20]);
        bytes.extend_from_slice(b"\x01\0\0\0\0Juego\0");
        let mut games = vec![];
        for n in 0..bytes.len() {
            steam_shard(&bytes[..n], &HashSet::from([7]), &mut games);
        }
        steam_shard(&bytes, &HashSet::new(), &mut games);
        assert!(games.is_empty());
        steam_shard(&bytes, &HashSet::from([7]), &mut games);
        assert_eq!(games[0].name, "Juego");
        bytes[97] = 32;
        steam_shard(&bytes, &HashSet::from([7]), &mut games);
        assert_eq!(games.len(), 1);
    }
    #[test]
    #[ignore = "Read-only check of local client caches"]
    fn local_inventory() {
        let scan = stores::discover(&[]);
        for s in stores::Store::ALL {
            println!(
                "{s:?} installed {}, collection {:?}, client {}",
                scan.installed
                    .iter()
                    .filter(|g| g.source.store == Some(s))
                    .count(),
                scan.collections
                    .iter()
                    .find(|(store, _)| *store == s)
                    .map(|(_, v)| v.len()),
                s.executable().is_some()
            );
        }
    }
}
