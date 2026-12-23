mod collection;
mod installation;
mod launch;
mod mouse;
mod pc;
mod permissions;
mod prompts;
pub(crate) use prompts::InputPrompts;
mod stats;
use crate::stores::GameSource;
use crate::updates::{Control, Launch};
use crate::{
    audio, bluetooth,
    covers::{Covers, Crop},
    db::{Db, Game},
    library::{self, Scan},
    online_cover::Lookup,
    os::{self, MenuPress, Monitor, Pad},
    running::{GameProcess, Running},
    stores::{self, Store},
};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::InvalidateRect,
    UI::{Input::XboxController::*, WindowsAndMessaging::*},
};

pub const IMPORT_DONE: u32 = 0x8002;
pub const SCAN_DONE: u32 = 0x8003;
pub const HIBERNATE_DONE: u32 = 0x8004;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Player,
    Name,
    Launch,
    Folder,
    Args,
    Cover,
    Background,
    Process,
    Scan,
    Search,
}

#[derive(Clone)]
pub enum Action {
    SearchPc,
    SearchStore(Option<Store>),
    StopSearch,
    ShowResults(Option<Store>),
    ReturnHome,
    Noop,
    Permissions,
    PermissionEntry(usize),
    ChangePermission,
    PreviousApproval,
    LinkApproval,
    UnlinkApproval,
    RefreshPermissions,
    Back,
    ManageGames,
    Settings,
    AudioOutputs,
    SelectOutput(String),
    SoundSettings,
    Bluetooth,
    Discover,
    StopDiscovery,
    PairDevice(String),
    ConnectDevice(String),
    ConfirmDisconnect(String),
    DisconnectDevice(String),
    Display,
    Screen(String),
    Fullscreen,
    Tv,
    ResumeSelection,
    Startup,
    ControllerStartup,
    MouseSettings,
    PromptStyle,
    MouseEnabled,
    MouseSpeed,
    ScrollSpeed,
    MouseVibration,
    MouseInGame,
    Shortcut,
    GameBarSettings,
    Chord(usize),
    Import,
    ImportSelection,
    SkipDiscovered,
    ToggleDiscovered(usize),
    CollectionStores,
    FilterCollection(Option<Store>),
    OpenStore(Store),
    PrepareInstall(Store),
    BeginInstall(Store),
    InstallCommand(crate::install::Command),
    ShowInstaller,
    StopInstall,
    ConfirmStopInstall,
    Search,
    ClearSearch,
    ScanFolder,
    Scanned(PathBuf),
    Duplicates,
    ReviewPair(i64, i64),
    Merge(i64),
    EditCrop,
    SearchCover,
    ResetCrop,
    ApplyCrop,
    Exit,
    Hibernate,
    Add,
    Details,
    HiddenGames,
    SetHidden(i64, bool),
    Edit,
    Save,
    Field(Field),
    Browse(Field),
    OpenPath(Option<PathBuf>),
    Pick(PathBuf),
    PickDirectory,
    Type(Field),
    Clear(Field),
    Compatibility,
    Status(&'static str),
    VerifyTime,
    ResumeGame,
    ResumeWithSteamShortcut,
    ToggleGameFullscreen,
    CloseGame,
    ConfirmClose,
    StopTracking,
    LaunchSteps,
    ViewClient,
    Update(Control),
    ConfirmUpdate,
    StopLaunch,
    ConfirmStopLaunch,
    RetryLaunch,
    Play,
    Favorite,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    SearchPc,
    SearchProgress,
    Permissions,
    PermissionEntry,
    PreviousApproval,
    Menu,
    ManageGames,
    Settings,
    Mouse,
    AudioOutputs,
    Bluetooth,
    Discover,
    DisconnectBluetooth,
    Display,
    Shortcut,
    Details,
    HiddenGames,
    ReviewInstalled,
    Collection(Option<Store>),
    FilterClients,
    ChooseClient,
    ConfirmInstall(Store),
    Installation,
    StopInstall,
    CollectionStores,
    Form,
    Field(Field),
    Browser,
    ScanResults,
    Duplicates,
    Merge,
    CoverPreview,
    Keyboard,
    Status,
    Playing,
    Launch,
    LaunchSteps,
    StopLaunch,
    CancelUpdate,
    ConfirmClose,
    Exit,
    Hibernate,
}
pub struct Choice(pub String, pub String, pub Action);
impl Choice {
    fn new(title: impl Into<String>, detail: impl Into<String>, action: Action) -> Self {
        Self(title.into(), detail.into(), action)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum SettingsCategory {
    #[default]
    Profile,
    Controller,
    Startup,
}

impl SettingsCategory {
    pub const ALL: [Self; 3] = [Self::Profile, Self::Controller, Self::Startup];

    pub fn title(self) -> &'static str {
        match self {
            Self::Profile => "Perfil y pantalla",
            Self::Controller => "Mando",
            Self::Startup => "Inicio",
        }
    }

    fn step(self, delta: isize) -> Self {
        Self::ALL[(self as usize)
            .saturating_add_signed(delta)
            .min(Self::ALL.len() - 1)]
    }
}

impl Page {
    pub(crate) fn is_settings_page(self) -> bool {
        matches!(
            self,
            Self::Settings
                | Self::Display
                | Self::Mouse
                | Self::Shortcut
                | Self::Bluetooth
                | Self::Discover
                | Self::AudioOutputs
        )
    }
}

pub struct Layer {
    pub settings_category: SettingsCategory,
    pub settings_sidebar: bool,
    pub page: Page,
    pub focus: usize,
    pub menu_icon: Option<MenuIcon>,
    pub chart_day: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HeaderIcon {
    Progress,
    Audio,
    Bluetooth,
    Menu,
}

impl HeaderIcon {
    pub const ALL: [Self; 3] = [Self::Audio, Self::Bluetooth, Self::Menu];

    fn step(self, delta: isize, progress: bool) -> Self {
        if self == Self::Progress {
            return if delta > 0 || !progress {
                Self::Audio
            } else {
                self
            };
        }
        if self == Self::Audio && delta < 0 && progress {
            return Self::Progress;
        }
        let index = Self::ALL.iter().position(|&icon| icon == self).unwrap();
        Self::ALL[index.saturating_add_signed(delta).min(Self::ALL.len() - 1)]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MenuIcon {
    Exit,
    Hibernate,
}

impl MenuIcon {
    pub const ALL: [Self; 2] = [Self::Exit, Self::Hibernate];

    pub fn label(self) -> &'static str {
        match self {
            Self::Exit => "Cerrar Playbox",
            Self::Hibernate => "Hibernar PC",
        }
    }

    fn other(self) -> Self {
        match self {
            Self::Exit => Self::Hibernate,
            Self::Hibernate => Self::Exit,
        }
    }
}
struct Browser {
    field: Field,
    dir: Option<PathBuf>,
    entries: Vec<(PathBuf, bool)>,
}
struct Typing {
    field: Field,
    text: String,
    upper: bool,
    extra: bool,
}

#[derive(Clone, Copy)]
enum Handoff {
    Resume,
    ResumeWithSteamShortcut,
    ToggleGameFullscreen,
    Close,
}

struct PendingHandoff {
    action: Handoff,
    neutral_since: Option<Instant>,
}

impl PendingHandoff {
    fn ready(&mut self, now: Instant, held: bool) -> bool {
        if held {
            self.neutral_since = None;
            return false;
        }
        now.duration_since(*self.neutral_since.get_or_insert(now)) >= Duration::from_millis(100)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GameShortcut {
    Steam,
    ToggleFullscreen,
    AutoFullscreen,
}

struct PendingGameShortcut {
    kind: GameShortcut,
    window: HWND,
    deadline: Instant,
    focused_since: Option<Instant>,
}

impl PendingGameShortcut {
    fn ready(&mut self, now: Instant, foreground: HWND, can_send: bool) -> bool {
        if self.kind == GameShortcut::AutoFullscreen && foreground != self.window {
            self.window = foreground;
            self.focused_since = None;
        }
        if !can_send || self.window != foreground {
            self.focused_since = None;
            return false;
        }
        let delay = if self.kind == GameShortcut::AutoFullscreen {
            Duration::from_secs(3)
        } else {
            Duration::from_millis(120)
        };
        now.duration_since(*self.focused_since.get_or_insert(now)) >= delay
    }
}
pub enum Key {
    Char(char),
    Shift,
    Extra,
    Space,
    Delete,
    Done,
    Cancel,
}
pub enum Input {
    Left,
    Right,
    Up,
    Down,
    Accept,
    Back,
    Menu,
    PreviousTab,
    NextTab,
    Favorite,
    Details,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Chart(usize),
    ApplyCrop,
    ResetCrop,
    Card(usize),
    CollectionCard,
    CollectionGame(usize),
    CollectionOpen,
    ClientFilter,
    CollectionStores,
    Choice(usize),
    Key(usize),
    SettingsCategory(SettingsCategory),
    Header(HeaderIcon),
    MenuIcon(MenuIcon),
    Play,
    Details,
    Back,
}

#[derive(Default)]
pub struct Status {
    pub text: String,
    pub fade_at: Option<Instant>,
}

impl Status {
    fn set(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.fade_at = None;
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.fade_at = None;
    }
}

pub struct App {
    pub hwnd: HWND,
    db: Db,
    pub covers: Covers,
    pub motion: crate::view::Motion,
    pub(crate) draw_buffer: crate::view::BackBuffer,
    pub games: Vec<Game>,
    pub filtered: Vec<usize>,
    pub selected: usize,
    collection_focused: bool,
    pub header: Option<HeaderIcon>,
    pub action_focused: bool,
    pub action_selected: usize,
    pub chart_day: Option<usize>,
    pub query: String,
    pub visible: usize,
    pub collection_columns: usize,
    pub layers: Vec<Layer>,
    pub displays: Vec<Monitor>,
    outputs: Option<Vec<audio::Output>>,
    next_audio_refresh: Instant,
    bluetooth: Option<bluetooth::Session>,
    links: bluetooth::Links,
    chosen_screen: String,
    pub fullscreen: bool,
    pub tv: bool,
    resume_selection: bool,
    startup: bool,
    controller_startup: bool,
    shortcut: usize,
    draft: Game,
    browser: Option<Browser>,
    typing: Option<Typing>,
    pub status: Status,
    pub player: String,
    pub clock: String,
    prompts: prompts::PromptState,
    pub weekday: usize,
    stats: stats::Sync,
    next_minute: Instant,
    mouse_position: Option<(i32, i32)>,
    pub pad: Pad,
    mouse: mouse::Mouse,
    pub hits: Vec<(RECT, Hit)>,
    active: bool,
    raised_over: Option<HWND>,
    guide_retry: Option<Instant>,
    import: Option<Receiver<stores::Discovery>>,
    pc: pc::Pc,
    discovered: Vec<(Game, bool)>,
    review_queued: bool,
    installed_sources: HashSet<GameSource>,
    unavailable_sources: HashSet<GameSource>,
    collection: Vec<Game>,
    titles: Vec<collection::Title>,
    collection_index: collection::Index,
    playtime_detail: Option<(i64, crate::db::PlaytimeDetail)>,
    scan_job: Option<Receiver<Result<Scan, String>>>,
    hibernating: Option<Receiver<Result<(), String>>>,
    scan_result: Option<Scan>,
    duplicate_pairs: Vec<(i64, i64)>,
    merge_pair: Option<(i64, i64)>,
    pub cover_preview: Option<(String, Crop)>,
    pub online_preview: Option<Lookup>,
    pub running: Option<Running>,
    permission_review: Option<permissions::Review>,
    pub launch: Option<Launch>,
    pub installation: Option<crate::install::Task>,
    handoff: Option<PendingHandoff>,
    game_shortcut: Option<PendingGameShortcut>,
    selected_open: Option<(i64, bool)>,
    next_scan: Instant,
    next_track: Instant,
    timer_ms: u32,
}

impl App {
    pub fn new(hwnd: HWND, db: Db, cover_cache: Option<PathBuf>) -> Result<Self, String> {
        let mut collection = db.store_collection()?;
        collection.extend(stores::riot_catalog());
        let mut app = Self {
            hwnd,
            player: db.setting("player_name").trim().to_owned(),
            clock: String::new(),
            prompts: prompts::PromptState::new(&db.setting("input_prompts")),
            weekday: 7,
            stats: stats::Sync::default(),
            next_minute: Instant::now(),
            mouse_position: None,
            chosen_screen: db.setting("screen"),
            fullscreen: db.setting("windowed") != "1",
            tv: db.setting("tv") == "1",
            resume_selection: db.setting("resume") != "0",
            shortcut: db
                .setting("shortcut")
                .parse::<usize>()
                .unwrap_or_default()
                .min(os::CHORDS.len() - 1),
            mouse: mouse::Mouse::new(&db),
            db,
            covers: Covers::new(hwnd as isize, cover_cache),
            motion: crate::view::Motion::new(),
            draw_buffer: crate::view::BackBuffer::default(),
            games: Vec::new(),
            filtered: Vec::new(),
            selected: 0,
            collection_focused: false,
            header: None,
            action_focused: false,
            action_selected: 0,
            chart_day: None,
            query: String::new(),
            visible: 4,
            collection_columns: 6,
            layers: Vec::new(),
            displays: os::monitors(),
            outputs: None,
            next_audio_refresh: Instant::now(),
            bluetooth: None,
            links: bluetooth::Links::default(),
            draft: Game::default(),
            browser: None,
            typing: None,
            status: Status::default(),
            pad: Pad::new(),
            startup: os::autostart(),
            controller_startup: os::controller_enabled(),
            hits: Vec::new(),
            active: false,
            raised_over: None,
            guide_retry: None,
            import: None,
            pc: pc::Pc::default(),
            discovered: Vec::new(),
            review_queued: false,
            installed_sources: HashSet::new(),
            unavailable_sources: HashSet::new(),
            collection,
            titles: vec![],
            collection_index: collection::Index::default(),
            playtime_detail: None,
            scan_job: None,
            hibernating: None,
            scan_result: None,
            duplicate_pairs: Vec::new(),
            merge_pair: None,
            cover_preview: None,
            online_preview: None,
            running: None,
            permission_review: None,
            launch: None,
            installation: None,
            handoff: None,
            game_shortcut: None,
            selected_open: None,
            next_scan: Instant::now(),
            next_track: Instant::now(),
            timer_ms: 0,
        };
        let recent = app.db.setting("selected").parse().ok();
        app.games = app.db.games()?;
        app.rebuild_collection();
        app.refresh_filter(if app.resume_selection { recent } else { None });
        app.refresh_clock();
        Ok(app)
    }

    pub fn prompt_player_name(&mut self) {
        if self.player.is_empty() && self.layers.is_empty() {
            self.action(Action::Type(Field::Player));
        }
    }

    pub fn editing_player(&self) -> bool {
        self.layers
            .last()
            .is_some_and(|layer| layer.page == Page::Keyboard)
            && self
                .typing
                .as_ref()
                .is_some_and(|t| t.field == Field::Player)
    }

    pub fn refresh_clock(&mut self) {
        let mut time = windows_sys::Win32::Foundation::SYSTEMTIME::default();
        unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut time) };
        let weekday = (time.wDayOfWeek as usize + 6) % 7;
        if self.weekday != 7 && self.weekday != weekday {
            self.stats.request();
            self.playtime_detail = None;
        }
        self.weekday = weekday;
        let remaining = 60000 - u64::from(time.wSecond) * 1000 - u64::from(time.wMilliseconds);
        self.next_minute = Instant::now() + Duration::from_millis(remaining);
        let next = format!("{:02}:{:02}", time.wHour, time.wMinute);
        if self.clock != next {
            self.clock = next;
            if !self.hwnd.is_null() {
                self.repaint();
            }
        }
    }

    pub(crate) fn input_prompts(&self) -> InputPrompts {
        self.prompts.current(self.pad.in_use)
    }

    pub fn desktop_input(&mut self) {
        if self.pad.in_use {
            self.pad.in_use = false;
            self.repaint();
        }
    }

    pub fn mouse_moved(&mut self, x: i32, y: i32) {
        // Windows can send WM_MOUSEMOVE on a window change even if the mouse is still.
        if let Some((old_x, old_y)) = self.mouse_position {
            if x.abs_diff(old_x).max(y.abs_diff(old_y)) < 3 {
                return;
            }
            self.desktop_input();
        }
        self.mouse_position = Some((x, y));
    }

    pub fn repaint(&self) {
        unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
    }

    pub fn active(&mut self, active: bool) {
        if active {
            self.reset_mouse();
        }
        if active
            && !self.active
            && let Some(store) = self.pc.browsing.take()
            && !self.installing_from(store)
        {
            self.pc.clients.release(store, 15, &self.games);
        }
        self.active = active;
        if active {
            self.refresh_clock();
        }
        if active
            && self.status.text
                == "Selecciona la ventana de Playbox para que el juego deje de recibir el mando."
        {
            self.status.clear();
            self.repaint();
        }
        self.update_timer();
    }

    fn update_timer(&mut self) {
        let interval = if !self.pad.connected {
            350
        } else if self.mouse.enabled_now() {
            15
        } else if self.active || self.raised_over.is_some() {
            22
        } else {
            32
        };
        if self.timer_ms != interval {
            self.timer_ms = interval;
            unsafe { SetTimer(self.hwnd, 1, interval, None) };
        }
    }

