use crate::{
    db::{Db, Game},
    os::{self, Handle},
};
use std::{
    collections::HashSet,
    path::Path,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, WAIT_TIMEOUT},
    System::Threading::{GetProcessId, WaitForSingleObject},
    UI::WindowsAndMessaging::{GA_ROOTOWNER, GetAncestor, IsWindowVisible, PostMessageW, WM_CLOSE},
};

enum Watch {
    Direct(Handle),
    Match {
        existing: HashSet<u32>,
        target: GameProcess,
        tracked: Option<Handle>,
    },
}

impl Watch {
    fn active(&mut self, processes: impl FnOnce() -> Vec<(u32, String)>) -> bool {
        let (existing, target, tracked) = match self {
            Self::Direct(handle) => return Running::is_alive(handle),
            Self::Match {
                existing,
                target,
                tracked,
            } => (existing, target, tracked),
        };
        // One live match is enough. Keep the original rules for discovering
        // replacements when a launcher hands off to a different process.
        if tracked.as_ref().is_some_and(Running::is_alive) {
            return true;
        }
        *tracked = None;
        let mut query_only = false;
        for (pid, exe) in processes() {
            if existing.contains(&pid) || !target.accepts_name(&exe) {
                continue;
            }
            if let Some(handle) = os::watch_process(pid) {
                // Validate the image on the very handle we'll wait on, not a
                // separate lookup by PID that could refer to another process.
                if os::process_image(&handle).is_some_and(|path| target.accepts_path(&path))
                    && Running::is_alive(&handle)
                {
                    *tracked = Some(handle);
                    return true;
                }
            } else if target.matching_pid(pid) {
                // Some titles allow querying the image but deny SYNCHRONIZE.
                query_only = true;
            }
        }
        query_only
    }
}

// This is the only part of a launch that crosses threads. The preferred
// window is selected later, on the UI thread.
pub struct Started(Watch, bool);

pub struct Running {
    pub game: i64,
    pub name: String,
    pub fullscreen_f11: bool,
    started: Option<Instant>,
    last_active: Instant,
    session: Option<i64>,
    next_save: Instant,
    watch: Watch,
    open: bool,
    record: bool,
    can_close: bool,
    closing: Option<CloseRequest>,
    preferred: HWND,
}

struct CloseRequest {
    window: HWND,
    pid: u32,
    sent: Instant,
    missing_since: Option<Instant>,
}

pub struct GameProcess {
    location: String,
    exe: Option<String>,
}

fn normalized(path: &str) -> String {
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .trim_start_matches(r"\\?\")
        .to_lowercase()
}

impl GameProcess {
    pub fn for_game(game: &Game) -> Option<Self> {
        if !game.process.is_empty() {
            return Self::exact(&game.process);
        }
        if !game.source.is_local() {
            return (!game.folder.is_empty()).then(|| Self {
                location: normalized(&game.folder),
                exe: None,
            });
        }
        Self::exact(&game.launch)
    }

    fn exact(file: &str) -> Option<Self> {
        let path = Path::new(file);
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return None;
        }
        Some(Self {
            location: normalized(file),
            exe: Some(path.file_name()?.to_string_lossy().to_lowercase()),
        })
    }

    fn accepts_name(&self, file: &str) -> bool {
        let name = file.to_lowercase();
        if let Some(exe) = &self.exe {
            return *exe == name;
        }
        ![
            "unins",
            "crash",
            "redist",
            "easyanticheat",
            "setuplauncher",
            "patcher",
            "updater",
            "unitycrash",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix))
    }

    pub fn accepts_path(&self, path: &Path) -> bool {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return false;
        };
        if !self.accepts_name(name) {
            return false;
        }
        let path = normalized(&path.to_string_lossy());
        if self.exe.is_some() {
            path == self.location
        } else {
            path.strip_prefix(&self.location)
                .is_some_and(|suffix| suffix.starts_with('\\'))
        }
    }

    pub fn matching_pid(&self, pid: u32) -> bool {
        os::process_path(pid).is_some_and(|path| self.accepts_path(&path))
    }

    pub fn find(&self) -> Option<u32> {
        // A process can remain alive for cleanup after its game window closes.
        os::find_game_window(|pid| self.matching_pid(pid)).and_then(os::window_pid)
    }
}

