use crate::{db::Game, os};
use serde_json::Value;
use std::{
    ffi::c_void,
    fmt::Write,
    mem::size_of,
    path::{Path, PathBuf},
    ptr,
    time::{Duration, Instant},
};
use windows_sys::Win32::Networking::WinHttp::*;

const STORE: &str = "store.steampowered.com";
const ART: &str = "shared.fastly.steamstatic.com";
const MAX_IMAGE: usize = 3 * 1024 * 1024;

#[derive(Clone)]
pub struct Lookup {
    id: Option<u32>,
    title: String,
    fingerprint: String,
    direct: Option<CoverSource>,
}

#[derive(Clone)]
struct CoverSource {
    host: &'static str,
    path: String,
}

impl CoverSource {
    fn from_url(url: &str) -> Option<Self> {
        let (host, path) = url.strip_prefix("https://")?.split_once('/')?;
        let host = [
            "images.gog.com",
            "www.gamesmeter.nl",
            "images.igdb.com",
            "cdn1.epicgames.com",
        ]
        .into_iter()
        .find(|allowed| *allowed == host)?;
        if path.is_empty()
            || path.len() > 768
            || !path
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"/-_.~?=&:%".contains(&byte))
        {
            return None;
        }
        let path = if host == "images.gog.com" {
            path.replace(".webp", ".jpg")
        } else {
            path.to_owned()
        };
        Some(Self {
            host,
            path: format!("/{path}"),
        })
    }
}

impl Lookup {
    pub fn for_game(game: &Game) -> Option<Self> {
        let id = (game.source.store == Some(crate::stores::Store::Steam))
            .then(|| game.source.product_id.parse::<u32>().ok())
            .flatten()
            .filter(|id| *id != 0);
        let title: String = game.name.trim().chars().take(160).collect();
        let normalized = title_key(&title);
        if id.is_none() && normalized.chars().count() < 2 {
            return None;
        }
        let url = match (game.source.store, game.source.product_id.as_str()) {
            (Some(crate::stores::Store::Riot), "league_of_legends") => {
                "https://www.gamesmeter.nl/images/cover/9000/9022.jpg?cb=1725019598"
            }
            (Some(crate::stores::Store::Riot), "teamfighttactics") => {
                "https://images.igdb.com/igdb/image/upload/t_cover_big_2x/co4ufy.jpg"
            }
            (Some(crate::stores::Store::Riot), "valorant") => {
                "https://images.igdb.com/igdb/image/upload/t_cover_big_2x/coau39.jpg"
            }
            _ => &game.auto_cover,
        };
        let direct = CoverSource::from_url(url);
        let fingerprint = if direct.is_some()
            && let Some(store) = game.source.store
            && let key = game.source.product_id.as_str()
            && key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            && matches!(
                store,
                crate::stores::Store::Gog | crate::stores::Store::Riot
            ) {
            format!("{}-{key}", store.key())
        } else if let Some(id) = id {
            format!("steam-{id}")
        } else {
            let hash = normalized
                .bytes()
                .fold(0xcbf29ce484222325u64, |hash, byte| {
                    (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
                });
            format!("title-{hash:016x}")
        };
        Some(Self {
            id,
            title,
            fingerprint,
            direct,
        })
    }

    pub fn file(&self, dir: &Path) -> PathBuf {
        dir.join(format!("{}.jpg", self.fingerprint))
    }

    pub fn images(&self) -> impl Iterator<Item = Vec<u8>> {
        let id = self
            .direct
            .is_none()
            .then(|| {
                self.id.or_else(|| {
                    let path = format!(
                        "/api/storesearch/?term={}&l=english&cc=us",
                        encode_query(&self.title)
                    );
                    exact_match(&get(STORE, &path, 384 * 1024)?, &self.title)
                })
            })
            .flatten();
        self.direct
            .iter()
            .filter_map(|source| get(source.host, &source.path, MAX_IMAGE))
            .chain(
                ["library_600x900.jpg", "header.jpg"]
                    .into_iter()
                    .filter_map(move |name| {
                        let path = format!("/store_item_assets/steam/apps/{}/{name}", id?);
                        get(ART, &path, MAX_IMAGE).filter(|data| data.starts_with(&[0xff, 0xd8]))
                    }),
            )
    }
}

fn title_key(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn exact_match(body: &[u8], title: &str) -> Option<u32> {
    let data: Value = serde_json::from_slice(body).ok()?;
    let expected = title_key(title);
    let mut matches = data["items"].as_array()?.iter().filter_map(|item| {
        (title_key(item["name"].as_str()?) == expected).then_some(())?;
        u32::try_from(item["id"].as_u64()?)
            .ok()
            .filter(|id| *id != 0)
    });
    let first = matches.next()?;
    matches.all(|id| id == first).then_some(first)
}

fn encode_query(value: &str) -> String {
    let mut result = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            result.push(char::from(byte));
        } else {
            let _ = write!(result, "%{byte:02X}");
        }
    }
    result
}

