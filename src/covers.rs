use crate::{db::Game, online_cover::Lookup};
use image::{ImageReader, Limits, imageops::FilterType};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{BufRead, BufReader, Cursor, Seek},
    path::PathBuf,
    sync::{
        Arc, Weak,
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const READY: u32 = 0x8001;
const CACHE_SIZE: usize = 14;
const BACKGROUND: &str = "background:";

#[derive(Clone)]
pub struct Cover {
    pub width: i32,
    pub height: i32,
    pub bgra: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crop {
    pub zoom: i32,
    pub x: i32,
    pub y: i32,
}

impl Default for Crop {
    fn default() -> Self {
        Self {
            zoom: 100,
            x: 0,
            y: 0,
        }
    }
}

impl Crop {
    pub fn source(self, image: &Cover, width: i32, height: i32) -> (i32, i32, i32, i32) {
        let zoom = self.zoom.clamp(100, 300);
        let w = (image.height * width / height).clamp(1, image.width);
        let h = (image.width * height / width).clamp(1, image.height);
        let w = (w * 100 / zoom).max(1);
        let h = (h * 100 / zoom).max(1);
        let x = (image.width - w) * (self.x.clamp(-100, 100) + 100) / 200;
        let y = (image.height - h) * (self.y.clamp(-100, 100) + 100) / 200;
        (x, y, w, h)
    }
}

struct Entry {
    cover: Option<Cover>,
    age: u64,
    pending: bool,
}

pub struct Covers {
    entries: HashMap<Arc<str>, Entry>,
    generation: u64,
    queue: SyncSender<Weak<str>>,
    online_queue: SyncSender<(Arc<str>, Lookup, bool)>,
    cache_dir: Option<PathBuf>,
    results: Receiver<(Arc<str>, Option<Cover>)>,
}

impl Covers {
    pub fn new(hwnd: isize, cache_dir: Option<PathBuf>) -> Self {
        let (queue, requests) = mpsc::sync_channel::<Weak<str>>(10);
        let (online_queue, online_requests) = mpsc::sync_channel::<(Arc<str>, Lookup, bool)>(6);
        let (ready, results) = mpsc::channel();
        let local_ready = ready.clone();
        thread::spawn(move || {
            while let Ok(request) = requests.recv() {
                // Evicting a queued background cancels it before expensive decoding.
                let Some(path) = request.upgrade() else {
                    continue;
                };
                let cover = if let Some(path) = path.strip_prefix(BACKGROUND) {
                    load_background(path)
                } else {
                    load(&path)
                };
                if local_ready.send((path, cover)).is_err() {
                    break;
                }
                unsafe { PostMessageW(hwnd as _, READY, 0, 0) };
            }
        });
        thread::spawn(move || {
            let mut failures = HashMap::<Arc<str>, Instant>::new();
            while let Ok((path, lookup, force)) = online_requests.recv() {
                let mut cover = load(&path);
                if cover.is_none()
                    && (force
                        || failures
                            .get(&path)
                            .is_none_or(|deadline| Instant::now() >= *deadline))
                {
                    cover = download(&path, &lookup);
                    if cover.is_none() {
                        if failures.len() >= 128 {
                            failures.clear();
                        }
                        failures.insert(path.clone(), Instant::now() + Duration::from_secs(60));
                    } else {
                        failures.remove(&path);
                    }
                }
                if ready.send((path, cover)).is_err() {
                    break;
                }
                unsafe { PostMessageW(hwnd as _, READY, 0, 0) };
            }
        });
        Self {
            entries: HashMap::new(),
            generation: 0,
            queue,
            online_queue,
            cache_dir,
            results,
        }
    }

    pub fn receive(&mut self) {
        while let Ok((path, cover)) = self.results.try_recv() {
            // A late result must not repopulate an evicted or re-requested key.
            if self
                .entries
                .get_key_value(&path)
                .is_some_and(|(key, _)| Arc::ptr_eq(key, &path))
                && let Some(entry) = self.entries.get_mut(&path)
            {
                entry.cover = cover;
                entry.pending = false;
            }
        }
    }

    pub fn retain_game_background(&mut self, current: &str) {
        self.entries.retain(|key, _| {
            key.strip_prefix(BACKGROUND)
                .is_none_or(|path| path == current)
        });
    }

    pub fn retry_missing(&mut self) {
        self.entries
            .retain(|_, entry| entry.pending || entry.cover.is_some());
    }

    pub fn failed(&self, key: &str) -> bool {
        self.entries
            .get(key)
            .is_some_and(|entry| !entry.pending && entry.cover.is_none())
    }

    pub fn get(&mut self, key: &str) -> Option<&Cover> {
        self.request(key, None);
        self.entries.get(key)?.cover.as_ref()
    }

    pub fn online_path(&self, lookup: &Lookup) -> Option<String> {
        Some(
            lookup
                .file(self.cache_dir.as_ref()?)
                .to_string_lossy()
                .into_owned(),
        )
    }

    pub fn get_online(&mut self, lookup: &Lookup, force: bool) -> Option<&Cover> {
        let path = self.online_path(lookup)?;
        if force && self.failed(&path) {
            self.entries.remove(path.as_str());
        }
        self.request(&path, Some((lookup, force)));
        self.entries.get(path.as_str())?.cover.as_ref()
    }

    pub fn for_game(&mut self, game: &Game) -> Option<&Cover> {
        if let Some(path) = [&game.cover, &game.auto_cover]
            .into_iter()
            .find(|path| !path.is_empty() && !path.starts_with("https://") && !self.failed(path))
        {
            return self.get(path);
        }
        self.get_online(&Lookup::for_game(game)?, false)
    }

    pub fn for_background(&mut self, path: &str) -> Option<&Cover> {
        if path.is_empty() || path.starts_with("https://") {
            return None;
        }
        let key = format!("{BACKGROUND}{path}");
        self.request(&key, None);
        self.entries.get(key.as_str())?.cover.as_ref()
    }

    fn request(&mut self, key: &str, online: Option<(&Lookup, bool)>) -> Option<()> {
        if key.is_empty() {
            return None;
        }
        self.generation += 1;
        if !self.entries.contains_key(key) {
            if self.entries.len() >= CACHE_SIZE {
                let oldest = self
                    .entries
                    .iter()
                    .filter(|(_, e)| !e.pending)
                    .min_by_key(|(_, e)| e.age)
                    .map(|(key, _)| key.clone())?;
                self.entries.remove(&oldest);
            }
            let path = Arc::<str>::from(key);
            if let Some((lookup, force)) = online {
                self.online_queue
                    .try_send((path.clone(), lookup.clone(), force))
                    .ok()?;
            } else {
                self.queue.try_send(Arc::downgrade(&path)).ok()?;
            }
            self.entries.insert(
                path,
                Entry {
                    cover: None,
                    age: self.generation,
                    pending: true,
                },
            );
        }
        let entry = self.entries.get_mut(key)?;
        entry.age = self.generation;
        Some(())
    }
}

pub fn load(path: &str) -> Option<Cover> {
    let file = File::open(path).ok()?;
    if file.metadata().ok()?.len() > 35 * 1024 * 1024 {
        return None;
    }
    decode(BufReader::new(file))
}

fn load_background(path: &str) -> Option<Cover> {
    let file = File::open(path).ok()?;
    if file.metadata().ok()?.len() > 35 * 1024 * 1024 {
        return None;
    }
    let mut reader = ImageReader::new(BufReader::new(file))
        .with_guessed_format()
        .ok()?;
    let mut limit = Limits::default();
    limit.max_image_width = Some(6000);
    limit.max_image_height = Some(6000);
    limit.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limit);
    let image = reader.decode().ok()?;
    let image = image.resize(1920, 1080, FilterType::Lanczos3);
    let image =
        image::DynamicImage::ImageRgba8(image::imageops::unsharpen(&image.to_rgba8(), 0.8, 3));
    Some(display_pixels(image))
}

fn download(file: &str, lookup: &Lookup) -> Option<Cover> {
    let path = std::path::Path::new(file);
    fs::create_dir_all(path.parent()?).ok()?;
    for bytes in lookup.images() {
        if let Some(cover) = decode(Cursor::new(&bytes)) {
            let temporary = path.with_extension("tmp");
            fs::write(&temporary, bytes).ok()?;
            if fs::rename(&temporary, path).is_err() {
                let _ = fs::remove_file(temporary);
                return load(file);
            }
            return Some(cover);
        }
    }
    None
}

fn decode(source: impl BufRead + Seek) -> Option<Cover> {
    let mut reader = ImageReader::new(source).with_guessed_format().ok()?;
    let mut limit = Limits::default();
    limit.max_image_width = Some(6000);
    limit.max_image_height = Some(6000);
    limit.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limit);
    let original = reader.decode().ok()?;
    let preview = if original.width() > 520 || original.height() > 640 {
        original.resize(520, 640, FilterType::Triangle)
    } else {
        original
    };
    Some(display_pixels(preview))
}