impl Running {
    pub fn start(g: &Game, approved: bool) -> Result<Started, String> {
        let direct_exe = GameProcess::exact(&g.launch).is_some();
        let work = if g.folder.is_empty() && g.source.is_local() && direct_exe {
            Path::new(&g.launch)
                .parent()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            g.folder.clone()
        };
        if !Path::new(&work).is_dir() && (!work.is_empty() || !g.source.is_local()) {
            return Err("No se encuentra la carpeta del juego. Revisa su configuración o vuelve a buscar los juegos instalados.".into());
        }
        if g.source.is_local() && !Path::new(&g.launch).is_file() {
            return Err("No se encuentra el ejecutable o acceso directo. Puedes corregirlo en Editar juego.".into());
        }
        let target = if approved || !g.source.is_local() || !g.process.is_empty() {
            GameProcess::for_game(g)
        } else {
            None
        };
        let existing = if target.is_some() {
            os::process_list().into_iter().map(|(pid, _)| pid).collect()
        } else {
            HashSet::new()
        };
        let handle = if approved {
            crate::permissions::approved::verify(g, true)?;
            None
        } else {
            os::launch(&g.launch, &g.args, &work)?
        };
        let can_close = direct_exe || target.is_some();
        let watch = if let Some(target) = target {
            Watch::Match {
                existing,
                target,
                tracked: None,
            }
        } else {
            Watch::Direct(handle.ok_or("Windows abrió el acceso directo sin informar el proceso. Configura el ejecutable que se debe seguir.")?)
        };
        Ok(Started(watch, can_close))
    }

    pub fn from_start(g: &Game, started: Started) -> Self {
        Self::new(g, started.0, true, started.1)
    }

    pub fn attach(g: &Game, pid: u32, preferred: HWND) -> Option<Self> {
        let handle = os::watch_process(pid)?;
        if !Self::is_alive(&handle) || !GameProcess::for_game(g)?.matching_pid(pid) {
            return None;
        }
        let mut running = Self::new(g, Watch::Direct(handle), false, true);
        running.prefer_window(preferred);
        Some(running)
    }