struct HttpHandle(*mut c_void);
impl HttpHandle {
    fn open(ptr: *mut c_void) -> Option<Self> {
        if ptr.is_null() { None } else { Some(Self(ptr)) }
    }
}
impl Drop for HttpHandle {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn get(host: &str, path: &str, maximum: usize) -> Option<Vec<u8>> {
    let session = HttpHandle::open(unsafe {
        WinHttpOpen(
            os::wide("Playbox").as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        )
    })?;
    let connection =
        HttpHandle::open(unsafe { WinHttpConnect(session.0, os::wide(host).as_ptr(), 443, 0) })?;
    let request = HttpHandle::open(unsafe {
        WinHttpOpenRequest(
            connection.0,
            os::wide("GET").as_ptr(),
            os::wide(path).as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE | WINHTTP_FLAG_ESCAPE_DISABLE,
        )
    })?;
    let redirect = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
    if unsafe { WinHttpSetTimeouts(request.0, 2500, 3000, 3000, 3500) } == 0
        || unsafe {
            WinHttpSetOption(
                request.0,
                WINHTTP_OPTION_REDIRECT_POLICY,
                (&redirect as *const u32).cast(),
                size_of::<u32>() as u32,
            )
        } == 0
        || unsafe { WinHttpSendRequest(request.0, ptr::null(), 0, ptr::null(), 0, 0, 0) } == 0
        || unsafe { WinHttpReceiveResponse(request.0, ptr::null_mut()) } == 0
    {
        return None;
    }
    let mut status = 0u32;
    let mut length = size_of::<u32>() as u32;
    if unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut status as *mut u32).cast(),
            &mut length,
            ptr::null_mut(),
        )
    } == 0
        || status != 200
    {
        return None;
    }
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut result = Vec::new();
    let mut buffer = [0; 8192];
    loop {
        let mut read = 0u32;
        if Instant::now() >= deadline
            || unsafe {
                WinHttpReadData(
                    request.0,
                    buffer.as_mut_ptr().cast(),
                    buffer.len() as u32,
                    &mut read,
                )
            } == 0
        {
            return None;
        }
        if read == 0 {
            return Some(result);
        }
        if result.len() + read as usize > maximum {
            return None;
        }
        result.extend_from_slice(&buffer[..read as usize]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_an_exact_game_and_rejects_ambiguous_titles() {
        let body = br#"{"items":[{"id":10,"name":"Red Dead Redemption 2 Soundtrack"},{"id":1174180,"name":"Red Dead Redemption 2"}]}"#;
        assert_eq!(exact_match(body, "Red Dead Redemption 2"), Some(1174180));
        assert_eq!(exact_match(body, "Red Dead Redemption"), None);
        let ambiguous = br#"{"items":[{"id":1,"name":"Game"},{"id":2,"name":"Game"}]}"#;
        assert_eq!(exact_match(ambiguous, "Game"), None);
        assert_eq!(encode_query("Año 2 & DLC"), "A%C3%B1o%202%20%26%20DLC");
    }

    #[test]
    #[ignore = "consulta el catálogo público de Steam"]
    fn downloads_path_of_exile_and_red_dead_artwork() {
        for game in [
            Game {
                source: "2694490".into(),
                name: "Path of Exile 2".into(),
                ..Game::default()
            },
            Game {
                source: "epic:red-dead".into(),
                name: "Red Dead Redemption 2".into(),
                ..Game::default()
            },
        ] {
            let bytes = Lookup::for_game(&game)
                .unwrap()
                .images()
                .next()
                .unwrap_or_else(|| panic!("No se encontró la carátula de {}", game.name));
            let image = image::load_from_memory(&bytes).unwrap();
            assert!(
                image.height() > image.width(),
                "{} debe tener carátula vertical",
                game.name
            );
        }
    }
}