    pub fn tick(&mut self) {
        self.poll_stats();
        self.poll_install();
        self.poll_pc();
        self.poll_launch();
        if let Some(running) = self.running.as_mut()
            && Instant::now() >= self.next_track
        {
            self.next_track = Instant::now()
                + Duration::from_millis(if self.launch.is_some() { 500 } else { 950 });
            let previous = running.state();
            let updating = self
                .launch
                .as_ref()
                .is_some_and(|l| l.sample.phase.updating());
            match running.tick(&self.db, updating) {
                Ok(Some(status)) => self.finish_game(status),
                Err(error) => self.finish_game(format!("No se pudo registrar la sesión: {error}")),
                _ if previous != running.state() => {
                    if previous == "Cierre solicitado" && running.is_open() {
                        self.status
                            .set("El juego sigue abierto. Pulsa Guía si pide confirmar el cierre.");
                    }
                    self.repaint();
                }
                _ => {}
            }
            self.check_launch_window();
        }
        let foreground = unsafe { GetForegroundWindow() };
        let active = foreground == self.hwnd;
        if self.raised_over.is_some_and(|owner| owner != foreground)
            || (self.raised_over.is_some() && unsafe { IsIconic(self.hwnd) != 0 })
        {
            self.clear_raise();
        }
        if active != self.active {
            self.active(active);
        }
        if Instant::now() >= self.next_minute {
            if unsafe { IsIconic(self.hwnd) } == 0 {
                self.refresh_clock();
            } else {
                self.next_minute = Instant::now() + Duration::from_secs(60);
            }
        }
        if self.bluetooth.is_some() {
            self.tick_bluetooth();
        }
        if let Some(message) = self.links.poll(self.bluetooth.as_ref()) {
            if self
                .layers
                .last()
                .is_some_and(|layer| layer.page == Page::Bluetooth)
            {
                self.status.set(message);
                self.repaint();
            }
        }
        if active
            && self
                .layers
                .last()
                .is_some_and(|layer| layer.page == Page::AudioOutputs)
            && Instant::now() >= self.next_audio_refresh
        {
            self.refresh_audio();
        }
        if active
            && self.layers.is_empty()
            && self.running.is_none()
            && self.launch.is_none()
            && self.review_queued
        {
            self.open_install_review();
            self.repaint();
        }
        if active && Instant::now() >= self.next_scan {
            self.refresh_selected_state();
        }
        if self
            .guide_retry
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.guide_retry = None;
            if !active && self.raised_over != Some(foreground) {
                self.show_from_controller();
                return;
            }
        }
        let was_connected = self.pad.connected;
        let was_using_pad = self.pad.in_use;
        let before = self.input_prompts();
        let (keys, mut menu) = self.pad.sample(self.shortcut);
        if active && keys != 0 {
            self.prompts.observe(keys);
        }
        let prompts_changed = before != self.input_prompts();
        let was_mouse = self.mouse.enabled_now();
        self.mouse_tick(foreground, &mut menu);
        if was_connected != self.pad.connected || was_mouse != self.mouse.enabled_now() {
            self.update_timer();
        }
        let battery_changed = (active || self.raised_over.is_some()) && self.pad.refresh_battery();
        if was_using_pad != self.pad.in_use || battery_changed || prompts_changed {
            self.repaint();
        }
        if menu.is_some() {
            self.game_shortcut = None;
        }
        self.deliver_game_shortcut(foreground);
        if let Some(pending) = &mut self.handoff {
            if !active {
                pending.neutral_since = None;
                return;
            }
            if pending.ready(Instant::now(), self.pad.accept_or_back_held()) {
                let action = pending.action;
                self.handoff = None;
                self.complete_handoff(action);
            }
            return;
        }
        self.controller_input(
            keys,
            menu,
            active
                || (self.raised_over.is_some()
                    && (self.running.is_none() || self.launch.is_some())),
        );
    }

    pub fn opened_by_guide(&mut self, pad: Pad) {
        self.pad = pad;
        self.controller_input(0, Some(MenuPress::Guide), false);
    }

    fn controller_input(&mut self, keys: u16, menu: Option<MenuPress>, can_navigate: bool) {
        if let Some(menu) = menu {
            if self.pc.searching() {
                if matches!(menu, MenuPress::Guide) {
                    self.show_from_controller();
                }
                return;
            }
            if matches!(menu, MenuPress::Options) {
                if self.active {
                    if let Some(menu) = self
                        .layers
                        .iter()
                        .rposition(|layer| layer.page == Page::Menu)
                    {
                        self.layers.truncate(menu);
                        self.sync_bluetooth();
                    } else {
                        self.push(Page::Menu);
                    }
                    self.repaint();
                }
                return;
            }
            if matches!(menu, MenuPress::Guide) {
                // Other handlers may respond to the same press slightly later.
                self.guide_retry = Some(Instant::now() + Duration::from_millis(180));
            }
            if can_navigate {
                if self.launch.is_some() || self.installation.is_some() && self.running.is_none() {
                    self.open_progress();
                    self.repaint();
                    return;
                }
                if self.running.is_none() {
                    self.attach_selected();
                }
                if self.running.is_some() {
                    self.open_game_menu();
                    self.repaint();
                } else {
                    self.input(Input::Menu);
                }
            } else {
                self.show_from_controller();
            }
            return;
        }
        if !can_navigate {
            return;
        }
        for (flag, input) in [
            (XINPUT_GAMEPAD_DPAD_LEFT, Input::Left),
            (XINPUT_GAMEPAD_DPAD_RIGHT, Input::Right),
            (XINPUT_GAMEPAD_DPAD_UP, Input::Up),
            (XINPUT_GAMEPAD_DPAD_DOWN, Input::Down),
            (XINPUT_GAMEPAD_A, Input::Accept),
            (XINPUT_GAMEPAD_B, Input::Back),
            (XINPUT_GAMEPAD_LEFT_SHOULDER, Input::PreviousTab),
            (XINPUT_GAMEPAD_RIGHT_SHOULDER, Input::NextTab),
            (XINPUT_GAMEPAD_Y, Input::Favorite),
            (XINPUT_GAMEPAD_X, Input::Details),
        ] {
            if keys & flag != 0 {
                self.input(input);
            }
        }
    }

    fn show_from_controller(&mut self) {
        self.reset_mouse();
        self.clear_raise();
        let prior = unsafe { GetForegroundWindow() };
        if prior != self.hwnd && !prior.is_null() && !self.pc.searching() {
            self.attach_foreground(prior);
        }
        if let Some(game_window) = self
            .running
            .as_ref()
            .filter(|running| running.owns_window(prior))
            .and_then(Running::window)
        {
            unsafe { ShowWindowAsync(game_window, SW_MINIMIZE) };
        }
        let mut foreground = unsafe {
            if IsIconic(self.hwnd) != 0 || IsWindowVisible(self.hwnd) == 0 {
                ShowWindow(self.hwnd, SW_RESTORE);
            }
            SetForegroundWindow(self.hwnd);
            GetForegroundWindow()
        };
        if foreground != self.hwnd
            && self
                .running
                .as_ref()
                .is_some_and(|running| running.owns_window(foreground))
        {
            if let Some(running) = &mut self.running {
                running.prefer_window(foreground);
            }
            unsafe {
                ShowWindowAsync(foreground, SW_MINIMIZE);
                SetForegroundWindow(self.hwnd);
                foreground = GetForegroundWindow();
            }
        }
        // A background app can be denied keyboard focus. Keep the launcher visible
        // and accept its controller until the user switches to another window.
        if foreground != self.hwnd && self.set_topmost(true) {
            self.raised_over = Some(foreground);
            if self.running.is_some() && self.launch.is_none() {
                self.status.set(
                    "Selecciona la ventana de Playbox para que el juego deje de recibir el mando.",
                );
            }
        }
        self.active(foreground == self.hwnd);
        self.repaint();
    }

    fn set_topmost(&self, topmost: bool) -> bool {
        let z_order = if topmost {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        unsafe {
            SetWindowPos(
                self.hwnd,
                z_order,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            ) != 0
        }
    }

    fn clear_raise(&mut self) {
        if self.raised_over.take().is_some() {
            self.set_topmost(false);
            self.update_timer();
        }
    }

    fn minimize(&mut self) {
        self.guide_retry = None;
        self.clear_raise();
        self.trim_game_backgrounds();
        self.draw_buffer.clear();
        unsafe { ShowWindow(self.hwnd, SW_MINIMIZE) };
        self.active(false);
    }

    pub fn trim_game_backgrounds(&mut self) {
        if self.running.is_some() {
            let keep = self.background_path().to_owned();
            self.covers.retain_game_background(&keep);
        }
    }

    pub fn background_path(&self) -> &str {
        if let Some(launch) = &self.launch {
            if self.layers.iter().any(|l| l.page == Page::Launch) {
                return launch.game.background_path();
            }
            return self.current().map_or("", Game::background_path);
        }
        // Guide can attach to a game different from the selected card.
        let game = match &self.running {
            Some(running) => self.games.iter().find(|g| g.id == running.game),
            None => self.current(),
        };
        game.map_or("", Game::background_path)
    }

    fn attach_foreground(&mut self, hwnd: HWND) {
        if self.launch.is_some() {
            return;
        }
        if let Some(running) = &mut self.running {
            if running.owns_window(hwnd) {
                running.prefer_window(hwnd);
                self.open_game_menu();
            }
            return;
        }
        let Some(pid) = os::window_pid(hwnd) else {
            return;
        };
        let Some(image) = os::process_path(pid) else {
            return;
        };
        let Some(game) = self.games.iter().find(|game| {
            GameProcess::for_game(game).is_some_and(|process| process.accepts_path(&image))
        }) else {
            return;
        };
        if let Some(running) = Running::attach(game, pid, hwnd) {
            self.running = Some(running);
            self.next_track = Instant::now();
            self.open_game_menu();
        }
    }

    fn attach_selected(&mut self) {
        let Some(game) = self.current() else {
            return;
        };
        let Some(pid) = GameProcess::for_game(game).and_then(|process| process.find()) else {
            return;
        };
        if let Some(running) = Running::attach(game, pid, std::ptr::null_mut()) {
            self.running = Some(running);
            self.next_track = Instant::now();
        }
    }

    fn open_game_menu(&mut self) {
        if self
            .layers
            .last()
            .is_none_or(|layer| layer.page != Page::Playing)
        {
            self.layers.clear();
            self.hits.clear();
            self.push(Page::Playing);
        }
    }

    fn refresh_selected_state(&mut self) {
        self.next_scan = Instant::now() + Duration::from_secs(1);
        let selected = self.current().and_then(|game| {
            if self
                .running
                .as_ref()
                .is_some_and(|running| running.game == game.id)
            {
                return None;
            }
            let process = GameProcess::for_game(game)?;
            Some((game.id, process.find().is_some()))
        });
        if selected != self.selected_open {
            self.selected_open = selected;
            self.repaint();
        }
    }

    pub fn game_state(&self, game: &Game) -> &'static str {
        if let Some(running) = self
            .running
            .as_ref()
            .filter(|running| running.game == game.id)
        {
            return running.state();
        }
        if let Some((_, open)) = self.selected_open.filter(|(id, _)| *id == game.id) {
            return if open { "Abierto" } else { "Cerrado" };
        }
        if GameProcess::for_game(game).is_some() {
            "Comprobando…"
        } else {
            "Proceso sin configurar"
        }
    }

    fn schedule_handoff(&mut self, action: Handoff) {
        self.game_shortcut = None;
        if self.pad.accept_or_back_held() {
            self.status.set("Suelta el botón para continuar.");
        }
        self.handoff = Some(PendingHandoff {
            action,
            neutral_since: None,
        });
    }

    fn complete_handoff(&mut self, action: Handoff) {
        if self.status.text == "Suelta el botón para continuar." {
            self.status.clear();
        }
        match action {
            Handoff::Resume | Handoff::ResumeWithSteamShortcut | Handoff::ToggleGameFullscreen => {
                let window = self.running.as_ref().and_then(Running::window);
                let shortcut = match action {
                    Handoff::ResumeWithSteamShortcut => Some(GameShortcut::Steam),
                    Handoff::ToggleGameFullscreen => Some(GameShortcut::ToggleFullscreen),
                    _ => None,
                };
                if shortcut.is_some() && window.is_none() {
                    self.status
                        .set("No se encontró la ventana del juego para enviar el atajo.");
                    self.repaint();
                    return;
                }
                if let Some(window) = window {
                    unsafe {
                        if IsIconic(window) != 0 {
                            ShowWindowAsync(window, SW_RESTORE);
                        }
                        SetForegroundWindow(window);
                    }
                    if let Some(kind) = shortcut {
                        self.game_shortcut = Some(PendingGameShortcut {
                            kind,
                            window,
                            deadline: Instant::now() + Duration::from_secs(2),
                            focused_since: None,
                        });
                    }
                }
                self.minimize();
            }
            Handoff::Close => {
                if let Some(running) = &mut self.running {
                    self.status.set(match running.request_close() {
                        Ok(()) => {
                            self.layers.clear();
                            self.hits.clear();
                            "Cerrando el juego…".into()
                        }
                        Err(error) => error,
                    });
                }
            }
        }
        self.repaint();
    }

    fn deliver_game_shortcut(&mut self, foreground: HWND) {
        let Some(pending) = &mut self.game_shortcut else {
            return;
        };
        let now = Instant::now();
        let kind = pending.kind;
        if now >= pending.deadline {
            self.game_shortcut = None;
            self.status.set(if kind == GameShortcut::Steam {
                "No se pudo enviar Mayús + Tab a la ventana del juego."
            } else {
                "No se pudo enviar F11 a la ventana del juego."
            });
            self.repaint();
            return;
        }
        let steam = kind == GameShortcut::Steam;
        let target_ready = !foreground.is_null()
            && (kind == GameShortcut::AutoFullscreen || foreground == pending.window)
            && self.running.as_ref().is_some_and(|running| {
                (steam || (running.fullscreen_f11 && running.is_open() && !running.is_closing()))
                    && running.owns_window(foreground)
            })
            && !self.pad.accept_or_back_held()
            && if steam {
                os::overlay_shortcut_keys_released()
            } else {
                os::f11_available()
            };
        if !pending.ready(now, foreground, target_ready) {
            return;
        }
        if !steam {
            let Some(fullscreen) = os::game_fullscreen(foreground) else {
                return;
            };
            if kind == GameShortcut::AutoFullscreen && fullscreen {
                self.game_shortcut = None;
                return;
            }
        }
        self.game_shortcut = None;
        let result = if steam {
            os::send_steam_shortcut(foreground)
        } else {
            os::send_f11(foreground)
        };
        if let Err(error) = result {
            self.status.set(error);
            self.repaint();
        }
    }

    pub fn display_changed(&mut self) {
        self.draw_buffer.clear();
        self.displays = os::monitors();
        if self.running.is_none() {
            self.place_window();
        }
        self.repaint();
    }