    fn new(g: &Game, watch: Watch, record: bool, can_close: bool) -> Self {
        let now = Instant::now();
        let open = matches!(watch, Watch::Direct(_));
        Self {
            game: g.id,
            name: g.name.clone(),
            fullscreen_f11: g.fullscreen_f11,
            last_active: now,
            started: open.then_some(now),
            session: None,
            next_save: now,
            watch,
            open,
            record,
            can_close,
            closing: None,
            preferred: std::ptr::null_mut(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }
    pub fn state(&self) -> &'static str {
        if self.is_closing() {
            "Cierre solicitado"
        } else if self.open {
            "Abierto"
        } else if self.started.is_none() {
            "Abriendo…"
        } else {
            "Cerrado"
        }
    }
    pub fn is_recording(&self) -> bool {
        self.record
    }
    pub fn is_closing(&self) -> bool {
        self.closing.is_some()
    }

    fn is_alive(handle: &Handle) -> bool {
        (unsafe { WaitForSingleObject(handle.0, 0) }) == WAIT_TIMEOUT
    }

    fn owns_pid(&self, pid: u32) -> bool {
        match &self.watch {
            Watch::Direct(handle) => {
                Self::is_alive(handle) && (unsafe { GetProcessId(handle.0) }) == pid
            }
            Watch::Match {
                existing, target, ..
            } => !existing.contains(&pid) && target.matching_pid(pid),
        }
    }

    pub fn owns_window(&self, hwnd: HWND) -> bool {
        self.can_close && os::window_pid(hwnd).is_some_and(|pid| self.owns_pid(pid))
    }

    pub fn prefer_window(&mut self, hwnd: HWND) {
        if self.owns_window(hwnd) {
            let owner = unsafe { GetAncestor(hwnd, GA_ROOTOWNER) };
            self.preferred = if self.owns_window(owner) { owner } else { hwnd };
        }
    }

    pub fn window(&self) -> Option<HWND> {
        if !self.can_close {
            return None;
        }
        if self.owns_window(self.preferred) && unsafe { IsWindowVisible(self.preferred) } != 0 {
            return Some(self.preferred);
        }
        os::find_game_window(|pid| self.owns_pid(pid))
    }

    pub fn request_close(&mut self) -> Result<(), String> {
        if !self.can_close {
            return Err("Asigna el ejecutable real en Editar juego para que Playbox pueda cerrar un acceso directo.".into());
        }
        let window = self
            .window()
            .ok_or("No se encontró una ventana del juego que se pueda cerrar.")?;
        let pid = os::window_pid(window)
            .filter(|&pid| self.owns_pid(pid))
            .ok_or("La ventana del juego ya no está disponible.")?;
        if unsafe { PostMessageW(window, WM_CLOSE, 0, 0) } == 0 {
            return Err(format!(
                "Windows no pudo pedir el cierre del juego: {}",
                std::io::Error::last_os_error()
            ));
        }
        self.closing = Some(CloseRequest {
            window,
            pid,
            sent: Instant::now(),
            missing_since: None,
        });
        Ok(())
    }

    pub fn stop_recording(&mut self, db: &Db) -> Result<(), String> {
        self.checkpoint(db)?;
        self.record = false;
        Ok(())
    }

    pub fn tick(&mut self, db: &Db, updating: bool) -> Result<Option<String>, String> {
        if let Some(close) = &mut self.closing {
            let now = Instant::now();
            let window_present = (os::window_pid(close.window) == Some(close.pid)
                && unsafe { IsWindowVisible(close.window) } != 0)
                || os::find_game_window(|pid| pid == close.pid).is_some();
            if window_present {
                close.missing_since = None;
            } else {
                let missing = *close.missing_since.get_or_insert(now);
                // Give the game time to create a replacement window during shutdown.
                if now.duration_since(missing) >= Duration::from_millis(900) {
                    return self.finish(db, missing);
                }
            }
            if now.duration_since(close.sent) >= Duration::from_secs(12) && window_present {
                self.closing = None;
            }
        }
        let active = self.watch.active(os::process_list);
        // A helper in the installation directory may run during patching.
        // Keep waiting for a real window before starting the session.
        if updating && active && self.started.is_none() && self.window().is_none() {
            return Ok(None);
        }
        self.open = active;
        let now = Instant::now();
        if active {
            self.started.get_or_insert(now);
            self.last_active = now;
        }
        if self.started.is_some() {
            if self.record {
                self.ensure_session(db)?;
                if now >= self.next_save && active {
                    self.checkpoint(db)?;
                    self.next_save = now + Duration::from_secs(15);
                }
            }
            let direct = matches!(self.watch, Watch::Direct(_));
            if !active && (direct || self.last_active.elapsed() >= Duration::from_secs(5)) {
                let end = if direct { now } else { self.last_active };
                return self.finish(db, end);
            }
        }
        Ok(None)
    }

    fn finish(&mut self, db: &Db, end: Instant) -> Result<Option<String>, String> {
        self.open = false;
        self.closing = None;
        if !self.record || self.started.is_none() {
            return Ok(Some("Juego cerrado.".into()));
        }
        let elapsed = end
            .saturating_duration_since(self.started.unwrap_or(end))
            .as_secs();
        self.ensure_session(db)?;
        if let Some(id) = self.session {
            db.checkpoint(id, elapsed)?;
        }
        Ok(Some(format!(
            "Juego cerrado · Sesión guardada · {}",
            crate::duration(elapsed)
        )))
    }

    fn ensure_session(&mut self, db: &Db) -> Result<(), String> {
        if self.session.is_none() {
            self.session = Some(db.begin(self.game)?);
        }
        Ok(())
    }

    pub fn checkpoint(&mut self, db: &Db) -> Result<(), String> {
        if self.record
            && let Some(started) = self.started
        {
            self.ensure_session(db)?;
            if let Some(id) = self.session {
                db.checkpoint(
                    id,
                    self.last_active
                        .saturating_duration_since(started)
                        .as_secs(),
                )?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::windows::process::CommandExt, process::Command, ptr, thread};
    use windows_sys::Win32::{System::Threading::CREATE_NO_WINDOW, UI::WindowsAndMessaging::*};

    #[test]
    fn tracks_verified_process_without_rescanning_for_files_and_folders() {
        let path = std::env::current_exe().unwrap();
        let pid = std::process::id();
        let list = || {
            vec![(
                pid,
                path.file_name().unwrap().to_string_lossy().into_owned(),
            )]
        };
        let games = [
            Game {
                process: path.to_string_lossy().into_owned(),
                ..Game::default()
            },
            Game {
                source: "test".into(),
                folder: path.parent().unwrap().to_string_lossy().into_owned(),
                ..Game::default()
            },
        ];
        for game in games {
            let mut watch = Watch::Match {
                existing: HashSet::new(),
                target: GameProcess::for_game(&game).unwrap(),
                tracked: None,
            };
            assert!(watch.active(list));
            assert!(watch.active(|| panic!("the tracked process is still running")));
            let mut preexisting = Watch::Match {
                existing: HashSet::from([pid]),
                target: GameProcess::for_game(&game).unwrap(),
                tracked: None,
            };
            assert!(!preexisting.active(list));
        }
    }

    #[test]
    fn discovers_replacement_after_launcher_exits() {
        use std::{os::windows::io::IntoRawHandle, process::Stdio};
        let path = std::env::current_exe().unwrap();
        let mut child = Command::new(&path)
            .arg("--list")
            .stdout(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        assert!(child.wait().unwrap().success());
        let mut watch = Watch::Match {
            existing: HashSet::new(),
            target: GameProcess::exact(&path.to_string_lossy()).unwrap(),
            tracked: Some(Handle(child.into_raw_handle())),
        };
        assert!(!watch.active(Vec::new));
        assert!(watch.active(|| vec![(
            std::process::id(),
            path.file_name().unwrap().to_string_lossy().into_owned()
        )]));
        assert!(watch.active(|| panic!("replacement already tracked")));
    }

    #[test]
    fn a_detected_game_receives_a_normal_close_and_becomes_closed() {
        const TEST: &str =
            "running::tests::a_detected_game_receives_a_normal_close_and_becomes_closed";
        const CHILD: &str = "MEDULA_TEST_GAME_WINDOW";
        if std::env::var_os(CHILD).is_some() {
            fake_game();
            return;
        }

        let path = std::env::current_exe().unwrap();
        let game = Game {
            name: "Juego de prueba".into(),
            launch: path.to_string_lossy().into_owned(),
            ..Game::default()
        };
        let mut child = Command::new(&path)
            .args(["--exact", TEST])
            .env(CHILD, "1")
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let mut running = Running::attach(&game, child.id(), ptr::null_mut()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        while running.window().is_none() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(running.state(), "Abierto");
        assert!(running.window().is_some());
        running.request_close().unwrap();
        assert_eq!(running.state(), "Cierre solicitado");
        let db = Db::open(Path::new(":memory:")).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(status) = running.tick(&db, false).unwrap() {
                assert_eq!(status, "Juego cerrado.");
                break;
            }
            assert!(
                Instant::now() < deadline,
                "el juego quedó marcado como abierto"
            );
            thread::sleep(Duration::from_millis(20));
        }
        assert!(!running.is_open());
        assert!(
            child.try_wait().unwrap().is_none(),
            "el proceso aún debe estar limpiando"
        );
        assert!(child.wait().unwrap().success());
    }

    fn fake_game() {
        let class = os::wide("STATIC");
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                ptr::null(),
                WS_POPUP,
                -30_000,
                -30_000,
                1,
                1,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut message = MSG::default();
        loop {
            if unsafe { IsWindow(hwnd) } == 0 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "el juego de prueba no recibió el cierre"
            );
            while unsafe { PeekMessageW(&mut message, ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
                unsafe { DispatchMessageW(&message) };
            }
            thread::sleep(Duration::from_millis(10));
        }
        thread::sleep(Duration::from_secs(2));
    }
}