pub fn wallpaper(bytes: &[u8]) -> Option<Cover> {
    image::load_from_memory(bytes).ok().map(display_pixels)
}

fn display_pixels(image: image::DynamicImage) -> Cover {
    let image = image.into_rgba8();
    let (width, height) = image.dimensions();
    let mut bgra = image.into_raw();
    for px in bgra.chunks_exact_mut(4) {
        let alpha = px[3] as u16;
        px.swap(0, 2);
        for channel in &mut px[..3] {
            *channel = ((*channel as u16 * alpha + 25 * (255 - alpha)) / 255) as u8;
        }
    }
    Cover {
        width: width as i32,
        height: height as i32,
        bgra,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playing_keeps_current_art_and_cancels_unneeded_backgrounds() {
        // Control completion order without decoding files or running workers.
        let (queue, requests) = mpsc::sync_channel(8);
        let (ready, results) = mpsc::channel();
        let mut covers = Covers {
            entries: HashMap::new(),
            generation: 0,
            queue,
            online_queue: mpsc::sync_channel(1).0,
            cache_dir: None,
            results,
        };
        let pixel = |value| {
            Some(Cover {
                width: 1,
                height: 1,
                bgra: vec![value; 4],
            })
        };
        covers.get("cover");
        covers.for_background("playing");
        covers.for_background("loaded");
        for _ in 0..3 {
            let key = requests.try_recv().unwrap().upgrade().unwrap();
            ready.send((key, pixel(1))).unwrap();
        }
        covers.receive();
        covers.for_background("decoding");
        let old = requests.try_recv().unwrap().upgrade().unwrap();
        covers.for_background("queued");
        covers.retain_game_background("playing");
        assert_eq!(covers.entries.len(), 2);
        assert!(covers.get("cover").is_some());
        assert!(covers.for_background("playing").is_some());
        assert!(requests.try_recv().unwrap().upgrade().is_none());

        // Returning to the carousel may request the very same path again.
        assert!(covers.for_background("decoding").is_none());
        let new = requests.try_recv().unwrap().upgrade().unwrap();
        ready.send((old, pixel(2))).unwrap();
        covers.receive();
        assert!(covers.for_background("decoding").is_none());
        ready.send((new, pixel(3))).unwrap();
        covers.receive();
        assert_eq!(covers.for_background("decoding").unwrap().bgra[0], 3);
        covers.retain_game_background("");
        assert_eq!(covers.entries.len(), 1);
        assert!(covers.get("cover").is_some());
    }

    #[test]
    fn reuses_downloaded_artwork_without_an_internet_request() {
        let lookup = Lookup::for_game(&Game {
            source: "123".into(),
            name: "Juego".into(),
            ..Game::default()
        })
        .unwrap();
        let folder =
            std::env::temp_dir().join(format!("playbox-cover-cache-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let path = lookup.file(&folder);
        image::RgbImage::from_pixel(30, 45, image::Rgb([12, 45, 78]))
            .save(&path)
            .unwrap();
        let mut covers = Covers::new(0, Some(folder.clone()));
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(cover) = covers.get_online(&lookup, false) {
                assert_eq!((cover.width, cover.height), (30, 45));
                break;
            }
            assert!(
                Instant::now() < deadline,
                "La carátula guardada no se cargó"
            );
            thread::sleep(Duration::from_millis(10));
            covers.receive();
        }
        drop(covers);
        fs::remove_file(path).unwrap();
        fs::remove_dir(folder).unwrap();
    }

    #[test]
    fn crop_can_pan_and_zoom_without_losing_the_card_aspect() {
        let image = Cover {
            width: 600,
            height: 400,
            bgra: Vec::new(),
        };
        assert_eq!(Crop::default().source(&image, 120, 240), (200, 0, 200, 400));
        let crop = Crop {
            zoom: 200,
            x: 100,
            y: -100,
        };
        assert_eq!(crop.source(&image, 120, 240), (500, 0, 100, 200));
        let crop = Crop {
            x: -100,
            y: 100,
            ..crop
        };
        assert_eq!(crop.source(&image, 120, 240), (0, 200, 100, 200));
    }
}