    pub fn place_window(&self) {
        let Some(screen) = self
            .displays
            .iter()
            .find(|m| m.id == self.chosen_screen)
            .or_else(|| self.displays.first())
        else {
            return;
        };
        let (frame, style) = if self.fullscreen {
            (screen.rect, WS_POPUP as i32)
        } else {
            let w = (screen.work.right - screen.work.left) * 88 / 100;
            let h = (screen.work.bottom - screen.work.top) * 86 / 100;
            let x = (screen.work.left + screen.work.right - w) / 2;
            let y = (screen.work.top + screen.work.bottom - h) / 2;
            (
                RECT {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                },
                WS_OVERLAPPEDWINDOW as i32,
            )
        };
        unsafe {
            let visible = GetWindowLongW(self.hwnd, GWL_STYLE) & WS_VISIBLE as i32;
            SetWindowLongW(
                self.hwnd,
                GWL_STYLE,
                style | visible | WS_CLIPCHILDREN as i32,
            );
            SetWindowPos(
                self.hwnd,
                std::ptr::null_mut(),
                frame.left,
                frame.top,
                frame.right - frame.left,
                frame.bottom - frame.top,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }

    pub fn checkpoint(&mut self) {
        self.reset_mouse();
        self.remember_selection();
        if let Some(running) = &mut self.running {
            let _ = running.checkpoint(&self.db);
        }
    }

    fn finish_game(&mut self, status: String) {
        self.release_game_client();
        self.clear_launch();
        self.guide_retry = None;
        self.handoff = None;
        self.game_shortcut = None;
        self.clear_raise();
        self.running = None;
        self.selected_open = None;
        self.next_scan = Instant::now();
        self.layers.clear();
        self.status.set(status);
        self.stats.after_game();
        self.reload(self.current().map(|game| game.id));
        unsafe {
            ShowWindow(self.hwnd, SW_RESTORE);
            SetForegroundWindow(self.hwnd);
        }
        self.place_window();
        self.active(unsafe { GetForegroundWindow() == self.hwnd });
        self.repaint();
    }

    pub fn current(&self) -> Option<&Game> {
        if self.collection_card_focused() {
            return None;
        }
        self.filtered
            .get(self.selected)
            .and_then(|&index| self.games.get(index))
    }

    pub fn has_collection_card(&self) -> bool {
        true
    }

    pub fn collection_card_focused(&self) -> bool {
        self.has_collection_card() && (self.collection_focused || self.filtered.is_empty())
    }

    pub fn rail_position(&self) -> usize {
        if self.collection_card_focused() {
            self.filtered.len()
        } else {
            self.selected
        }
    }

    pub fn rail_count(&self) -> usize {
        self.filtered.len() + usize::from(self.has_collection_card())
    }

    fn move_rail(&mut self, delta: isize) {
        let position = self
            .rail_position()
            .saturating_add_signed(delta)
            .min(self.rail_count().saturating_sub(1));
        self.collection_focused = position >= self.filtered.len();
        self.selected = position.min(self.filtered.len().saturating_sub(1));
    }

    pub fn all_time(&self) -> u64 {
        self.games.iter().map(|g| g.seconds).sum()
    }

    pub fn screen_label(&self) -> &str {
        self.displays
            .iter()
            .find(|m| m.id == self.chosen_screen)
            .or_else(|| self.displays.first())
            .map(|m| m.label.as_str())
            .unwrap_or("Sin información de pantalla")
    }

    pub fn shortcut_label(&self) -> &str {
        os::CHORDS[self.shortcut].0
    }

    fn refresh_filter(&mut self, id: Option<i64>) {
        let query = self.query.to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        self.filtered = (0..self.games.len())
            .filter(|&i| {
                !self.games[i].hidden && !self.unavailable_sources.contains(&self.games[i].source)
            })
            .filter(|&i| {
                if words.is_empty() {
                    return true;
                }
                let title = self.games[i].name.to_lowercase();
                words.iter().all(|word| title.contains(word))
            })
            .collect();
        self.selected = id
            .and_then(|id| self.filtered.iter().position(|&i| self.games[i].id == id))
            .unwrap_or_else(|| self.selected.min(self.filtered.len().saturating_sub(1)));
        if self.current().map(|g| g.id) != id || self.current().is_none() {
            self.chart_day = None;
        }
    }

    fn reload(&mut self, id: Option<i64>) {
        self.playtime_detail = None;
        match self.db.games() {
            Ok(games) => {
                self.games = games;
                self.rebuild_collection();
                self.refresh_filter(id);
            }
            Err(error) => self
                .status
                .set(format!("Error al leer la biblioteca: {error}")),
        }
    }

    fn remember_selection(&mut self) {
        if self.resume_selection
            && let Some(game) = self.current()
            && let Err(error) = self.db.set("selected", &game.id.to_string())
        {
            self.status.set(error);
        }
    }

    pub fn scan(&mut self, quiet: bool) {
        if self.installation.is_some() {
            self.status
                .set("Hay una instalación en curso. Se actualizará al terminar.");
            return;
        }
        if self.import.is_some() {
            self.status.set("La búsqueda de juegos sigue en curso.");
            return;
        }
        if !quiet {
            self.status.set("Buscando juegos instalados…");
        }
        let (tx, rx) = mpsc::channel();
        let hwnd = self.hwnd as isize;
        let saved = self.games.clone();
        self.import = Some(rx);
        thread::spawn(move || {
            if tx.send(stores::discover(&saved)).is_ok() {
                unsafe { PostMessageW(hwnd as _, IMPORT_DONE, quiet as usize, 0) };
            }
        });
    }

    pub fn import_done(&mut self, quiet: bool) {
        let Some(rx) = self.import.as_ref() else {
            return;
        };
        let scan = match rx.try_recv() {
            Ok(scan) => scan,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.import = None;
                self.status
                    .set("No se pudo terminar la búsqueda de juegos instalados.");
                self.repaint();
                return;
            }
        };
        self.import = None;
        self.stats.request();
        if let Err(error) = self.apply_discovery(scan) {
            self.status.set(error);
        } else if self.discovered.is_empty() {
            if !quiet {
                self.status.set("No se encontraron juegos nuevos.");
            }
        } else if self.layers.is_empty()
            || (!quiet
                && self
                    .layers
                    .last()
                    .is_some_and(|layer| matches!(layer.page, Page::ManageGames | Page::Menu)))
        {
            self.open_install_review();
        } else {
            self.review_queued = true;
        }
        self.repaint();
    }

    // Share the local cache between startup and a manual client search.
    // Only refresh a store if its snapshot actually changed.
    fn sync_collections(&mut self, collections: &[(Store, Vec<Game>)]) -> Result<(), String> {
        let mut changed = false;
        for (store, games) in collections {
            if games.is_empty() {
                continue;
            }
            let previous: std::collections::HashMap<_, _> = self
                .collection
                .iter()
                .filter(|g| g.source.store == Some(*store))
                .map(|g| (&g.source, g))
                .collect();
            let replace = match store {
                Store::Gog => Some(Store::Gog),
                Store::Epic => Some(Store::Epic),
                Store::Steam | Store::Ea => None,
                Store::Riot => continue,
            };
            if (replace.is_none() || previous.len() == games.len())
                && games.iter().all(|g| {
                    previous.get(&g.source).is_some_and(|old| {
                        old.name == g.name
                            && (g.auto_cover.is_empty() || old.auto_cover == g.auto_cover)
                    })
                })
            {
                continue;
            }
            self.db.save_collection(games, replace)?;
            changed = true;
        }
        if changed {
            self.collection = self.db.store_collection()?;
            self.collection.extend(stores::riot_catalog());
        }
        Ok(())
    }

    fn apply_discovery(&mut self, scan: stores::Discovery) -> Result<(), String> {
        let selected = self.current().map(|game| game.id);
        let aliases: HashSet<_> = self.db.merged_source_keys()?.into_iter().collect();
        let existing: HashSet<_> = self
            .games
            .iter()
            .filter(|game| !game.source.is_local())
            .map(|game| &game.source)
            .collect();
        let known: Vec<_> = scan
            .installed
            .iter()
            .filter(|game| existing.contains(&game.source))
            .cloned()
            .collect();
        self.db.import(&known)?;
        self.sync_collections(&scan.collections)?;
        self.installed_sources = scan
            .installed
            .iter()
            .map(|game| game.source.clone())
            .collect();
        self.unavailable_sources = scan.unavailable;
        self.discovered.clear();
        self.review_queued = false;
        let mut distinct = HashSet::new();
        for game in scan.installed {
            if !aliases.contains(&game.source)
                && !self
                    .games
                    .iter()
                    .any(|saved| library::already_added(&game, saved))
                && distinct.insert(game.source.clone())
            {
                self.discovered.push((game, true));
            }
        }
        self.covers.retry_missing();
        self.reload(selected);
        Ok(())
    }

    fn open_install_review(&mut self) {
        self.review_queued = false;
        if !self.discovered.is_empty() {
            self.status.clear();
            self.push(Page::ReviewInstalled);
            self.hits.clear();
        }
    }

    fn import_selection(&mut self) {
        let selected: Vec<_> = self
            .discovered
            .iter()
            .filter(|(game, checked)| {
                *checked
                    && Path::new(&game.folder).is_dir()
                    && (!Path::new(&game.launch).is_absolute() || Path::new(&game.launch).is_file())
            })
            .map(|(game, _)| game.clone())
            .collect();
        if selected.is_empty() {
            self.status
                .set("Selecciona al menos un juego que siga instalado.");
            return;
        }
        if let Err(error) = self.db.import(&selected) {
            self.status
                .set(format!("No se pudo agregar la selección: {error}"));
            return;
        }
        let count = selected.len();
        let current = self.current().map(|game| game.id);
        self.discovered.clear();
        self.layers.clear();
        self.hits.clear();
        self.reload(current);
        self.status.set(if count == 1 {
            "Juego agregado a la biblioteca.".into()
        } else {
            format!("{count} juegos agregados a la biblioteca.")
        });
    }

    fn chart_input(day: &mut Option<usize>, input: Input) {
        let Some(index) = *day else { return };
        *day = match input {
            Input::Up | Input::Back => None,
            Input::Left | Input::PreviousTab => Some(index.saturating_sub(1)),
            Input::Right | Input::NextTab => Some((index + 1).min(6)),
            _ => Some(index),
        };
    }

    pub fn input(&mut self, input: Input) {
        if self.pc.searching() && matches!(input, Input::Back | Input::Menu) {
            self.stop_pc_search();
            self.repaint();
            return;
        }
        if self.handoff.is_some() {
            return;
        }
        if matches!(input, Input::Back)
            && self
                .layers
                .last()
                .is_some_and(|layer| layer.page == Page::Playing)
        {
            self.schedule_handoff(Handoff::Resume);
            self.repaint();
            return;
        }
        if matches!(input, Input::Menu) {
            self.toggle_menu();
        } else if let Some(layer) = self.layers.last() {
            if layer.page == Page::Details && layer.chart_day.is_some() {
                Self::chart_input(&mut self.layers.last_mut().unwrap().chart_day, input);
            } else if matches!(layer.page, Page::Launch | Page::LaunchSteps) {
                self.launch_input(input);
            } else if layer.page == Page::CoverPreview {
                self.adjust_cover(input);
            } else if layer.page == Page::Keyboard {
                self.keyboard_input(input);
            } else if matches!(layer.page, Page::Collection(_)) {
                self.collection_input(input, layer.focus);
            } else if layer.page == Page::Settings
                && (layer.settings_sidebar || matches!(input, Input::Left | Input::Right))
                && !matches!(input, Input::Back)
            {
                if let Some(layer) = self.layers.last_mut() {
                    match input {
                        Input::Left => layer.settings_sidebar = true,
                        Input::Right | Input::Accept => layer.settings_sidebar = false,
                        Input::Up | Input::Down => {
                            let category = layer
                                .settings_category
                                .step(if matches!(input, Input::Up) { -1 } else { 1 });
                            if category != layer.settings_category {
                                layer.settings_category = category;
                                layer.focus = 0;
                            }
                        }
                        _ => {}
                    }
                }
            } else if let Some(icon) = layer.menu_icon {
                match input {
                    Input::Left => self.layers.last_mut().unwrap().menu_icon = None,
                    Input::Up | Input::Down => {
                        self.layers.last_mut().unwrap().menu_icon = Some(icon.other())
                    }
                    Input::Accept => self.open_menu_icon(icon),
                    Input::Back => self.pop(),
                    _ => {}
                }
            } else {
                match input {
                    Input::Back => {
                        if layer.page == Page::Details {
                            self.action_focused = false;
                            self.chart_day = None;
                            self.header = None;
                        }
                        self.pop();
                    }
                    Input::Left | Input::Right if layer.page == Page::Mouse => {
                        if let Some(choice) = self.choices().get(layer.focus)
                            && matches!(choice.2, Action::MouseSpeed | Action::ScrollSpeed)
                        {
                            self.mouse_setting(
                                &choice.2,
                                if matches!(input, Input::Left) { -1 } else { 1 },
                            );
                        }
                    }
                    Input::Right if layer.page == Page::Menu => {
                        self.layers.last_mut().unwrap().menu_icon = Some(MenuIcon::Exit);
                    }
                    Input::Down
                        if layer.page == Page::Details
                            && layer.focus + 1 == self.choices().len() =>
                    {
                        self.layers.last_mut().unwrap().chart_day = Some(6);
                    }
                    Input::Up | Input::Down => {
                        let len = if self.pc.searching() {
                            1
                        } else {
                            self.choices().len()
                        };
                        if let Some(layer) = self.layers.last_mut().filter(|_| len != 0) {
                            layer.focus = if matches!(input, Input::Up) {
                                (layer.focus + len - 1) % len
                            } else {
                                (layer.focus + 1) % len
                            };
                        }
                    }
                    Input::Accept => self.choose(layer.focus),
                    _ => {}
                }
            }
        } else if let Some(icon) = self.header {
            match input {
                Input::Left | Input::PreviousTab => {
                    self.header = Some(icon.step(-1, self.progress_available()))
                }
                Input::Right | Input::NextTab => {
                    self.header = Some(icon.step(1, self.progress_available()))
                }
                Input::Down => self.header = None,
                Input::Accept => self.open_header(icon),
                _ => return,
            }
        } else if self.chart_day.is_some() {
            Self::chart_input(&mut self.chart_day, input);
        } else {
            match input {
                Input::Back if self.current().is_none() => return,
                Input::Up | Input::Back if self.action_focused => {
                    self.action_focused = false;
                }
                Input::Up => self.header = Some(HeaderIcon::Menu),
                Input::Down => {
                    if !self.action_focused {
                        self.action_focused = true;
                        self.action_selected = usize::from(self.play_blocked());
                    } else if self.current().is_some() {
                        self.chart_day = Some(6);
                        self.stats.on_details();
                    }
                }
                Input::Left | Input::PreviousTab => {
                    if self.action_focused {
                        self.action_selected = usize::from(self.play_blocked());
                    } else {
                        self.move_rail(-1);
                    }
                }
                Input::Right | Input::NextTab => {
                    if self.action_focused {
                        self.action_selected = 1;
                    } else {
                        self.move_rail(1);
                    }
                }
                Input::Accept => {
                    if self.action_focused && self.action_selected == 1 {
                        self.open_secondary_action();
                    } else if self.collection_card_focused() {
                        self.open_collection();
                    } else if self.current().is_some() {
                        self.play();
                    } else {
                        self.toggle_menu();
                    }
                }
                Input::Favorite => self.action(Action::Favorite),
                Input::Details => self.open_secondary_action(),
                Input::Back | Input::Menu => return,
            }
        }
        self.repaint();
    }

    fn open_secondary_action(&mut self) {
        if self.collection_card_focused() {
            self.action(Action::CollectionStores);
        } else {
            self.action(Action::Details);
        }
    }

    pub fn click(&mut self, x: i32, y: i32) {
        if self.handoff.is_some() {
            return;
        }
        let hit = self
            .hits
            .iter()
            .rev()
            .find(|(r, _)| x >= r.left && y >= r.top && x < r.right && y < r.bottom)
            .map(|(_, h)| *h);
        match hit {
            Some(Hit::Chart(day)) => {
                if let Some(layer) = self.layers.last_mut() {
                    layer.chart_day = Some(day);
                } else {
                    if !self.action_focused {
                        self.action_selected = usize::from(self.play_blocked());
                    }
                    self.header = None;
                    self.action_focused = true;
                    self.chart_day = Some(day);
                    self.stats.on_details();
                }
            }
            Some(Hit::ApplyCrop) => self.action(Action::ApplyCrop),
            Some(Hit::ResetCrop) => self.action(Action::ResetCrop),
            Some(Hit::Card(index)) => {
                self.selected = index;
                self.chart_day = None;
                self.collection_focused = false;
                self.header = None;
                self.action_focused = false;
            }
            Some(Hit::CollectionCard) => self.open_collection(),
            Some(Hit::CollectionGame(index)) => {
                if let Some(layer) = self
                    .layers
                    .last_mut()
                    .filter(|layer| matches!(layer.page, Page::Collection(_)))
                {
                    layer.focus = index;
                }
            }
            Some(Hit::CollectionOpen) => self.input(Input::Accept),
            Some(Hit::ClientFilter) => self.open_client_filter(),
            Some(Hit::CollectionStores) => self.action(Action::CollectionStores),
            Some(Hit::Choice(index)) => {
                if let Some(layer) = self.layers.last_mut() {
                    layer.focus = index;
                    layer.settings_sidebar = false;
                    layer.chart_day = None;
                    layer.menu_icon = None;
                }
                self.choose(index);
            }
            Some(Hit::SettingsCategory(category)) => {
                if let Some(layer) = self.layers.last_mut().filter(|l| l.page == Page::Settings) {
                    if layer.settings_category != category {
                        layer.settings_category = category;
                        layer.focus = 0;
                    }
                    layer.settings_sidebar = true;
                }
            }
            Some(Hit::Key(index)) => {
                if let Some(layer) = self.layers.last_mut() {
                    layer.focus = index;
                }
                self.press_key(index);
            }
            Some(Hit::Header(icon)) => self.open_header(icon),
            Some(Hit::MenuIcon(icon)) => self.open_menu_icon(icon),
            Some(Hit::Back) => self.input(Input::Back),
            Some(Hit::Play) => self.action(Action::Play),
            Some(Hit::Details) => self.action(Action::Details),
            None => {}
        }
        self.repaint();
    }

    fn open_header(&mut self, icon: HeaderIcon) {
        self.chart_day = None;
        self.header = Some(icon);
        self.action_focused = false;
        self.hits.clear();
        match icon {
            HeaderIcon::Progress => self.open_progress(),
            HeaderIcon::Menu => self.toggle_menu(),
            HeaderIcon::Audio => self.action(Action::AudioOutputs),
            HeaderIcon::Bluetooth => self.action(Action::Bluetooth),
        }
    }

    fn toggle_menu(&mut self) {
        if self
            .layers
            .last()
            .is_some_and(|layer| layer.page == Page::Menu)
        {
            self.pop();
        } else {
            self.push(Page::Menu);
        }
    }

    fn open_menu_icon(&mut self, icon: MenuIcon) {
        let Some(layer) = self
            .layers
            .last_mut()
            .filter(|layer| layer.page == Page::Menu)
        else {
            return;
        };
        layer.menu_icon = Some(icon);
        self.status.clear();
        self.push(match icon {
            MenuIcon::Exit => Page::Exit,
            MenuIcon::Hibernate => Page::Hibernate,
        });
        self.hits.clear();
    }

    fn play(&mut self) {
        if self.pc.searching() {
            return;
        }
        if self.play_blocked() {
            return;
        }
        if self.launch.is_some() {
            self.open_progress();
            return;
        }
        if self.running.is_some() {
            self.open_game_menu();
            return;
        }
        self.attach_selected();
        if self.running.is_some() {
            self.open_game_menu();
            return;
        }
        let Some(game) = self.current().cloned() else {
            return;
        };
        self.remember_selection();
        self.begin_launch(game);
    }

    fn sync_bluetooth(&mut self) {
        let searching = match self.layers.last().map(|layer| layer.page) {
            Some(Page::Bluetooth | Page::DisconnectBluetooth) => false,
            Some(Page::Discover) => true,
            _ => {
                self.bluetooth = None;
                return;
            }
        };
        if self
            .bluetooth
            .as_ref()
            .is_none_or(|bt| bt.searching != searching)
        {
            self.bluetooth = Some(bluetooth::Session::open(searching));
            self.layers.last_mut().unwrap().focus = 0;
            self.hits.clear();
        }
    }

    fn tick_bluetooth(&mut self) {
        self.sync_bluetooth();
        let Some(bt) = self.bluetooth.as_mut() else {
            return;
        };
        let Some(layer) = self
            .layers
            .iter_mut()
            .rev()
            .find(|layer| matches!(layer.page, Page::Bluetooth | Page::Discover))
        else {
            return;
        };
        let old_len = bt.devices.len();
        let selected = layer
            .focus
            .checked_sub(1)
            .and_then(|i| bt.devices.get(i))
            .map(|d| d.id.clone());
        match bt.poll() {
            bluetooth::Change::None => return,
            bluetooth::Change::Paired => {
                self.pop();
                self.status.set("Dispositivo vinculado.");
                self.repaint();
                return;
            }
            bluetooth::Change::Message(message) => self.status.set(message),
            bluetooth::Change::Refresh => {}
        }
        // Discovery can reorder rows while the controller is navigating.
        if let Some(id) = selected {
            layer.focus = bt
                .devices
                .iter()
                .position(|d| d.id == id)
                .map_or(0, |i| i + 1);
        } else if layer.focus > old_len {
            layer.focus = bt.devices.len() + (layer.focus - old_len);
        }
        self.hits.clear();
        self.repaint();
    }

    fn change_connection(&mut self, id: &str, connect: bool) {
        self.status.clear();
        let device = self
            .bluetooth
            .as_ref()
            .filter(|s| !s.searching)
            .and_then(|s| s.devices.iter().find(|d| d.id == id));
        if let Some(device) = device {
            if let Err(error) = self.links.start(device, connect) {
                self.status.set(error);
            }
        } else {
            self.status.set("El dispositivo ya no está disponible.");
        }
    }

    fn output_label(&self) -> &str {
        let Some(outputs) = self.outputs.as_deref() else {
            return "Audio no disponible";
        };
        if outputs.is_empty() {
            return "Sin salidas conectadas";
        }
        outputs
            .iter()
            .find(|output| output.current)
            .map_or("Sin salida predeterminada", |output| &output.name)
    }

    fn refresh_audio(&mut self) {
        self.next_audio_refresh = Instant::now() + Duration::from_secs(2);
        let updated = audio::outputs().ok();
        if self.outputs == updated {
            return;
        }
        if let Some(layer) = self
            .layers
            .last_mut()
            .filter(|layer| layer.page == Page::AudioOutputs)
        {
            let previous = self.outputs.as_deref().unwrap_or_default();
            let next = updated.as_deref().unwrap_or_default();
            // Keep focus on the same endpoint or footer action after a hotplug.
            layer.focus = if let Some(old) = previous.get(layer.focus) {
                next.iter()
                    .position(|output| output.id == old.id)
                    .or_else(|| next.iter().position(|output| output.current))
                    .unwrap_or(0)
            } else {
                next.len() + (layer.focus - previous.len())
            };
            self.hits.clear();
        }
        self.outputs = updated;
        self.repaint();
    }

    fn push(&mut self, page: Page) {
        let focus = if page == Page::AudioOutputs {
            self.refresh_audio();
            self.outputs
                .as_deref()
                .unwrap_or_default()
                .iter()
                .position(|output| output.current)
                .unwrap_or(0)
        } else {
            0
        };
        self.layers.push(Layer {
            chart_day: None,
            page,
            focus,
            menu_icon: None,
            settings_category: SettingsCategory::default(),
            settings_sidebar: false,
        });
        self.sync_bluetooth();
    }

    fn pop(&mut self) {
        if self.editing_player() {
            self.status.clear();
        }
        self.layers.pop();
        self.sync_bluetooth();
    }

    fn choose(&mut self, index: usize) {
        if let Some(Choice(_, _, action)) = self.choices().into_iter().nth(index) {
            self.action(action);
        }
    }

    fn flag(&mut self, key: &str, value: bool) {
        if let Err(error) = self.db.set(key, if value { "1" } else { "0" }) {
            self.status.set(error);
        }
    }

    fn action(&mut self, action: Action) {
        match action {
            Action::SearchPc => self.push(Page::SearchPc),
            Action::SearchStore(store) => self.start_pc_search(store),
            Action::StopSearch => self.stop_pc_search(),
            Action::ShowResults(filter) => {
                self.hits.clear();
                self.status.clear();
                self.push(Page::Collection(filter));
            }
            Action::ReturnHome => {
                self.layers.clear();
                self.hits.clear();
                self.collection_focused = false;
                self.query.clear();
                self.refresh_filter(None);
            }
            Action::Noop => {}
            Action::Permissions => self.permissions(true),
            Action::RefreshPermissions => self.permissions(false),
            Action::PermissionEntry(i) => self.permission_entry(i),
            Action::ChangePermission => self.change_permission(),
            Action::PreviousApproval => {
                self.status.clear();
                self.push(Page::PreviousApproval);
            }
            Action::LinkApproval => self.bind_approval(true),
            Action::UnlinkApproval => self.bind_approval(false),
            Action::LaunchSteps => self.push(Page::LaunchSteps),
            Action::ViewClient => self.view_client(),
            Action::StopLaunch => self.push(Page::StopLaunch),
            Action::ConfirmStopLaunch => self.stop_launch(),
            Action::Update(Control::Cancel) => self.push(Page::CancelUpdate),
            Action::Update(control) => self.update_control(control),
            Action::ConfirmUpdate => {
                self.pop();
                self.update_control(Control::Cancel);
            }
            Action::RetryLaunch => self.retry_launch(),
            Action::Back => self.pop(),
            Action::ManageGames => self.push(Page::ManageGames),
            Action::Settings => self.push(Page::Settings),
            Action::PromptStyle => {
                self.prompts.cycle();
                if let Err(error) = self.db.set("input_prompts", self.prompts.preference()) {
                    self.status.set(error);
                }
            }
            Action::Bluetooth => {
                self.status.clear();
                self.push(Page::Bluetooth);
            }
            Action::Discover => {
                if self.links.busy() {
                    self.status
                        .set("Espera a que termine la operación Bluetooth.");
                    return;
                }
                self.status.clear();
                if self
                    .layers
                    .last()
                    .is_some_and(|layer| layer.page == Page::Discover)
                {
                    if self.bluetooth.as_ref().is_some_and(|bt| bt.pairing) {
                        return;
                    }
                    self.bluetooth = None;
                    self.sync_bluetooth();
                } else {
                    self.push(Page::Discover);
                }
            }
            Action::StopDiscovery => {
                if let Some(bt) = self.bluetooth.as_mut() {
                    bt.stop();
                }
            }
            Action::PairDevice(id) => {
                self.status.clear();
                if let Some(bt) = self.bluetooth.as_mut()
                    && bt.pair(&id).is_err()
                {
                    self.status.set(
                        "No se pudo vincular. Activa el modo de vinculación y vuelve a buscar.",
                    );
                }
            }
            Action::ConnectDevice(id) => self.change_connection(&id, true),
            Action::ConfirmDisconnect(id) => {
                if self.links.busy() {
                    self.status
                        .set("Espera a que termine la operación Bluetooth.");
                } else if let Some(bt) = &mut self.bluetooth
                    && let Some(device) = bt.devices.iter().find(|d| d.id == id && d.connected)
                {
                    self.status.clear();
                    bt.confirm_disconnect = Some(device.clone());
                    self.push(Page::DisconnectBluetooth);
                }
            }
            Action::DisconnectDevice(id) => {
                self.pop();
                self.change_connection(&id, false);
            }
            Action::AudioOutputs => {
                self.status.clear();
                self.push(Page::AudioOutputs);
            }
            Action::SelectOutput(id) => {
                let result = audio::select(&id);
                self.refresh_audio();
                match result {
                    Err(error) => self.status.set(error),
                    Ok(())
                        if self
                            .outputs
                            .iter()
                            .flatten()
                            .any(|output| output.current && output.id == id) =>
                    {
                        self.status.set("Salida de audio seleccionada.");
                    }
                    Ok(()) => self
                        .status
                        .set("Windows aún no confirmó la salida de audio."),
                }
            }
            Action::SoundSettings => {
                if os::launch("ms-settings:sound", "", "").is_err() {
                    self.status.set("No se pudo abrir Sonido de Windows.");
                }
            }
            Action::Display => {
                self.displays = os::monitors();
                self.push(Page::Display);
            }
            Action::Screen(id) => {
                self.chosen_screen = id;
                if let Err(error) = self.db.set("screen", &self.chosen_screen) {
                    self.status.set(error);
                }
                self.place_window();
                self.pop();
            }
            Action::Fullscreen => {
                self.fullscreen = !self.fullscreen;
                self.flag("windowed", !self.fullscreen);
                self.place_window();
            }
            Action::Tv => {
                self.tv = !self.tv;
                self.flag("tv", self.tv);
            }
            Action::ResumeSelection => {
                self.resume_selection = !self.resume_selection;
                self.flag("resume", self.resume_selection);
                self.remember_selection();
            }
            Action::Startup => match os::set_autostart(!self.startup) {
                Ok(()) => self.startup = !self.startup,
                Err(error) => self.status.set(format!(
                    "No se pudo actualizar el inicio con Windows: {error}"
                )),
            },
            Action::ControllerStartup => match os::set_controller_enabled(!self.controller_startup)
            {
                Ok(()) => self.controller_startup = !self.controller_startup,
                Err(error) => self.status.set(format!(
                    "No se pudo actualizar el activador del mando. {error}"
                )),
            },
            Action::MouseSettings => self.push(Page::Mouse),
            Action::MouseEnabled
            | Action::MouseSpeed
            | Action::ScrollSpeed
            | Action::MouseVibration
            | Action::MouseInGame => self.mouse_setting(&action, 0),
            Action::Shortcut => self.push(Page::Shortcut),
            Action::GameBarSettings => {
                if let Err(error) = os::launch("ms-settings:gaming-gamebar", "", "") {
                    self.status.set(format!(
                        "No se pudo abrir la configuración de Game Bar: {error}"
                    ));
                }
            }
            Action::Chord(index) => {
                self.shortcut = index;
                if let Err(error) = self.db.set("shortcut", &index.to_string()) {
                    self.status.set(error);
                }
                self.pop();
            }
            Action::Import => {
                if self.layers.last().is_some_and(|l| l.page == Page::SearchPc) {
                    self.pop();
                }
                if self.discovered.is_empty() {
                    self.scan(false);
                } else {
                    self.open_install_review();
                }
            }
            Action::ImportSelection => self.import_selection(),
            Action::SkipDiscovered => {
                self.discovered.clear();
                self.pop();
            }
            Action::ToggleDiscovered(index) => {
                if let Some((_, checked)) = self.discovered.get_mut(index) {
                    *checked = !*checked;
                }
            }
            Action::CollectionStores => {
                self.status.clear();
                self.push(Page::CollectionStores);
            }
            Action::FilterCollection(filter) => self.filter_collection(filter),
            Action::PrepareInstall(store) => self.prepare_install(store),
            Action::BeginInstall(store) => self.begin_install(store),
            Action::InstallCommand(request) => {
                if let Some(task) = &mut self.installation {
                    task.send(request);
                    self.hits.clear();
                    if let Some(layer) = self.layers.last_mut() {
                        layer.focus = 0;
                    }
                }
            }
            Action::ShowInstaller => self.show_installer(),
            Action::StopInstall => self.push(Page::StopInstall),
            Action::ConfirmStopInstall => self.end_install(None),
            Action::OpenStore(store) => {
                if self.installing_from(store) {
                    self.show_installer();
                    return;
                }
                if self.pc.playing != Some(store) {
                    self.pc.clients.acquire(store);
                    self.pc.browsing = Some(store);
                }
                if let Err(error) = store.open() {
                    if self.pc.browsing == Some(store) {
                        self.pc.browsing = None;
                        self.pc.clients.release(store, 10, &self.games);
                    }
                    self.status.set(error);
                } else {
                    if self
                        .layers
                        .last()
                        .is_some_and(|l| l.page == Page::ChooseClient)
                    {
                        self.pop();
                        self.hits.clear();
                    }
                    self.status.clear();
                }
            }
            Action::Search => {
                self.typing = Some(Typing {
                    field: Field::Search,
                    text: self.query.clone(),
                    upper: false,
                    extra: false,
                });
                self.status.clear();
                self.push(Page::Keyboard);
                if let Some(layer) = self.layers.last_mut() {
                    layer.focus = 10;
                }
            }
            Action::ClearSearch => {
                let id = self.current().map(|game| game.id);
                self.query.clear();
                self.refresh_filter(id);
                if self.layers.len() == 1 && self.layers[0].page == Page::Menu {
                    self.pop();
                }
            }
            Action::ScanFolder => self.start_browse(Field::Scan),
            Action::Scanned(path) => {
                self.draft = Game::default();
                self.draft.name = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                self.draft.launch = path.to_string_lossy().into_owned();
                self.push(Page::Form);
            }
            Action::Duplicates => self.show_duplicates(None),
            Action::ReviewPair(first, second) => self.review_pair(first, second),
            Action::Merge(cover_from) => self.merge_games(cover_from),
            Action::EditCrop => {
                let path = self.draft.cover_path().to_owned();
                if Path::new(&path).is_file() {
                    self.preview_cover(path);
                } else {
                    self.preview_online_cover(false);
                }
            }
            Action::SearchCover => self.preview_online_cover(true),
            Action::ResetCrop => {
                if let Some((_, crop)) = &mut self.cover_preview {
                    *crop = Crop::default();
                }
            }
            Action::ApplyCrop => {
                if let Some((path, crop)) = self.cover_preview.clone() {
                    if self.covers.get(&path).is_some() {
                        self.draft.cover = path;
                        self.draft.crop = crop;
                        self.pop();
                        if self
                            .layers
                            .last()
                            .is_some_and(|layer| layer.page == Page::Field(Field::Cover))
                        {
                            self.pop();
                        }
                        self.status
                            .set("Carátula lista. Guarda el juego para aplicar el cambio.");
                    } else {
                        self.status.set("La imagen todavía no se puede aplicar.");
                    }
                }
            }
            Action::Exit => {
                unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) };
            }
            Action::Hibernate => self.start_hibernation(),
            Action::Add => {
                self.draft = Game::default();
                self.push(Page::Form);
                self.start_browse(Field::Launch);
            }
            Action::Details => {
                if self.current().is_some() {
                    self.stats.on_details();
                    self.push(Page::Details);
                }
            }
            Action::HiddenGames => {
                self.status.clear();
                self.push(Page::HiddenGames);
            }
            Action::SetHidden(id, hidden) => self.set_hidden(id, hidden),
            Action::Edit => {
                if let Some(game) = self.current().cloned() {
                    self.draft = game;
                    self.push(Page::Form);
                }
            }
            Action::Save => self.save_game(),
            Action::Field(field) => self.push(Page::Field(field)),
            Action::Browse(field) => self.start_browse(field),
            Action::OpenPath(path) => self.read_browser(path),
            Action::Pick(path) => self.pick(path),
            Action::PickDirectory => {
                if let Some(path) = self.browser.as_ref().and_then(|b| b.dir.clone()) {
                    self.pick(path);
                }
            }
            Action::Type(field) => {
                if field == Field::Player {
                    self.status.clear();
                }
                self.typing = Some(Typing {
                    field,
                    text: self.field(field).to_string(),
                    upper: false,
                    extra: false,
                });
                self.push(Page::Keyboard);
                if field == Field::Player {
                    self.layers.last_mut().unwrap().focus = 10;
                }
            }
            Action::Clear(field) => {
                self.set_field(field, String::new());
                self.pop();
            }
            Action::Compatibility => self.push(Page::Status),
            Action::Status(value) => {
                let tracked = self.draft.note.split(',').any(|label| label == "tracked");
                self.draft.note = [value, if tracked { "tracked" } else { "" }]
                    .into_iter()
                    .filter(|label| !label.is_empty())
                    .collect::<Vec<_>>()
                    .join(",");
            }
            Action::VerifyTime => {
                let mut labels: Vec<_> = self
                    .draft
                    .note
                    .split(',')
                    .filter(|label| !label.is_empty())
                    .collect();
                if labels.contains(&"tracked") {
                    labels.retain(|&label| label != "tracked");
                } else {
                    labels.push("tracked");
                }
                self.draft.note = labels.join(",");
            }
            Action::ResumeGame => self.schedule_handoff(Handoff::Resume),
            Action::ResumeWithSteamShortcut => {
                self.schedule_handoff(Handoff::ResumeWithSteamShortcut)
            }
            Action::ToggleGameFullscreen => self.schedule_handoff(Handoff::ToggleGameFullscreen),
            Action::CloseGame => {
                if self
                    .running
                    .as_ref()
                    .is_some_and(|running| running.is_open() && !running.is_closing())
                {
                    self.push(Page::ConfirmClose);
                }
            }
            Action::ConfirmClose => {
                self.pop();
                self.schedule_handoff(Handoff::Close);
            }
            Action::StopTracking => {
                let result = self
                    .running
                    .as_mut()
                    .map(|running| running.stop_recording(&self.db));
                self.status.set(match result {
                    Some(Err(error)) => format!("No se pudo guardar la sesión: {error}"),
                    _ => "Registro de la sesión detenido.".into(),
                });
            }
            Action::Play => self.play(),
            Action::Favorite => {
                if let Some(game) = self.current() {
                    let id = game.id;
                    match self.db.favorite(id) {
                        Ok(()) => {
                            self.reload(Some(id));
                        }
                        Err(error) => self.status.set(error),
                    }
                }
            }
        }
    }

    fn set_hidden(&mut self, id: i64, hidden: bool) {
        if hidden && self.in_progress(id) {
            self.status.set("Espera a que termine el juego.");
            return;
        }
        let selected = self.current().map(|game| game.id);
        let Some(game) = self.games.iter_mut().find(|game| game.id == id) else {
            return;
        };
        if let Err(error) = self.db.set_hidden(id, hidden) {
            self.status
                .set(format!("No se pudo cambiar la visibilidad: {error}"));
            return;
        }
        game.hidden = hidden;
        self.rebuild_collection();
        let restoring_first = !hidden && self.filtered.is_empty();
        self.refresh_filter(selected);
        if restoring_first && !self.filtered.is_empty() {
            self.collection_focused = false;
        }
        if hidden {
            self.layers.clear();
            self.remember_selection();
            self.status
                .set("Juego oculto. Recupéralo en Administrar juegos → Juegos ocultos.");
        } else {
            let remaining = self.games.iter().filter(|game| game.hidden).count();
            if let Some(layer) = self.layers.last_mut() {
                layer.focus = layer.focus.min(remaining.saturating_sub(1));
            }
            self.status.set("El juego volvió a la biblioteca.");
        }
    }

    fn start_hibernation(&mut self) {
        if self.hibernating.is_some() {
            return;
        }
        self.checkpoint();
        self.pop();
        self.status.set("Solicitando hibernación a Windows…");
        let (send, receive) = mpsc::channel();
        self.hibernating = Some(receive);
        let hwnd = self.hwnd as isize;
        thread::spawn(move || {
            if send.send(os::hibernate()).is_ok() {
                unsafe { PostMessageW(hwnd as _, HIBERNATE_DONE, 0, 0) };
            }
        });
    }

    pub fn hibernate_done(&mut self) {
        let Some(receive) = self.hibernating.take() else {
            return;
        };
        self.status.set(match receive.try_recv() {
            Ok(Ok(())) => String::new(),
            Ok(Err(error)) => error,
            Err(_) => "No se pudo completar la solicitud de hibernación.".into(),
        });
        self.repaint();
    }

    fn scan_directory(&mut self, path: PathBuf) {
        if !path.is_absolute() {
            self.status
                .set("Elige una carpeta o escribe su ruta completa.");
            return;
        }
        let hwnd = self.hwnd as isize;
        let (tx, rx) = mpsc::channel();
        self.scan_job = Some(rx);
        self.scan_result = None;
        self.status.clear();
        self.push(Page::ScanResults);
        thread::spawn(move || {
            if tx.send(library::scan(&path)).is_ok() {
                unsafe { PostMessageW(hwnd as _, SCAN_DONE, 0, 0) };
            }
        });
    }

    pub fn scan_done(&mut self) {
        let Some(result) = self.scan_job.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return;
        };
        self.scan_job = None;
        if !self
            .layers
            .iter()
            .any(|layer| layer.page == Page::ScanResults)
        {
            return;
        }
        match result {
            Ok(scan) => {
                if scan.candidates.is_empty() {
                    self.status
                        .set("No se encontraron ejecutables ni accesos directos.");
                }
                self.scan_result = Some(scan);
            }
            Err(error) => self.status.set(error),
        }
        self.repaint();
    }

    fn show_duplicates(&mut self, only: Option<i64>) {
        self.duplicate_pairs.clear();
        for (index, first) in self.games.iter().enumerate() {
            for second in &self.games[index + 1..] {
                if only.is_some_and(|id| id != first.id && id != second.id) {
                    continue;
                }
                if library::duplicates(first, second) {
                    self.duplicate_pairs.push((first.id, second.id));
                }
            }
        }
        if !self.duplicate_pairs.is_empty() {
            self.push(Page::Duplicates);
        } else if only.is_none() {
            self.status
                .set("No se encontraron entradas que parezcan duplicadas.");
        }
    }

    fn review_pair(&mut self, first: i64, second: i64) {
        let Some(a) = self.games.iter().find(|game| game.id == first) else {
            return;
        };
        let Some(b) = self.games.iter().find(|game| game.id == second) else {
            return;
        };
        if !library::duplicates(a, b) {
            return;
        }
        self.merge_pair = Some(if a.source.is_local() && !b.source.is_local() {
            (second, first)
        } else {
            (first, second)
        });
        self.push(Page::Merge);
    }

    fn merge_games(&mut self, cover_from: i64) {
        let Some((keep, remove)) = self.merge_pair else {
            return;
        };
        if self.in_progress(keep) || self.in_progress(remove) {
            self.status
                .set("Cierra la partida antes de unir estas entradas.");
            return;
        }
        match self.db.merge(keep, remove, cover_from) {
            Ok(()) => {
                self.merge_pair = None;
                self.layers.clear();
                self.reload(Some(keep));
                self.remember_selection();
                self.status
                    .set("Entradas unidas. Se conservaron las partidas y los favoritos.");
            }
            Err(error) => self.status.set(error),
        }
    }

    fn preview_cover(&mut self, path: String) {
        if path.trim().is_empty() || !Path::new(&path).is_file() {
            self.status
                .set("Selecciona una imagen que exista en el PC.");
            return;
        }
        let crop = if path == self.draft.cover_path() {
            self.draft.crop
        } else {
            Crop::default()
        };
        self.covers.retry_missing();
        self.online_preview = None;
        self.cover_preview = Some((path, crop));
        self.status.clear();
        self.push(Page::CoverPreview);
    }

    fn preview_online_cover(&mut self, retry: bool) {
        let Some(lookup) = Lookup::for_game(&self.draft) else {
            self.status
                .set("Escribe el nombre del juego antes de buscar su carátula.");
            return;
        };
        let Some(path) = self.covers.online_path(&lookup) else {
            return;
        };
        let crop = if path == self.draft.cover {
            self.draft.crop
        } else {
            Crop::default()
        };
        self.covers.get_online(&lookup, retry);
        self.online_preview = Some(lookup);
        self.cover_preview = Some((path, crop));
        self.status.clear();
        self.push(Page::CoverPreview);
    }

    fn adjust_cover(&mut self, input: Input) {
        let Some((_, crop)) = &mut self.cover_preview else {
            return;
        };
        match input {
            Input::Left => crop.x = (crop.x - 10).max(-100),
            Input::Right => crop.x = (crop.x + 10).min(100),
            Input::Up => crop.y = (crop.y - 10).max(-100),
            Input::Down => crop.y = (crop.y + 10).min(100),
            Input::PreviousTab => crop.zoom = (crop.zoom - 10).max(100),
            Input::NextTab => crop.zoom = (crop.zoom + 10).min(300),
            Input::Accept => self.action(Action::ApplyCrop),
            Input::Details => self.action(Action::ResetCrop),
            Input::Back => self.pop(),
            _ => {}
        }
    }

    fn save_game(&mut self) {
        let g = &self.draft;
        let is_new = g.id == 0;
        if g.name.trim().is_empty() {
            self.status.set("Escribe el nombre del juego.");
            return;
        }
        if g.source.is_local()
            && (!Path::new(&g.launch).is_file()
                || !has_extension(Path::new(&g.launch), &["exe", "lnk"]))
        {
            self.status
                .set("Selecciona un ejecutable .exe o un acceso directo .lnk.");
            return;
        }
        if !g.cover.is_empty() && !Path::new(&g.cover).is_file() {
            self.status
                .set("La imagen elegida no existe. Busca otra carátula o limpia el campo.");
            return;
        }
        if !g.process.is_empty()
            && (!Path::new(&g.process).is_file() || !has_extension(Path::new(&g.process), &["exe"]))
        {
            self.status
                .set("El proceso para registrar el juego debe ser un ejecutable .exe.");
            return;
        }
        if !g.folder.is_empty() && g.source.is_local() && !Path::new(&g.folder).is_dir() {
            self.status.set("La carpeta de inicio elegida no existe.");
            return;
        }
        match self.db.save(g) {
            Ok(id) => {
                self.covers.retry_missing();
                self.layers.clear();
                if is_new {
                    self.query.clear();
                }
                self.reload(Some(id));
                self.remember_selection();
                self.status.set("Juego guardado en la biblioteca.");
                if is_new {
                    self.show_duplicates(Some(id));
                }
            }
            Err(error) => self.status.set(format!("No se pudo guardar: {error}")),
        }
    }

    fn start_browse(&mut self, field: Field) {
        let current = self.field(field);
        let path = Path::new(current);
        let dir = if matches!(field, Field::Folder | Field::Scan) && path.is_dir() {
            Some(path.to_path_buf())
        } else {
            path.parent().filter(|p| p.is_dir()).map(Path::to_path_buf)
        };
        self.browser = Some(Browser {
            field,
            dir: None,
            entries: Vec::new(),
        });
        self.push(Page::Browser);
        self.read_browser(dir);
    }

    fn read_browser(&mut self, dir: Option<PathBuf>) {
        let Some(browser) = self.browser.as_mut() else {
            return;
        };
        let mut entries = Vec::new();
        if let Some(path) = &dir {
            match fs::read_dir(path) {
                Ok(items) => {
                    for item in items.flatten() {
                        let file = item.path();
                        let Ok(kind) = item.file_type() else { continue };
                        let is_dir = kind.is_dir() || (kind.is_symlink() && file.is_dir());
                        let allowed = match browser.field {
                            Field::Launch => has_extension(&file, &["exe", "lnk"]),
                            Field::Process => has_extension(&file, &["exe"]),
                            Field::Cover | Field::Background => {
                                has_extension(&file, &["png", "jpg", "jpeg", "bmp", "webp"])
                            }
                            _ => false,
                        };
                        if is_dir || allowed {
                            entries.push((file, is_dir));
                        }
                        if entries.len() >= 4000 {
                            break;
                        }
                    }
                }
                Err(error) => {
                    self.status
                        .set(format!("No se pudo leer la carpeta: {error}"));
                    return;
                }
            }
            entries.sort_by_cached_key(|(file, is_dir)| {
                (
                    !*is_dir,
                    file.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase(),
                )
            });
        }
        browser.dir = dir;
        browser.entries = entries;
        if let Some(layer) = self.layers.last_mut() {
            layer.focus = 0;
        }
    }

    fn pick(&mut self, path: PathBuf) {
        let Some(browser) = &self.browser else {
            return;
        };
        let field = browser.field;
        if field == Field::Scan {
            self.pop();
            self.scan_directory(path);
            return;
        }
        if field == Field::Cover {
            self.pop();
            self.preview_cover(path.to_string_lossy().into_owned());
            return;
        }
        self.set_field(field, path.to_string_lossy().into_owned());
        if field == Field::Launch && self.draft.name.is_empty() {
            self.draft.name = path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
        }
        self.pop();
        if self
            .layers
            .last()
            .is_some_and(|l| l.page == Page::Field(field))
        {
            self.pop();
        }
    }

    pub fn heading(&self, page: Page) -> (&str, String) {
        match page {
            Page::Menu => ("Menú", String::new()),
            Page::ManageGames => ("Administrar juegos", String::new()),
            Page::SearchPc=>("Buscar juegos en PC","Se abrirán en orden. Los instalados irán a Juegos y el resto a Biblioteca.".into()),
            Page::SearchProgress=>("Buscar juegos en PC",self.pc.info()),
            Page::AudioOutputs => ("Salida de audio", format!("Windows · {}", self.output_label())),
            Page::DisconnectBluetooth => ("¿Desconectar dispositivo?", self.bluetooth.as_ref()
                .and_then(|s| s.confirm_disconnect.as_ref())
                .map_or_else(String::new, |d| format!("{} · Seguirá vinculado.", d.name))),
            Page::Bluetooth | Page::Discover => (
                if page == Page::Bluetooth { "Bluetooth" } else { "Buscar nuevos" },
                self.bluetooth.as_ref().map_or("", bluetooth::Session::context).to_owned()
            ),
            Page::ReviewInstalled => (
                "Juegos nuevos instalados",
                "¿Quieres agregarlos a la biblioteca? Puedes marcar o desmarcar cada juego.".into(),
            ),
            Page::Collection(_) => ("Biblioteca", String::new()),
            Page::FilterClients => ("Filtrar por cliente","Elige qué juegos quieres ver en Biblioteca.".into()),
            Page::ChooseClient => ("¿Dónde quieres instalarlo?",self.client_title()),
            Page::ConfirmInstall(store)=>("¿Instalar este juego?",format!("{} · {}",self.client_title(),store.name())),
            Page::Installation=>(self.installation.as_ref().map_or("Instalación",|t|t.game.name.as_str()),self.installation.as_ref().map(|task|format!("{} · {}",task.store.name(),task.state.text)).unwrap_or_default()),
            Page::StopInstall=>("¿Dejar de seguir la instalación?","El cliente puede seguir descargando el juego. Esta opción solo detiene el seguimiento.".into()),
            Page::CollectionStores => ("Tiendas", "Elige un cliente para consultar toda tu colección.".into()),
            Page::Settings => ("Configuración", String::new()),
            Page::Mouse => ("Mando", "Con Playbox minimizado, mantén Select + Start 2 s. Ajusta la velocidad con ← y →.".into()),
            Page::Display => (
                "Elegir pantalla",
                "Usa el escritorio extendido para elegir pantallas independientes.".into(),
            ),
            Page::Shortcut => (
                "Botón Guía y atajo",
                "Pulsa Guía o mantén la combinación elegida para volver a Playbox.".into(),
            ),
            Page::Details => (
                self.current().map(|g| g.name.as_str()).unwrap_or("Juego"),
                String::new(),
            ),
            Page::Permissions|Page::PermissionEntry|Page::PreviousApproval=>self.permission_heading(page),
            Page::HiddenGames => (
                "Juegos ocultos",
                if self.games.iter().any(|game| game.hidden) {
                    "Elige un juego para volver a mostrarlo en la biblioteca.".into()
                } else {
                    "Aquí aparecerán los juegos que ocultes.".into()
                },
            ),
            Page::Form => (
                if self.draft.id == 0 {
                    "Agregar juego"
                } else {
                    "Editar juego"
                },
                String::new(),
            ),
            Page::Field(field) => (field.label(), self.field(field).to_owned()),
            Page::CoverPreview => ("Vista previa de la carátula", String::new()),
            Page::ScanResults => ("Juegos encontrados", self.scan_result.as_ref().map(|scan| {
                if scan.limited { "Búsqueda parcial. Elige una carpeta más específica para ver otros resultados.".into() }
                else { format!("{} ejecutables y accesos directos", scan.candidates.len()) }
            }).unwrap_or_else(|| "Buscando en la carpeta y sus subcarpetas…".into())),
            Page::Duplicates => ("Posibles duplicados", "Elige dos entradas que correspondan al mismo juego.".into()),
            Page::Merge => (
                "Unir entradas",
                self.merge_pair.and_then(|(id, _)| self.games.iter().find(|game| game.id == id))
                    .map(|game| format!("Acceso que se conservará · {}", game_location(game)))
                    .unwrap_or_default(),
            ),
            Page::Browser => {
                let title = self
                    .browser
                    .as_ref()
                    .map(|b| b.field.label())
                    .unwrap_or("Archivos");
                let path = self
                    .browser
                    .as_ref()
                    .and_then(|b| b.dir.as_ref())
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "Carpetas y unidades".into());
                (title, path)
            }
            Page::Keyboard => (
                self.typing
                    .as_ref()
                    .map(|t| t.field.label())
                    .unwrap_or("Editar texto"),
                String::new(),
            ),
            Page::Status => (
                "Compatibilidad",
                "Registra cómo funciona el juego en este PC.".into(),
            ),
            Page::Exit => ("¿Cerrar Playbox?", String::new()),
            Page::Hibernate => (
                "¿Hibernar el PC?",
                "Windows guardará la sesión para reanudarla al encender el equipo.".into(),
            ),
            Page::Playing => (
                self.running
                    .as_ref()
                    .map(|running| running.name.as_str())
                    .unwrap_or("Partida en curso"),
                self.running
                    .as_ref()
                    .map(|running| running.state().to_owned())
                    .unwrap_or_default(),
            ),
            Page::Launch | Page::LaunchSteps => ("Lanzamiento", String::new()),
            Page::StopLaunch => (
                "¿Dejar de esperar?",
                if self.launch.as_ref().is_some_and(|l| l.store.is_some()) {
                    "El cliente puede seguir descargando e iniciar el juego por su cuenta."
                } else {
                    "El juego podría abrirse después."
                }.into(),
            ),
            Page::CancelUpdate => (
                "¿Cancelar actualización?",
                self.launch.as_ref().map(|l|format!("{} · Podrías perder el progreso descargado.",l.game.name)).unwrap_or_default(),
            ),
            Page::ConfirmClose => (
                "¿Cerrar el juego?",
                self.running
                    .as_ref()
                    .map(|running| running.name.clone())
                    .unwrap_or_default(),
            ),
        }
    }

    pub fn choices(&self) -> Vec<Choice> {
        let Some(layer) = self.layers.last() else {
            return Vec::new();
        };
        self.layer_choices(layer)
    }

    pub(crate) fn layer_choices(&self, layer: &Layer) -> Vec<Choice> {
        let plain = |title: &str, action| Choice::new(title, "", action);
        let toggle = |title: &str, value: bool, action| {
            Choice::new(
                title,
                if value { "Activado" } else { "Desactivado" },
                action,
            )
        };
        match layer.page {
            Page::Menu => {
                let mut items = vec![plain("Configuración", Action::Settings)];
                if self.layers.len() == 1 {
                    items.push(plain("Buscar en la biblioteca", Action::Search));
                    if !self.query.is_empty() {
                        items.push(plain("Limpiar filtro", Action::ClearSearch));
                    }
                    items.push(plain("Administrar juegos", Action::ManageGames));
                }
                items
            }
            Page::ManageGames => vec![
                Choice::new(
                    "Buscar juegos en PC",
                    "Todos los clientes o uno",
                    Action::SearchPc,
                ),
                Choice::new(
                    "Buscar por carpeta",
                    "Escanear una ubicación",
                    Action::ScanFolder,
                ),
                Choice::new("Agregar juego", "Elegir un ejecutable", Action::Add),
                plain("Unir duplicados", Action::Duplicates),
                plain("Juegos ocultos", Action::HiddenGames),
            ],
            Page::SearchPc => {
                let mut rows = vec![plain("Todos los clientes", Action::SearchStore(None))];
                rows.extend(Store::ALL.into_iter().map(|s| {
                    Choice::new(s.name(), "Solo este cliente", Action::SearchStore(Some(s)))
                }));
                rows.push(plain(
                    "Solo instalados · Sin abrir clientes",
                    Action::Import,
                ));
                rows
            }
            Page::SearchProgress => self.pc.choices(),
            Page::DisconnectBluetooth => {
                let mut rows = vec![plain("Cancelar", Action::Back)];
                if let Some(device) = self
                    .bluetooth
                    .as_ref()
                    .and_then(|s| s.confirm_disconnect.as_ref())
                {
                    rows.push(plain(
                        "Desconectar",
                        Action::DisconnectDevice(device.id.clone()),
                    ));
                }
                rows
            }
            Page::Bluetooth | Page::Discover => {
                let mut rows = Vec::new();
                if let Some(bt) = &self.bluetooth {
                    rows.push(if !bt.searching {
                        plain("Buscar nuevos", Action::Discover)
                    } else if bt.scanning() {
                        plain("Detener búsqueda", Action::StopDiscovery)
                    } else {
                        plain("Volver a buscar", Action::Discover)
                    });
                    for (i, device) in bt.devices.iter().enumerate() {
                        rows.push(if bt.searching {
                            Choice::new(
                                &device.name,
                                "Vincular",
                                Action::PairDevice(device.id.clone()),
                            )
                        } else {
                            let focused = layer.focus == i + 1 && !self.links.busy();
                            let detail = self.links.progress(&device.id).unwrap_or(
                                match (device.connected, focused) {
                                    (true, true) => "Conectado · Desconectar",
                                    (false, true) => "Vinculado · Conectar",
                                    (true, false) => "Conectado",
                                    (false, false) => "Vinculado",
                                },
                            );
                            Choice::new(
                                &device.name,
                                detail,
                                if device.connected {
                                    Action::ConfirmDisconnect(device.id.clone())
                                } else {
                                    Action::ConnectDevice(device.id.clone())
                                },
                            )
                        });
                    }
                }
                rows
            }
            Page::AudioOutputs => {
                let mut rows: Vec<_> = self
                    .outputs
                    .iter()
                    .flatten()
                    .map(|output| {
                        Choice::new(
                            &output.name,
                            if output.current { "En uso" } else { "" },
                            Action::SelectOutput(output.id.clone()),
                        )
                    })
                    .collect();
                rows.push(plain("Abrir Sonido de Windows", Action::SoundSettings));
                rows
            }
            Page::ReviewInstalled => {
                let marked = self.discovered.iter().filter(|(_, marked)| *marked).count();
                let mut rows = vec![
                    plain("Ahora no", Action::SkipDiscovered),
                    Choice::new(
                        "Agregar seleccionados",
                        format!("{marked} seleccionados"),
                        Action::ImportSelection,
                    ),
                ];
                rows.extend(
                    self.discovered
                        .iter()
                        .enumerate()
                        .map(|(i, (game, checked))| {
                            Choice::new(
                                game.name.as_str(),
                                format!(
                                    "{} · {}",
                                    game.source.store.map_or("Local", Store::name),
                                    if *checked { "Seleccionado" } else { "Omitido" }
                                ),
                                Action::ToggleDiscovered(i),
                            )
                        }),
                );
                rows
            }
            Page::Collection(_) => Vec::new(),
            Page::FilterClients => self.filter_choices(),
            Page::ChooseClient => self.client_choices(),
            Page::ConfirmInstall(store) => vec![
                Choice::new(
                    "Instalar",
                    "Ubicación predeterminada si no se ofrece elegir",
                    Action::BeginInstall(store),
                ),
                plain("Volver", Action::Back),
            ],
            Page::Installation => self.install_choices(),
            Page::StopInstall => vec![
                plain("Seguir comprobando", Action::Back),
                plain("Dejar de seguir", Action::ConfirmStopInstall),
            ],
            Page::CollectionStores => Store::ALL
                .into_iter()
                .map(|store| plain(store.name(), Action::OpenStore(store)))
                .chain(std::iter::once(plain(
                    "Buscar juegos en PC",
                    Action::SearchPc,
                )))
                .collect(),
            Page::Settings => match layer.settings_category {
                SettingsCategory::Profile => vec![
                    Choice::new(
                        Field::Player.label(),
                        &self.player,
                        Action::Type(Field::Player),
                    ),
                    Choice::new("Pantalla", self.screen_label(), Action::Display),
                    toggle("Pantalla completa", self.fullscreen, Action::Fullscreen),
                    toggle("Texto grande para TV", self.tv, Action::Tv),
                    toggle(
                        "Recordar el juego seleccionado",
                        self.resume_selection,
                        Action::ResumeSelection,
                    ),
                ],
                SettingsCategory::Controller => vec![
                    Choice::new("Modo mouse", "Select + Start", Action::MouseSettings),
                    Choice::new("Atajo del mando", self.shortcut_label(), Action::Shortcut),
                    Choice::new(
                        "Símbolos del mando",
                        self.prompts.label(),
                        Action::PromptStyle,
                    ),
                ],
                SettingsCategory::Startup => vec![
                    toggle(
                        "Activador del mando",
                        self.controller_startup,
                        Action::ControllerStartup,
                    ),
                    toggle(
                        "Abrir ventana al iniciar Windows",
                        self.startup,
                        Action::Startup,
                    ),
                ],
            },
            Page::Mouse => self.mouse.choices(),
            Page::Display => self
                .displays
                .iter()
                .map(|display| {
                    Choice::new(
                        display.label.as_str(),
                        if display.label == self.screen_label() {
                            "En uso"
                        } else {
                            ""
                        },
                        Action::Screen(display.id.clone()),
                    )
                })
                .collect(),
            Page::Shortcut => os::CHORDS
                .iter()
                .enumerate()
                .map(|(i, &(label, _))| {
                    Choice::new(
                        label,
                        if i == self.shortcut { "En uso" } else { "" },
                        Action::Chord(i),
                    )
                })
                .chain([Choice::new(
                    "Configurar Xbox Game Bar",
                    "Desactiva su acceso con el mando en Windows",
                    Action::GameBarSettings,
                )])
                .collect(),
            Page::Details => {
                let mut choices = vec![
                    plain(
                        if self
                            .current()
                            .is_some_and(|game| self.game_state(game) == "Abierto")
                        {
                            "Ver partida"
                        } else {
                            "Jugar"
                        },
                        Action::Play,
                    ),
                    plain("Editar juego", Action::Edit),
                ];
                if let Some(game) = self.current() {
                    choices.push(plain("Permisos de ejecución", Action::Permissions));
                    if self.play_blocked() {
                        choices.remove(0);
                    } else if self.launch.is_some() {
                        choices[0].0 = "Ver progreso".into();
                    }
                    choices.push(plain(
                        if game.favorite {
                            "Quitar de favoritos"
                        } else {
                            "Agregar a favoritos"
                        },
                        Action::Favorite,
                    ));
                    if !self.in_progress(game.id) {
                        choices.push(plain(
                            "Ocultar de la biblioteca",
                            Action::SetHidden(game.id, true),
                        ));
                    }
                }
                choices
            }
            Page::Permissions | Page::PermissionEntry | Page::PreviousApproval => {
                self.permission_choices(layer.page)
            }
            Page::HiddenGames => self
                .games
                .iter()
                .filter(|game| game.hidden)
                .map(|game| {
                    Choice::new(
                        game.name.as_str(),
                        "Mostrar",
                        Action::SetHidden(game.id, false),
                    )
                })
                .collect(),
            Page::Form => {
                let mut choices = vec![plain("Guardar juego", Action::Save)];
                if self.draft.id != 0 {
                    choices.push(plain("Permisos de ejecución", Action::Permissions));
                }
                for field in [
                    Field::Name,
                    Field::Launch,
                    Field::Cover,
                    Field::Background,
                    Field::Folder,
                    Field::Args,
                    Field::Process,
                ] {
                    if self.in_progress(self.draft.id)
                        && matches!(
                            field,
                            Field::Launch | Field::Folder | Field::Args | Field::Process
                        )
                    {
                        continue;
                    }
                    if !self.draft.source.is_local()
                        && matches!(field, Field::Launch | Field::Folder | Field::Args)
                    {
                        continue;
                    }
                    let value = self.field(field);
                    let summary = if value.is_empty()
                        && field == Field::Cover
                        && !self.draft.auto_cover.is_empty()
                    {
                        "Carátula automática"
                    } else if value.is_empty()
                        && field == Field::Background
                        && !self.draft.auto_background.is_empty()
                    {
                        "Fondo panorámico automático"
                    } else if value.is_empty() {
                        field.placeholder()
                    } else {
                        value
                    };
                    choices.push(Choice::new(field.label(), summary, Action::Field(field)));
                }
                choices.push(Choice::new(
                    "Compatibilidad",
                    note_label(&self.draft.note),
                    Action::Compatibility,
                ));
                choices
            }
            Page::Field(field) => {
                let mut choices = Vec::new();
                if field == Field::Cover {
                    choices.push(plain("Vista previa y recorte", Action::EditCrop));
                    choices.push(plain("Buscar en Internet", Action::SearchCover));
                }
                if field.browsable() {
                    choices.push(plain("Explorar archivos", Action::Browse(field)));
                }
                choices.push(plain(
                    if field.browsable() {
                        "Escribir ruta"
                    } else {
                        "Editar texto"
                    },
                    Action::Type(field),
                ));
                if !self.field(field).is_empty() {
                    choices.push(plain("Limpiar campo", Action::Clear(field)));
                }
                choices
            }
            Page::Browser => self.browser_choices(),
            Page::CoverPreview => Vec::new(),
            Page::ScanResults => self
                .scan_result
                .as_ref()
                .map(|scan| {
                    scan.candidates
                        .iter()
                        .map(|path| {
                            let file = path
                                .file_stem()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned();
                            Choice::new(
                                file,
                                path.display().to_string(),
                                Action::Scanned(path.clone()),
                            )
                        })
                        .chain([plain("Volver", Action::Back)])
                        .collect()
                })
                .unwrap_or_else(|| vec![plain("Volver", Action::Back)]),
            Page::Duplicates => self
                .duplicate_pairs
                .iter()
                .filter_map(|&(first, second)| {
                    let a = self.games.iter().find(|g| g.id == first)?;
                    let b = self.games.iter().find(|g| g.id == second)?;
                    Some(Choice::new(
                        format!("{} + {}", a.name, b.name),
                        format!("{} / {}", game_location(a), game_location(b)),
                        Action::ReviewPair(first, second),
                    ))
                })
                .chain([plain("Volver", Action::Back)])
                .collect(),
            Page::Merge => {
                let mut choices = vec![plain("Cancelar", Action::Back)];
                if let Some((keep, remove)) = self.merge_pair {
                    for id in [keep, remove] {
                        if let Some(game) = self
                            .games
                            .iter()
                            .find(|game| game.id == id && !game.cover_path().is_empty())
                        {
                            choices.push(Choice::new(
                                format!("Unir con carátula de {}", game.name),
                                game_location(game),
                                Action::Merge(id),
                            ));
                        }
                    }
                    if choices.len() == 1 {
                        choices.push(plain("Unir y conservar el historial", Action::Merge(keep)));
                    }
                }
                choices
            }
            Page::Status => [
                ("Sin comprobar", ""),
                ("Funciona con mando", "pad"),
                ("Requiere ratón o teclado", "desktop"),
            ]
            .into_iter()
            .map(|(title, value)| {
                Choice::new(
                    title,
                    if (value.is_empty()
                        && !self
                            .draft
                            .note
                            .split(',')
                            .any(|label| matches!(label, "pad" | "desktop")))
                        || (!value.is_empty()
                            && self.draft.note.split(',').any(|label| label == value))
                    {
                        "Seleccionado"
                    } else {
                        ""
                    },
                    Action::Status(value),
                )
            })
            .chain([
                toggle(
                    "Seguimiento de tiempo verificado",
                    self.draft.note.split(',').any(|label| label == "tracked"),
                    Action::VerifyTime,
                ),
                plain("Volver al formulario", Action::Back),
            ])
            .collect(),
            Page::Exit => vec![
                plain("Cancelar", Action::Back),
                plain("Cerrar aplicación", Action::Exit),
            ],
            Page::Hibernate => vec![
                plain("Cancelar", Action::Back),
                plain("Hibernar PC", Action::Hibernate),
            ],
            Page::Keyboard => Vec::new(),
            Page::Launch => self.launch_choices(),
            Page::LaunchSteps => vec![plain("Volver", Action::Back)],
            Page::StopLaunch => vec![
                plain("Seguir esperando", Action::Back),
                plain("Dejar de esperar", Action::ConfirmStopLaunch),
            ],
            Page::CancelUpdate => vec![
                plain("Mantener actualización", Action::Back),
                plain("Cancelar actualización", Action::ConfirmUpdate),
            ],
            Page::Playing => {
                let mut choices = vec![plain("Volver a la partida", Action::ResumeGame)];
                if let Some(running) = &self.running {
                    if running.is_open() && !running.is_closing() {
                        if running.fullscreen_f11 {
                            choices.push(plain(
                                "Alternar pantalla completa",
                                Action::ToggleGameFullscreen,
                            ));
                        }
                        choices.push(Choice::new(
                            "Cerrar superposición y volver",
                            "Steam · Si quedó abierta",
                            Action::ResumeWithSteamShortcut,
                        ));
                        choices.push(plain("Cerrar juego", Action::CloseGame));
                    }
                    if running.is_recording() {
                        choices.push(plain(
                            "Detener el registro de esta partida",
                            Action::StopTracking,
                        ));
                    }
                }
                choices
            }
            Page::ConfirmClose => vec![
                plain("Cancelar", Action::Back),
                plain("Confirmar cierre", Action::ConfirmClose),
            ],
        }
    }

    fn browser_choices(&self) -> Vec<Choice> {
        let Some(browser) = &self.browser else {
            return Vec::new();
        };
        if let Some(dir) = &browser.dir {
            let mut values = vec![Choice::new(
                "Subir un nivel",
                "",
                Action::OpenPath(dir.parent().map(Path::to_path_buf)),
            )];
            if matches!(browser.field, Field::Folder | Field::Scan) {
                let label = if browser.field == Field::Scan {
                    "Buscar en esta carpeta"
                } else {
                    "Usar esta carpeta"
                };
                values.push(Choice::new(label, "", Action::PickDirectory));
            }
            values.extend(browser.entries.iter().map(|(file, dir)| {
                let label = file
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                if *dir {
                    Choice::new(label, "Carpeta", Action::OpenPath(Some(file.clone())))
                } else {
                    Choice::new(label, "", Action::Pick(file.clone()))
                }
            }));
            return values;
        }
        let mut values = vec![Choice::new(
            "Escribir ruta",
            "Teclado en pantalla",
            Action::Type(browser.field),
        )];
        if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
            for (label, relative) in [
                ("Escritorio", "Desktop"),
                ("Descargas", "Downloads"),
                ("Imágenes", "Pictures"),
            ] {
                let path = home.join(relative);
                if path.is_dir() {
                    values.push(Choice::new(
                        label,
                        path.display().to_string(),
                        Action::OpenPath(Some(path)),
                    ));
                }
            }
        }
        values.extend(os::drives().into_iter().map(|path| {
            Choice::new(
                path.display().to_string(),
                "Unidad",
                Action::OpenPath(Some(path)),
            )
        }));
        values
    }

    fn field(&self, field: Field) -> &str {
        match field {
            Field::Player => &self.player,
            Field::Name => &self.draft.name,
            Field::Launch => &self.draft.launch,
            Field::Folder => &self.draft.folder,
            Field::Args => &self.draft.args,
            Field::Cover => &self.draft.cover,
            Field::Background => &self.draft.background,
            Field::Process => &self.draft.process,
            Field::Scan => "",
            Field::Search => &self.query,
        }
    }

    fn set_field(&mut self, field: Field, text: String) {
        match field {
            Field::Name => self.draft.name = text,
            Field::Launch => self.draft.launch = text,
            Field::Folder => self.draft.folder = text,
            Field::Args => self.draft.args = text,
            Field::Cover => {
                self.draft.cover = text;
                self.draft.crop = Crop::default();
            }
            Field::Background => self.draft.background = text,
            Field::Process => self.draft.process = text,
            Field::Scan | Field::Search | Field::Player => {}
        }
    }

    pub fn key_text(&self) -> &str {
        self.typing.as_ref().map(|t| t.text.as_str()).unwrap_or("")
    }

    pub fn keys(&self) -> Vec<(String, Key)> {
        let Some(t) = self.typing.as_ref() else {
            return Vec::new();
        };
        let chars = if t.extra {
            r#"óúü~!¡@#$%&*()[]{}<>?¿+=:;,.\/-_'"^|`"#
        } else {
            "1234567890qwertyuiopasdfghjklñzxcvbnmáéí"
        };
        let mut keys: Vec<_> = chars
            .chars()
            .take(40)
            .map(|ch| {
                let ch = if t.upper {
                    ch.to_uppercase().next().unwrap_or(ch)
                } else {
                    ch
                };
                (ch.to_string(), Key::Char(ch))
            })
            .collect();
        while keys.len() < 40 {
            keys.push((".".into(), Key::Char('.')));
        }
        keys.extend(
            [
                ("Mayús", Key::Shift),
                ("Símb.", Key::Extra),
                ("Espacio", Key::Space),
                ("Borrar", Key::Delete),
                ("Listo", Key::Done),
                ("Volver", Key::Cancel),
            ]
            .into_iter()
            .map(|(s, k)| (s.into(), k)),
        );
        keys
    }

    fn keyboard_input(&mut self, input: Input) {
        let Some(layer) = self.layers.last_mut() else {
            return;
        };
        let focus = layer.focus;
        match input {
            Input::Up => layer.focus = keyboard_move(focus, 0, -1),
            Input::Down => layer.focus = keyboard_move(focus, 0, 1),
            Input::Left => layer.focus = keyboard_move(focus, -1, 0),
            Input::Right => layer.focus = keyboard_move(focus, 1, 0),
            Input::Accept => self.press_key(focus),
            Input::Back => self.pop(),
            Input::Favorite => self.press_key(44),
            Input::Details => self.press_key(43),
            Input::PreviousTab => self.press_key(40),
            Input::NextTab => self.press_key(41),
            _ => {}
        }
    }

    pub fn text_input(&mut self, ch: char) -> bool {
        if self.layers.last().is_none_or(|l| l.page != Page::Keyboard) {
            return false;
        }
        if let Some(typing) = self.typing.as_mut() {
            if typing.field == Field::Player {
                self.status.clear();
            }
            if ch == '\u{8}' {
                typing.text.pop();
            } else if !ch.is_control() && typing.text.len() < 4096 {
                typing.text.push(ch);
            }
        }
        self.repaint();
        true
    }

    fn press_key(&mut self, index: usize) {
        let Some((_, key)) = self.keys().into_iter().nth(index) else {
            return;
        };
        let Some(t) = self.typing.as_mut() else {
            return;
        };
        match key {
            Key::Char(ch) => {
                self.text_input(ch);
            }
            Key::Space => {
                self.text_input(' ');
            }
            Key::Delete => {
                self.text_input('\u{8}');
            }
            Key::Shift => {
                t.upper = !t.upper;
            }
            Key::Extra => {
                t.extra = !t.extra;
            }
            Key::Cancel => self.pop(),
            Key::Done => {
                let field = t.field;
                let text = t.text.clone();
                if field == Field::Player {
                    let name = text.trim();
                    if name.is_empty() {
                        self.status.set("Escribe tu nombre para guardarlo.");
                        return;
                    }
                    if let Err(error) = self.db.set("player_name", name) {
                        self.status
                            .set(format!("No se pudo guardar el nombre. {error}"));
                        return;
                    }
                    self.player = name.to_owned();
                    self.pop();
                    return;
                }
                if field == Field::Search {
                    self.query = text.trim().to_owned();
                    self.selected = 0;
                    self.refresh_filter(None);
                    self.pop();
                    if self
                        .layers
                        .last()
                        .is_some_and(|layer| layer.page == Page::Menu)
                    {
                        self.pop();
                    }
                    return;
                }
                if matches!(field, Field::Cover | Field::Scan) {
                    self.pop();
                    if self
                        .layers
                        .last()
                        .is_some_and(|layer| layer.page == Page::Browser)
                    {
                        self.pop();
                    }
                    if field == Field::Cover {
                        self.preview_cover(text);
                    } else {
                        self.scan_directory(PathBuf::from(text));
                    }
                    return;
                }
                self.set_field(field, text);
                self.pop();
                if self
                    .layers
                    .last()
                    .is_some_and(|layer| layer.page == Page::Browser)
                {
                    self.pop();
                }
                if self
                    .layers
                    .last()
                    .is_some_and(|layer| layer.page == Page::Field(field))
                {
                    self.pop();
                }
                if field == Field::Launch && self.draft.name.is_empty() {
                    self.draft.name = Path::new(&self.draft.launch)
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                }
            }
        }
    }
}

impl Field {
    fn label(self) -> &'static str {
        match self {
            Self::Player => "Nombre del jugador",
            Self::Name => "Nombre",
            Self::Launch => "Ejecutable o acceso directo",
            Self::Folder => "Carpeta de inicio",
            Self::Args => "Argumentos",
            Self::Cover => "Carátula",
            Self::Background => "Fondo del juego",
            Self::Process => "Ejecutable para medir el tiempo",
            Self::Scan => "Carpeta de juegos",
            Self::Search => "Buscar en la biblioteca",
        }
    }
    fn placeholder(self) -> &'static str {
        match self {
            Self::Process => "Automático",
            Self::Cover => "Sin imagen asignada",
            Self::Background => "Fondo automático o ruta de imagen",
            Self::Folder => "Carpeta del ejecutable",
            Self::Args => "Opcional",
            _ => "Pendiente",
        }
    }
    fn browsable(self) -> bool {
        !matches!(self, Self::Player | Self::Name | Self::Args | Self::Search)
    }
}

fn keyboard_move(index: usize, dx: i32, dy: i32) -> usize {
    let row = (index / 10) as i32;
    let column = (index % 10) as i32;
    let count = if row == 4 { 6 } else { 10 };
    let target_row = (row + dy).clamp(0, 4);
    let target_count = if target_row == 4 { 6 } else { 10 };
    let target_column = if row == target_row {
        (column + dx).clamp(0, count - 1)
    } else {
        (column * 2 + 1) * target_count / (count * 2)
    };
    (target_row * 10 + target_column) as usize
}

fn has_extension(path: &Path, allowed: &[&str]) -> bool {
    path.extension()
        .and_then(|x| x.to_str())
        .is_some_and(|ext| {
            allowed
                .iter()
                .any(|allowed| ext.eq_ignore_ascii_case(allowed))
        })
}

fn game_location(game: &Game) -> String {
    let source = game.source.store.map_or("Local", Store::name);
    let path = if game.source.is_local() || game.folder.is_empty() {
        &game.launch
    } else {
        &game.folder
    };
    format!("{source} · {path}")
}

pub fn note_label(note: &str) -> &str {
    match note {
        "pad" => "Funciona con mando",
        "desktop" => "Requiere ratón o teclado",
        "tracked" => "Seguimiento verificado",
        "pad,tracked" => "Funciona con mando · Tiempo verificado",
        "desktop,tracked" => "Requiere ratón o teclado · Tiempo verificado",
        _ => "Sin comprobar",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr;

    fn select_menu_item(app: &mut App, matches: impl Fn(&Action) -> bool) {
        let index = app
            .choices()
            .iter()
            .position(|item| matches(&item.2))
            .unwrap();
        for _ in 0..index {
            app.input(Input::Down);
        }
        app.input(Input::Accept);
    }

    #[test]
    fn playtime_chart_preserves_the_game_and_returns_to_the_same_button() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.save(&Game {
            name: "Demo".into(),
            ..Game::default()
        })
        .unwrap();
        let mut app = App::new(ptr::null_mut(), db, None).unwrap();
        let id = app.current().unwrap().id;
        for input in [Input::Down, Input::Right, Input::Down] {
            app.input(input);
        }
        assert_eq!(app.chart_day, Some(6));
        app.input(Input::Left);
        app.input(Input::Accept);
        assert_eq!(app.chart_day, Some(5));
        assert!(app.layers.is_empty() && app.launch.is_none());
        app.input(Input::Back);
        assert!(app.chart_day.is_none() && app.action_focused && app.action_selected == 1);
        app.input(Input::Up);
        assert!(!app.action_focused);
        assert_eq!(app.current().unwrap().id, id);
        app.input(Input::Details);
        for _ in 0..app.choices().len() {
            app.input(Input::Down);
        }
        assert_eq!(app.layers.last().unwrap().chart_day, Some(6));
        app.input(Input::Up);
        assert!(app.layers.last().unwrap().chart_day.is_none());
    }

    #[test]
    fn player_prompt_saves_only_a_nonempty_name_and_can_be_edited() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let mut app = App::new(ptr::null_mut(), db, None).unwrap();
        app.prompt_player_name();
        assert!(app.editing_player());
        app.text_input(' ');
        app.input(Input::Favorite);
        assert!(app.editing_player());
        assert!(app.player.is_empty());
        for ch in "María José  ".chars() {
            app.text_input(ch);
        }
        app.input(Input::Favorite);
        assert!(app.layers.is_empty());
        assert_eq!(app.player, "María José");
        let mut next = App::new(ptr::null_mut(), app.db, None).unwrap();
        next.prompt_player_name();
        assert!(next.layers.is_empty());
        assert_eq!(next.player, "María José");
        next.input(Input::Menu);
        select_menu_item(&mut next, |a| matches!(a, Action::Settings));
        select_menu_item(&mut next, |a| matches!(a, Action::Type(Field::Player)));
        assert_eq!(next.key_text(), "María José");
        next.input(Input::Details);
        next.input(Input::Back);
        assert_eq!(next.player, "María José");
        next.input(Input::Accept);
        next.input(Input::Details);
        next.text_input('e');
        next.input(Input::Favorite);
        assert_eq!(next.db.setting("player_name"), "María Jose");
        assert!(next.layers.last().unwrap().page == Page::Settings);
    }

    #[test]
    fn controller_can_enter_a_name_and_stationary_mouse_keeps_the_indicator() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let mut app = App::new(ptr::null_mut(), db, None).unwrap();
        app.prompt_player_name();
        app.controller_input(XINPUT_GAMEPAD_A, None, true);
        app.controller_input(XINPUT_GAMEPAD_Y, None, true);
        assert_eq!(app.player, "q");
        app.pad.in_use = true;
        app.mouse_moved(22, 40);
        app.mouse_moved(23, 40);
        assert!(app.pad.in_use);
        app.mouse_moved(29, 40);
        assert!(!app.pad.in_use);
        app.pad.in_use = true;
        app.desktop_input();
        assert!(!app.pad.in_use);
    }

    #[test]
    fn header_navigation_keeps_the_card_and_restores_the_chosen_icon() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.set("imported", "2").unwrap();
        db.save(&Game {
            name: "Prueba".into(),
            ..Game::default()
        })
        .unwrap();
        let mut app = App::new(ptr::null_mut(), db, None).unwrap();
        let card = app.rail_position();
        app.controller_input(XINPUT_GAMEPAD_DPAD_UP, None, true);
        assert!(app.header == Some(HeaderIcon::Menu));
        app.controller_input(XINPUT_GAMEPAD_DPAD_LEFT, None, true);
        assert!(app.header == Some(HeaderIcon::Bluetooth));
        app.controller_input(XINPUT_GAMEPAD_DPAD_LEFT, None, true);
        app.controller_input(XINPUT_GAMEPAD_DPAD_LEFT, None, true);
        assert!(app.header == Some(HeaderIcon::Audio));
        app.controller_input(XINPUT_GAMEPAD_A, None, true);
        assert!(app.layers.last().unwrap().page == Page::AudioOutputs);
        app.controller_input(XINPUT_GAMEPAD_B, None, true);
        assert!(app.layers.is_empty() && app.header == Some(HeaderIcon::Audio));
        app.controller_input(XINPUT_GAMEPAD_DPAD_RIGHT, None, true);
        app.controller_input(XINPUT_GAMEPAD_A, None, true);
        assert!(app.layers.last().unwrap().page == Page::Bluetooth);
        app.controller_input(XINPUT_GAMEPAD_B, None, true);
        assert!(app.bluetooth.is_none() && app.header == Some(HeaderIcon::Bluetooth));
        app.controller_input(XINPUT_GAMEPAD_DPAD_DOWN, None, true);
        assert!(app.header.is_none() && !app.action_focused);
        assert_eq!(app.rail_position(), card);
    }

    #[test]
    fn settings_columns_keep_controller_focus_and_return_to_the_menu() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.set("imported", "2").unwrap();
        let mut app = App::new(ptr::null_mut(), db, None).unwrap();
        app.input(Input::Menu);
        app.controller_input(XINPUT_GAMEPAD_A, None, true);
        app.controller_input(XINPUT_GAMEPAD_DPAD_LEFT, None, true);
        app.controller_input(XINPUT_GAMEPAD_DPAD_DOWN, None, true);
        assert!(
            app.layers
                .last()
                .is_some_and(|layer| layer.page == Page::Settings
                    && layer.settings_sidebar
                    && layer.settings_category == SettingsCategory::Controller)
        );
        app.controller_input(XINPUT_GAMEPAD_DPAD_RIGHT, None, true);
        app.controller_input(XINPUT_GAMEPAD_DPAD_DOWN, None, true);
        app.controller_input(XINPUT_GAMEPAD_DPAD_DOWN, None, true);
        app.controller_input(XINPUT_GAMEPAD_A, None, true);
        assert_eq!(app.db.setting("input_prompts"), "xbox");
        app.controller_input(XINPUT_GAMEPAD_B, None, true);
        assert!(
            app.layers
                .last()
                .is_some_and(|layer| layer.page == Page::Menu && layer.focus == 0)
        );
    }

    #[test]
    fn manage_games_groups_tools_and_restores_menu_focus() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.set("imported", "2").unwrap();
        let mut app = App::new(ptr::null_mut(), db, None).unwrap();
        app.input(Input::Menu);
        let menu = app.choices();
        assert_eq!(menu[0].0, "Configuración");
        assert!(matches!(
            menu.as_slice(),
            [
                Choice(_, _, Action::Settings),
                Choice(_, _, Action::Search),
                Choice(_, _, Action::ManageGames),
            ]
        ));
        select_menu_item(&mut app, |action| matches!(action, Action::ManageGames));
        assert!(app.layers.last().unwrap().page == Page::ManageGames);
        assert!(matches!(
            app.choices().as_slice(),
            [
                Choice(_, _, Action::SearchPc),
                Choice(_, _, Action::ScanFolder),
                Choice(_, _, Action::Add),
                Choice(_, _, Action::Duplicates),
                Choice(_, _, Action::HiddenGames),
            ]
        ));
        app.controller_input(XINPUT_GAMEPAD_DPAD_DOWN, None, true);
        app.controller_input(XINPUT_GAMEPAD_A, None, true);
        assert!(app.layers.last().unwrap().page == Page::Browser);
        assert!(matches!(app.browser.as_ref().unwrap().field, Field::Scan));
        app.controller_input(XINPUT_GAMEPAD_B, None, true);
        assert_eq!(app.layers.last().unwrap().focus, 1);
        app.controller_input(XINPUT_GAMEPAD_B, None, true);
        let layer = app.layers.last().unwrap();
        assert!(layer.page == Page::Menu);
        assert!(matches!(app.choices()[layer.focus].2, Action::ManageGames));
        app.controller_input(XINPUT_GAMEPAD_B, None, true);
        assert!(app.layers.is_empty());
    }

    #[test]
    fn search_from_the_keyboard_filters_games_by_title_and_can_be_cleared() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.set("imported", "2").unwrap();
        for title in ["Red Dead Redemption 2", "Path of Exile 2"] {
            db.save(&Game {
                name: title.into(),
                ..Game::default()
            })
            .unwrap();
        }
        let mut app = App::new(ptr::null_mut(), db, None).unwrap();
        app.input(Input::Menu);
        select_menu_item(&mut app, |action| matches!(action, Action::Search));
        assert!(
            app.layers
                .last()
                .is_some_and(|layer| layer.page == Page::Keyboard)
        );
        for ch in "dead red".chars() {
            assert!(app.text_input(ch));
        }
        app.input(Input::Favorite);
        assert_eq!(app.filtered.len(), 1);
        assert_eq!(app.current().unwrap().name, "Red Dead Redemption 2");
        assert!(app.layers.is_empty());
        app.input(Input::Menu);
        select_menu_item(&mut app, |action| matches!(action, Action::ClearSearch));
        assert_eq!(app.filtered.len(), 2);
        assert_eq!(app.current().unwrap().name, "Red Dead Redemption 2");
        assert!(app.layers.is_empty());
    }

    #[test]
    fn controller_can_reach_import_from_the_library_menu() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.set("imported", "2").unwrap();
        let mut app = App::new(ptr::null_mut(), db, None).unwrap();
        app.active = true;
        app.controller_input(0, Some(MenuPress::Options), true);
        select_menu_item(&mut app, |action| matches!(action, Action::ManageGames));
        select_menu_item(&mut app, |action| matches!(action, Action::SearchPc));
        assert_eq!(app.choices().len(), Store::ALL.len() + 2);
        select_menu_item(&mut app, |action| matches!(action, Action::Import));
        assert!(app.import.is_some());
        let (tx, rx) = mpsc::channel();
        app.import = Some(rx);
        tx.send(stores::Discovery {
            installed: vec![Game {
                source: "42".into(),
                name: "Nuevo".into(),
                ..Game::default()
            }],
            collections: vec![],
            unavailable: HashSet::new(),
        })
        .ok()
        .unwrap();
        app.import_done(false);
        assert!(app.layers.last().unwrap().page == Page::ReviewInstalled);
    }

    #[test]
    fn startup_reviews_new_installations_before_saving_selected_games() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let root = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let installed = |key: &str, name: &str| Game {
            source: key.into(),
            name: name.into(),
            folder: root.clone(),
            args: "prueba".into(),
            ..Game::default()
        };
        let known = installed("41", "Ya agregado");
        db.import(std::slice::from_ref(&known)).unwrap();
        let mut app = App::new(ptr::null_mut(), db, None).unwrap();
        let candidates = vec![known, installed("42", "Agregar"), installed("43", "Omitir")];
        let deliver = |app: &mut App| {
            let (send, receive) = mpsc::channel();
            send.send(stores::Discovery {
                installed: candidates.clone(),
                collections: vec![],
                unavailable: HashSet::new(),
            })
            .ok()
            .unwrap();
            app.import = Some(receive);
            app.import_done(true);
        };
        deliver(&mut app);
        assert!(
            app.layers
                .last()
                .is_some_and(|layer| layer.page == Page::ReviewInstalled)
        );
        assert_eq!(app.db.games().unwrap().len(), 1);
        app.input(Input::Accept);
        assert_eq!(app.db.games().unwrap().len(), 1);
        deliver(&mut app);
        for _ in 0..3 {
            app.input(Input::Down);
        }
        app.input(Input::Accept);
        app.input(Input::Up);
        app.input(Input::Up);
        app.input(Input::Accept);

        let games = app.db.games().unwrap();
        assert_eq!(games.len(), 2);
        assert!(
            games
                .iter()
                .any(|game| game.source.legacy_key() == "42" && game.args == "prueba")
        );
        deliver(&mut app);
        assert_eq!(app.discovered.len(), 1);
        assert_eq!(app.discovered[0].0.source.legacy_key(), "43");
    }

    #[test]
    fn no_instalados_separates_cached_games_from_active_installs() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let item = |key: &str, name: &str| Game {
            source: key.into(),
            name: name.into(),
            ..Game::default()
        };
        db.import(&[item("gog:1", "Disponible"), item("gog:2", "Desinstalado")])
            .unwrap();
        let mut app = App::new(ptr::null_mut(), db, None).unwrap();
        app.apply_discovery(stores::Discovery {
            installed: vec![item("gog:1", "Disponible"), item("gog:3", "Pendiente")],
            collections: vec![(
                Store::Gog,
                vec![
                    item("gog:1", "Disponible"),
                    item("gog:2", "Desinstalado"),
                    item("gog:3", "Pendiente"),
                    item("gog:4", "De la cuenta"),
                ],
            )],
            unavailable: HashSet::from(["gog:2".into()]),
        })
        .unwrap();
        let uninstalled: Vec<_> = app
            .collection_cards()
            .into_iter()
            .filter(|game| game.source.store == Some(Store::Gog))
            .map(|game| &game.source)
            .collect();
        assert_eq!(uninstalled, [&"gog:4".into(), &"gog:2".into()]);
        assert_eq!(app.filtered.len(), 1);
        assert_eq!(app.db.store_collection().unwrap().len(), 4);
    }

    #[test]
    fn collection_card_opens_all_stores_and_restores_library_navigation() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.save(&Game {
            name: "Instalado".into(),
            ..Game::default()
        })
        .unwrap();
        db.save_collection(
            &[Game {
                source: "gog:8".into(),
                name: "Juego GOG".into(),
                auto_cover: "https://images.gog.com/test.webp?namespace=gamesdb".into(),
                ..Game::default()
            }],
            None,
        )
        .unwrap();
        let mut app = App::new(ptr::null_mut(), db, None).unwrap();
        assert_eq!(app.rail_count(), 2);
        assert_eq!(app.rail_position(), 0);
        app.input(Input::Right);
        assert!(app.collection_card_focused());
        app.input(Input::Accept);
        assert!(
            app.layers
                .last()
                .is_some_and(|layer| matches!(layer.page, Page::Collection(_)))
        );
        assert!(
            app.collection_cards()
                .iter()
                .any(|game| game.source.legacy_key() == "gog:8" && !game.auto_cover.is_empty())
        );
        assert!(
            app.collection_cards()
                .iter()
                .any(|game| game.source.legacy_key() == "riot:valorant")
        );
        app.input(Input::Right);
        assert_eq!(app.layers.last().unwrap().focus, 1);
        app.input(Input::Back);
        assert!(app.collection_card_focused());
        app.input(Input::Left);
        assert_eq!(app.current().unwrap().name, "Instalado");
        app.input(Input::NextTab);
        assert!(app.has_collection_card());
        assert!(app.collection_card_focused());
    }

    #[test]
    fn hiding_and_restoring_from_the_controller_preserves_the_game() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.set("imported", "2").unwrap();
        let source = Game {
            source: "123".into(),
            name: "Juego de prueba".into(),
            auto_cover: "portada.jpg".into(),
            ..Game::default()
        };
        db.import(std::slice::from_ref(&source)).unwrap();
        let id = db.games().unwrap()[0].id;
        db.favorite(id).unwrap();
        db.checkpoint(db.begin(id).unwrap(), 42).unwrap();
        let mut app = App::new(ptr::null_mut(), db, None).unwrap();

        app.input(Input::Details);
        let hide = app
            .choices()
            .iter()
            .position(|choice| matches!(choice.2, Action::SetHidden(_, true)))
            .unwrap();
        for _ in 0..hide {
            app.input(Input::Down);
        }
        app.input(Input::Accept);
        assert!(app.layers.is_empty());
        app.db.import(&[source]).unwrap();
        app.reload(None);
        app.query = "prueba".into();
        for _ in 0..3 {
            app.input(Input::NextTab);
            assert!(app.current().is_none());
        }
        assert!(app.db.games().unwrap()[0].hidden);

        app.input(Input::Menu);
        select_menu_item(&mut app, |action| matches!(action, Action::ManageGames));
        select_menu_item(&mut app, |action| matches!(action, Action::HiddenGames));
        assert_eq!(app.choices()[0].0, "Juego de prueba");
        app.input(Input::Accept);
        assert!(app.choices().is_empty());
        let game = app.current().unwrap();
        assert!(!game.hidden);
        assert!(game.favorite);
        assert_eq!((game.sessions, game.seconds), (1, 42));
        assert_eq!(game.cover_path(), "portada.jpg");
        assert!(!app.db.games().unwrap()[0].hidden);
    }

    #[test]
    fn keyboard_keeps_navigation_in_the_current_row_and_aligns_the_action_keys() {
        assert_eq!(keyboard_move(19, 1, 0), 19);
        assert_eq!(keyboard_move(10, -1, 0), 10);
        assert_eq!(keyboard_move(39, 0, 1), 45);
        assert_eq!(keyboard_move(45, 0, -1), 39);
    }

    #[test]
    fn cover_editor_can_cancel_or_apply_a_preview_without_editing_the_image() {
        use windows_sys::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC};
        let path = std::env::temp_dir().join(format!("playbox-cover-{}.png", std::process::id()));
        image::RgbaImage::from_pixel(60, 40, image::Rgba([65, 90, 130, 255]))
            .save(&path)
            .unwrap();
        let original = fs::read(&path).unwrap();
        let source = path.to_string_lossy().into_owned();
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.set("imported", "2").unwrap();
        let mut app = App::new(ptr::null_mut(), db, None).unwrap();
        app.push(Page::Form);
        app.preview_cover(source.clone());
        app.input(Input::NextTab);
        app.input(Input::Back);
        assert!(app.draft.cover.is_empty());

        app.preview_cover(source.clone());
        app.input(Input::NextTab);
        app.input(Input::Right);
        let deadline = Instant::now() + Duration::from_secs(3);
        while app.covers.get(&source).is_none() {
            assert!(Instant::now() < deadline, "La vista previa no se cargó");
            thread::sleep(Duration::from_millis(10));
            app.covers.receive();
        }
        let dc = unsafe { CreateCompatibleDC(ptr::null_mut()) };
        assert!(!dc.is_null());
        crate::view::paint(&mut app, dc, 1280, 730);
        unsafe { DeleteDC(dc) };
        app.input(Input::Accept);
        assert_eq!(app.draft.cover, source);
        assert_eq!(
            app.draft.crop,
            Crop {
                zoom: 110,
                x: 10,
                y: 0
            }
        );
        assert_eq!(fs::read(&path).unwrap(), original);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn options_toggles_the_menu_and_returns_from_submenus() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.set("imported", "2").unwrap();
        let mut app = App::new(ptr::null_mut(), db, None).unwrap();
        app.push(Page::Details);
        app.controller_input(0, Some(MenuPress::Options), false);
        assert_eq!(app.layers.len(), 1);

        app.active = true;
        app.controller_input(0, Some(MenuPress::Options), true);
        assert!(
            app.layers
                .last()
                .is_some_and(|layer| layer.page == Page::Menu)
        );
        app.push(Page::Settings);
        app.controller_input(0, Some(MenuPress::Options), true);
        assert_eq!(app.layers.len(), 1);
        assert!(
            app.layers
                .last()
                .is_some_and(|layer| layer.page == Page::Details)
        );
    }

    #[test]
    fn menu_icons_keep_the_row_focus_and_open_confirmations_with_cancel_selected() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.set("imported", "2").unwrap();
        let mut app = App::new(ptr::null_mut(), db, None).unwrap();
        app.active = true;
        app.controller_input(0, Some(MenuPress::Options), true);
        assert!(
            app.choices()
                .iter()
                .all(|choice| !matches!(choice.2, Action::Exit | Action::Hibernate))
        );
        app.controller_input(XINPUT_GAMEPAD_DPAD_DOWN, None, true);
        app.controller_input(XINPUT_GAMEPAD_DPAD_RIGHT, None, true);
        assert!(matches!(
            app.layers.last().unwrap().menu_icon,
            Some(MenuIcon::Exit)
        ));
        app.controller_input(XINPUT_GAMEPAD_DPAD_LEFT, None, true);
        assert_eq!(app.layers.last().unwrap().focus, 1);
        assert!(app.layers.last().unwrap().menu_icon.is_none());

        app.controller_input(XINPUT_GAMEPAD_DPAD_RIGHT, None, true);
        app.controller_input(XINPUT_GAMEPAD_DPAD_DOWN, None, true);
        app.hits.push((RECT::default(), Hit::Choice(1)));
        app.controller_input(XINPUT_GAMEPAD_A, None, true);
        assert!(app.hits.is_empty());
        assert!(
            app.layers
                .last()
                .is_some_and(|layer| layer.page == Page::Hibernate && layer.focus == 0)
        );
        assert!(matches!(app.choices()[1].2, Action::Hibernate));
        app.controller_input(XINPUT_GAMEPAD_A, None, true);
        assert!(app.hibernating.is_none());
        assert!(matches!(
            app.layers.last().unwrap().menu_icon,
            Some(MenuIcon::Hibernate)
        ));

        app.controller_input(XINPUT_GAMEPAD_DPAD_UP, None, true);
        app.controller_input(XINPUT_GAMEPAD_A, None, true);
        assert!(
            app.layers
                .last()
                .is_some_and(|layer| layer.page == Page::Exit && layer.focus == 0)
        );
        assert!(matches!(app.choices()[1].2, Action::Exit));
    }

    #[test]
    fn fullscreen_f11_requires_three_seconds_on_the_same_game_window() {
        let start = Instant::now();
        let later = |ms| start + Duration::from_millis(ms);
        let first = 1usize as HWND;
        let second = 2usize as HWND;
        let mut pending = PendingGameShortcut {
            kind: GameShortcut::AutoFullscreen,
            window: ptr::null_mut(),
            deadline: start + Duration::from_secs(120),
            focused_since: None,
        };
        assert!(!pending.ready(start, first, true));
        assert!(!pending.ready(later(2999), first, true));
        assert!(!pending.ready(later(3100), second, true));
        assert!(!pending.ready(later(5000), second, false));
        assert!(!pending.ready(later(5300), second, true));
        assert!(!pending.ready(later(8299), second, true));
        assert!(pending.ready(later(8300), second, true));
    }

    #[test]
    fn steam_shortcut_requires_stable_focus_on_the_game() {
        let start = Instant::now();
        let later = |ms| start + Duration::from_millis(ms);
        let window = ptr::null_mut();
        let mut pending = PendingGameShortcut {
            kind: GameShortcut::Steam,
            window,
            deadline: start + Duration::from_secs(2),
            focused_since: None,
        };
        assert!(!pending.ready(start, window, false));
        assert!(!pending.ready(later(300), window, true));
        assert!(!pending.ready(later(400), window, false));
        assert!(!pending.ready(later(600), window, true));
        assert!(!pending.ready(later(719), window, true));
        assert!(pending.ready(later(720), window, true));
    }

    #[test]
    fn return_waits_for_a_continuous_release_before_giving_the_game_focus() {
        let mut pending = PendingHandoff {
            action: Handoff::Resume,
            neutral_since: None,
        };
        let start = Instant::now();
        let later = |milliseconds| start + Duration::from_millis(milliseconds);
        assert!(!pending.ready(later(0), true));
        assert!(!pending.ready(later(500), true));
        assert!(!pending.ready(later(600), false));
        assert!(!pending.ready(later(690), false));
        assert!(!pending.ready(later(695), true));
        assert!(!pending.ready(later(700), false));
        assert!(pending.ready(later(800), false));
    }

    #[test]
    fn guide_restores_the_window_and_other_buttons_do_not_navigate_in_background() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.set("imported", "2").unwrap();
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
        let mut app = App::new(hwnd, db, None).unwrap();

        app.controller_input(XINPUT_GAMEPAD_A, None, false);
        assert!(app.layers.is_empty());
        assert_eq!(unsafe { IsWindowVisible(hwnd) }, 0);

        app.controller_input(XINPUT_GAMEPAD_A, Some(MenuPress::Guide), false);
        assert_ne!(unsafe { IsWindowVisible(hwnd) }, 0);
        assert!(app.layers.is_empty());

        app.controller_input(0, Some(MenuPress::Guide), true);
        assert!(
            app.layers
                .last()
                .is_some_and(|layer| layer.page == Page::Menu)
        );
        app.minimize();
        assert_ne!(unsafe { IsIconic(hwnd) }, 0);
        app.controller_input(0, Some(MenuPress::Shortcut), false);
        assert_eq!(unsafe { IsIconic(hwnd) }, 0);
        unsafe { DestroyWindow(hwnd) };
    }
}
