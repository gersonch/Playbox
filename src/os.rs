use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    mem::size_of,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        process::CommandExt,
    },
    path::PathBuf,
    process::Command,
    ptr,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Devices::Display::*,
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        Diagnostics::ToolHelp::*, LibraryLoader::*, Registry::*,
        SystemInformation::GetSystemDirectoryW, Threading::*,
    },
    UI::{
        Input::{KeyboardAndMouse::*, XboxController::*},
        Shell::*,
        WindowsAndMessaging::*,
    },
};

pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}
fn from_wide(buffer: &[u16]) -> String {
    String::from_utf16_lossy(buffer.split(|&c| c == 0).next().unwrap_or_default())
}

pub struct Handle(pub HANDLE);
// Owned kernel handles closed with CloseHandle are process-wide. Moving an
// owner transfers the sole responsibility for closing it (never a HWND).
unsafe impl Send for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub fn hibernate() -> Result<(), String> {
    let mut directory = [0u16; MAX_PATH as usize];
    let len =
        unsafe { GetSystemDirectoryW(directory.as_mut_ptr(), directory.len() as u32) } as usize;
    if len == 0 || len >= directory.len() {
        return Err("No se encontró la carpeta del sistema para solicitar la hibernación.".into());
    }
    let executable = PathBuf::from(OsString::from_wide(&directory[..len])).join("shutdown.exe");
    let status = Command::new(executable)
        .arg("/h")
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|error| format!("No se pudo iniciar la hibernación: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "Windows no pudo hibernar ({status}). Revisa si la función está habilitada."
        ))
    }
}

pub fn single_instance(name: &str) -> Result<Option<Handle>, String> {
    let name = wide(name);
    let handle = unsafe { CreateMutexW(ptr::null(), 0, name.as_ptr()) };
    if handle.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let handle = Handle(handle);
    Ok((unsafe { GetLastError() } != ERROR_ALREADY_EXISTS).then_some(handle))
}

#[derive(Clone)]
pub struct Monitor {
    pub rect: RECT,
    pub work: RECT,
    pub id: String,
    pub label: String,
    pub primary: bool,
}

pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        arg: LPARAM,
    ) -> windows_sys::core::BOOL {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) } != 0 {
            let entries = unsafe { &mut *(arg as *mut Vec<Monitor>) };
            let device = from_wide(&info.szDevice);
            entries.push(Monitor {
                rect: info.monitorInfo.rcMonitor,
                work: info.monitorInfo.rcWork,
                id: device.clone(),
                label: device,
                primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            });
        }
        1
    }
    let mut monitors: Vec<Monitor> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            ptr::null_mut(),
            ptr::null(),
            Some(collect),
            &mut monitors as *mut Vec<Monitor> as isize,
        )
    };
    let mut names = display_names();
    for (i, m) in monitors.iter_mut().enumerate() {
        let width = m.rect.right - m.rect.left;
        let height = m.rect.bottom - m.rect.top;
        let primary = if m.primary { " · Principal" } else { "" };
        let mut name = format!("Pantalla {}", i + 1);
        if let Some(mut targets) = names.remove(&m.id.to_lowercase()) {
            targets.sort();
            let ids = targets
                .iter()
                .map(|(id, _)| id.as_str())
                .filter(|id| !id.is_empty())
                .collect::<Vec<_>>();
            if !ids.is_empty() {
                m.id = ids.join("|");
            }
            let labels = targets
                .into_iter()
                .map(|(_, label)| label)
                .collect::<Vec<_>>();
            if !labels.is_empty() {
                name = format!("{name} · {}", labels.join(" + "));
            }
        }
        m.label = format!("{name} · {width}×{height}{primary}");
    }
    monitors.sort_by_key(|m| (!m.primary, m.rect.left, m.rect.top));
    monitors
}

fn display_names() -> HashMap<String, Vec<(String, String)>> {
    let mut names = HashMap::<String, Vec<_>>::new();
    for _ in 0..3 {
        let (mut pc, mut mc) = (0, 0);
        if unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut pc, &mut mc) } != 0 {
            break;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); pc as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mc as usize];
        let result = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut pc,
                paths.as_mut_ptr(),
                &mut mc,
                modes.as_mut_ptr(),
                ptr::null_mut(),
            )
        };
        if result == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if result != 0 {
            break;
        }
        for path in &paths[..pc as usize] {
            if path.targetInfo.targetAvailable == 0 {
                continue;
            }
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                },
                ..Default::default()
            };
            let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                    size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                    adapterId: path.targetInfo.adapterId,
                    id: path.targetInfo.id,
                },
                ..Default::default()
            };
            if unsafe { DisplayConfigGetDeviceInfo(&mut source.header) } != 0
                || unsafe { DisplayConfigGetDeviceInfo(&mut target.header) } != 0
            {
                continue;
            }
            let mut label = from_wide(&target.monitorFriendlyDeviceName);
            if label.is_empty() {
                label = "Pantalla".into();
            }
            let connector = match path.targetInfo.outputTechnology {
                DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI => " (HDMI)",
                DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EXTERNAL => " (DisplayPort)",
                _ => "",
            };
            label.push_str(connector);
            names
                .entry(from_wide(&source.viewGdiDeviceName).to_lowercase())
                .or_default()
                .push((from_wide(&target.monitorDevicePath).to_lowercase(), label));
        }
        break;
    }
    names
}

fn registry_string(key: &str, value: &str) -> Option<String> {
    registry_value(HKEY_CURRENT_USER, key, value)
}

pub(crate) fn registry_value(root: HKEY, key: &str, value: &str) -> Option<String> {
    let mut buffer = [0u16; 4096];
    let mut bytes = size_of_val(&buffer) as u32;
    let status = unsafe {
        RegGetValueW(
            root,
            wide(key).as_ptr(),
            wide(value).as_ptr(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    (status == 0).then(|| from_wide(&buffer))
}

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const REGISTRY_VIEWS: [u32; 2] = [KEY_WOW64_64KEY, KEY_WOW64_32KEY];

pub(crate) struct UninstallWatch {
    root: HKEY,
    event: Handle,
}

impl UninstallWatch {
    pub(crate) fn open() -> Option<[Self; 2]> {
        let open_view = |view| {
            let mut root = ptr::null_mut();
            let event = unsafe { CreateEventW(ptr::null(), 0, 0, ptr::null()) };
            if event.is_null() {
                return None;
            }
            let event = Handle(event);
            if unsafe {
                RegOpenKeyExW(
                    HKEY_LOCAL_MACHINE,
                    wide(UNINSTALL).as_ptr(),
                    0,
                    KEY_NOTIFY | view,
                    &mut root,
                )
            } != ERROR_SUCCESS
            {
                return None;
            }
            let watch = Self { root, event };
            watch.arm().then_some(watch)
        };
        Some([open_view(REGISTRY_VIEWS[0])?, open_view(REGISTRY_VIEWS[1])?])
    }

    fn arm(&self) -> bool {
        unsafe {
            RegNotifyChangeKeyValue(
                self.root,
                1,
                REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET,
                self.event.0,
                1,
            ) == ERROR_SUCCESS
        }
    }

    pub(crate) fn changed(&self) -> Option<bool> {
        match unsafe { WaitForSingleObject(self.event.0, 0) } {
            WAIT_TIMEOUT => Some(false),
            WAIT_OBJECT_0 => self.arm().then_some(true),
            _ => None,
        }
    }
}

impl Drop for UninstallWatch {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.root) };
    }
}

pub fn ea_uninstall_entries(title: Option<&str>) -> Vec<(String, String, String)> {
    use std::ptr::null_mut;
    let mut entries = Vec::new();
    let wanted = title.map(crate::clients::title_key);
    for view in REGISTRY_VIEWS {
        let mut root = null_mut();
        let opened = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                wide(UNINSTALL).as_ptr(),
                0,
                KEY_READ | view,
                &mut root,
            )
        };
        if opened != ERROR_SUCCESS {
            continue;
        }
        let mut buffer = [0u16; 256];
        for index in 0.. {
            let mut len = buffer.len() as u32;
            let status = unsafe {
                RegEnumKeyExW(
                    root,
                    index,
                    buffer.as_mut_ptr(),
                    &mut len,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            };
            if status != ERROR_SUCCESS {
                break;
            }
            let key = String::from_utf16_lossy(&buffer[..len as usize]);
            let name = if let Some(wanted) = &wanted {
                let Some(name) = registry_value(root, &key, "DisplayName") else {
                    continue;
                };
                if crate::clients::title_key(&name) != *wanted {
                    continue;
                }
                Some(name)
            } else {
                None
            };
            if !registry_value(root, &key, "Publisher").is_some_and(|publisher| {
                publisher
                    .to_ascii_lowercase()
                    .starts_with("electronic arts")
            }) {
                continue;
            }
            if let (Some(name), Some(folder), Some(icon)) = (
                name.or_else(|| registry_value(root, &key, "DisplayName")),
                registry_value(root, &key, "InstallLocation"),
                registry_value(root, &key, "DisplayIcon"),
            ) {
                entries.push((name, folder, icon));
            }
        }
        unsafe { RegCloseKey(root) };
    }
    entries
}

pub fn steam_path() -> Option<PathBuf> {
    let installed = registry_string(r"Software\Valve\Steam", "SteamPath").map(PathBuf::from);
    installed
        .into_iter()
        .chain(std::env::var_os("ProgramFiles(x86)").map(|root| PathBuf::from(root).join("Steam")))
        .find(|path| path.join("steam.exe").is_file())
}

const STARTUP: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const WINDOW_STARTUP: &str = "MedulaLauncher";
const CONTROLLER_STARTUP: &str = "PlayboxController";

pub fn autostart() -> bool {
    registry_string(STARTUP, WINDOW_STARTUP).is_some()
}
pub fn set_autostart(enabled: bool) -> Result<(), String> {
    set_startup_entry(WINDOW_STARTUP, "", enabled)
}

pub fn controller_enabled() -> bool {
    registry_string(STARTUP, CONTROLLER_STARTUP)
        .zip(startup_command(" --listen").ok())
        .is_some_and(|(value, expected)| value.eq_ignore_ascii_case(&expected))
}

pub fn set_controller_enabled(enabled: bool) -> Result<(), String> {
    set_startup_entry(CONTROLLER_STARTUP, " --listen", enabled)
}

fn startup_command(args: &str) -> Result<String, String> {
    std::env::current_exe()
        .map(|exe| format!("\"{}\"{args}", exe.display()))
        .map_err(|err| err.to_string())
}

fn set_startup_entry(entry: &str, args: &str, enabled: bool) -> Result<(), String> {
    let command = enabled
        .then(|| startup_command(args).map(wide))
        .transpose()?;
    let mut key = ptr::null_mut();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            wide(STARTUP).as_ptr(),
            0,
            ptr::null(),
            0,
            KEY_SET_VALUE,
            ptr::null(),
            &mut key,
            ptr::null_mut(),
        )
    };
    if status != 0 {
        return Err(std::io::Error::from_raw_os_error(status as i32).to_string());
    }
    let name = wide(entry);
    let status = if let Some(command) = command {
        unsafe {
            RegSetValueExW(
                key,
                name.as_ptr(),
                0,
                REG_SZ,
                command.as_ptr().cast(),
                (command.len() * 2) as u32,
            )
        }
    } else {
        unsafe { RegDeleteValueW(key, name.as_ptr()) }
    };
    unsafe { RegCloseKey(key) };
    match status {
        0 | ERROR_FILE_NOT_FOUND if !enabled => Ok(()),
        0 => Ok(()),
        error => Err(std::io::Error::from_raw_os_error(error as i32).to_string()),
    }
}

pub fn launch(file: &str, args: &str, folder: &str) -> Result<Option<Handle>, String> {
    let file_w = wide(file);
    let args_w = wide(args);
    let dir_w = wide(folder);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: file_w.as_ptr(),
        lpParameters: if args.is_empty() {
            ptr::null()
        } else {
            args_w.as_ptr()
        },
        lpDirectory: if folder.is_empty() {
            ptr::null()
        } else {
            dir_w.as_ptr()
        },
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok((!info.hProcess.is_null()).then(|| Handle(info.hProcess)))
}

pub fn drives() -> Vec<PathBuf> {
    use windows_sys::Win32::Storage::FileSystem::GetLogicalDrives;
    let bits = unsafe { GetLogicalDrives() };
    (0..26)
        .filter(|i| bits & (1 << i) != 0)
        .map(|i| PathBuf::from(format!("{}:\\", (b'A' + i) as char)))
        .collect()
}

pub fn process_list() -> Vec<(u32, String)> {
    snapshot_processes(|pid, _, name| (pid, name))
}

pub fn process_tree() -> Vec<(u32, u32, String)> {
    snapshot_processes(|pid, parent, name| (pid, parent, name))
}

fn snapshot_processes<T>(mut map: impl FnMut(u32, u32, String) -> T) -> Vec<T> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    let snapshot = Handle(snapshot);
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut valid = unsafe { Process32FirstW(snapshot.0, &mut entry) };
    let mut list = Vec::new();
    while valid != 0 {
        list.push(map(
            entry.th32ProcessID,
            entry.th32ParentProcessID,
            from_wide(&entry.szExeFile),
        ));
        valid = unsafe { Process32NextW(snapshot.0, &mut entry) };
    }
    list
}

pub fn process_path(pid: u32) -> Option<PathBuf> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    process_image(&Handle(handle))
}

pub fn process_image(handle: &Handle) -> Option<PathBuf> {
    let mut buffer = [0u16; 2048];
    let mut count = buffer.len() as u32;
    let found = unsafe { QueryFullProcessImageNameW(handle.0, 0, buffer.as_mut_ptr(), &mut count) };
    (found != 0).then(|| PathBuf::from(String::from_utf16_lossy(&buffer[..count as usize])))
}

pub fn watch_process(pid: u32) -> Option<Handle> {
    let handle = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        )
    };
    if handle.is_null() {
        None
    } else {
        Some(Handle(handle))
    }
}

pub fn window_pid(hwnd: HWND) -> Option<u32> {
    if hwnd.is_null() {
        return None;
    }
    let mut pid = 0;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    (thread != 0 && pid != 0).then_some(pid)
}

pub fn find_game_window<F: FnMut(u32) -> bool>(matches: F) -> Option<HWND> {
    unsafe extern "system" fn pick<F: FnMut(u32) -> bool>(
        hwnd: HWND,
        data: LPARAM,
    ) -> windows_sys::core::BOOL {
        if unsafe { IsWindowVisible(hwnd) == 0 || !GetWindow(hwnd, GW_OWNER).is_null() } {
            return 1;
        }
        let (matches, found) = unsafe { &mut *(data as *mut (F, Option<HWND>)) };
        if window_pid(hwnd).is_some_and(matches) {
            *found = Some(hwnd);
            return 0;
        }
        1
    }
    let mut data = (matches, None);
    unsafe {
        EnumWindows(
            Some(pick::<F>),
            &mut data as *mut (F, Option<HWND>) as LPARAM,
        )
    };
    data.1
}

pub fn overlay_shortcut_keys_released() -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_TAB]
        .into_iter()
        .all(|key| unsafe { GetAsyncKeyState(i32::from(key)) } >= 0)
}

// Measure the client area, not the decorated frame of a maximized window.
// An unknown size during startup must never be treated as windowed.
pub fn game_fullscreen(hwnd: HWND) -> Option<bool> {
    unsafe {
        if hwnd.is_null()
            || IsWindowVisible(hwnd) == 0
            || IsIconic(hwnd) != 0
            || !GetWindow(hwnd, GW_OWNER).is_null()
            || GetWindowLongW(hwnd, GWL_EXSTYLE) & WS_EX_TOOLWINDOW as i32 != 0
        {
            return None;
        }
        let mut client = RECT::default();
        let mut origin = POINT::default();
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
        let mut info = MONITORINFO::default();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if monitor.is_null()
            || GetMonitorInfoW(monitor, &mut info) == 0
            || GetClientRect(hwnd, &mut client) == 0
            || client.right <= 0
            || client.bottom <= 0
            || ClientToScreen(hwnd, &mut origin) == 0
        {
            return None;
        }
        let screen = info.rcMonitor;
        Some(
            origin.x <= screen.left + 2
                && origin.y <= screen.top + 2
                && origin.x + client.right >= screen.right - 2
                && origin.y + client.bottom >= screen.bottom - 2,
        )
    }
}

pub fn f11_available() -> bool {
    overlay_shortcut_keys_released() && unsafe { GetAsyncKeyState(i32::from(VK_F11)) } >= 0
}

pub fn send_f11(hwnd: HWND) -> Result<(), String> {
    let keys = [0, KEYEVENTF_KEYUP].map(|flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_F11,
                dwFlags: flags,
                ..Default::default()
            },
        },
    });
    if hwnd.is_null() || !f11_available() || unsafe { GetForegroundWindow() } != hwnd {
        return Err("El juego perdió el foco o hay una tecla presionada. F11 no se envió.".into());
    }
    let size = size_of::<INPUT>() as i32;
    match unsafe { SendInput(2, keys.as_ptr(), size) } {
        2 => Ok(()),
        sent => {
            if sent == 1 {
                unsafe { SendInput(1, &keys[1], size) };
            }
            Err("Windows no pudo enviar F11 al juego.".into())
        }
    }
}

fn steam_shortcut() -> [INPUT; 4] {
    [
        (VK_LSHIFT, 0),
        (VK_TAB, 0),
        (VK_TAB, KEYEVENTF_KEYUP),
        (VK_LSHIFT, KEYEVENTF_KEYUP),
    ]
    .map(|(key, flags)| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                dwFlags: flags,
                ..Default::default()
            },
        },
    })
}

pub fn send_steam_shortcut(hwnd: HWND) -> Result<(), String> {
    if hwnd.is_null()
        || unsafe { GetForegroundWindow() } != hwnd
        || !overlay_shortcut_keys_released()
    {
        return Err(
            "El juego perdió el foco o hay una tecla presionada. Mayús + Tab no se envió.".into(),
        );
    }
    let keys = steam_shortcut();
    let size = size_of::<INPUT>() as i32;
    let sent = unsafe { SendInput(keys.len() as u32, keys.as_ptr(), size) } as usize;
    if sent == keys.len() {
        return Ok(());
    }
    if sent != 0 {
        // Release any keys from the beginning of the sequence that Windows accepted.
        let releases = if sent == 2 { &keys[2..] } else { &keys[3..] };
        unsafe { SendInput(releases.len() as u32, releases.as_ptr(), size) };
    }
    Err("Windows no pudo enviar Mayús + Tab al juego.".into())
}

pub const DIRS: u16 = XINPUT_GAMEPAD_DPAD_UP
    | XINPUT_GAMEPAD_DPAD_DOWN
    | XINPUT_GAMEPAD_DPAD_LEFT
    | XINPUT_GAMEPAD_DPAD_RIGHT;
const GUIDE: u16 = 0x0400;
pub const CHORDS: [(&str, u16); 3] = [
    ("Menú + Vista", XINPUT_GAMEPAD_START | XINPUT_GAMEPAD_BACK),
    (
        "LB + RB",
        XINPUT_GAMEPAD_LEFT_SHOULDER | XINPUT_GAMEPAD_RIGHT_SHOULDER,
    ),
    (
        "L3 + R3",
        XINPUT_GAMEPAD_LEFT_THUMB | XINPUT_GAMEPAD_RIGHT_THUMB,
    ),
];
type ReadPad = unsafe extern "system" fn(u32, *mut XINPUT_STATE) -> u32;

#[derive(Clone, Copy)]
pub enum MenuPress {
    Guide,
    Shortcut,
    Options,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Battery {
    Wired,
    Bars(u8),
    Unknown,
}

impl Battery {
    fn from_info(info: XINPUT_BATTERY_INFORMATION) -> Self {
        match info.BatteryType {
            BATTERY_TYPE_WIRED => Self::Wired,
            BATTERY_TYPE_ALKALINE | BATTERY_TYPE_NIMH
                if info.BatteryLevel <= BATTERY_LEVEL_FULL =>
            {
                Self::Bars(info.BatteryLevel)
            }
            _ => Self::Unknown,
        }
    }
}

pub struct Pad {
    read: ReadPad,
    pub current: Option<(u32, XINPUT_GAMEPAD)>,
    pub connected: bool,
    pub in_use: bool,
    pub battery: Battery,
    next_battery: Instant,
    analog_pressed: bool,
    slot: Option<u32>,
    previous: u16,
    repeating: Option<Instant>,
    combo: Option<Instant>,
    sent: bool,
    start_in_chord: bool,
}

impl Pad {
    pub fn new() -> Self {
        // An optional XInput extension exposes Guide on compatible drivers.
        // All ordinary buttons work through the documented API if it is absent.
        let library = unsafe { GetModuleHandleW(wide("xinput1_4.dll").as_ptr()) };
        let extension = if library.is_null() {
            None
        } else {
            unsafe { GetProcAddress(library, 100usize as *const u8) }
        };
        Self {
            current: None,
            read: extension.map_or(XInputGetState as ReadPad, |f| unsafe {
                std::mem::transmute::<_, ReadPad>(f)
            }),
            connected: false,
            in_use: false,
            battery: Battery::Unknown,
            next_battery: Instant::now(),
            analog_pressed: false,
            slot: None,
            previous: 0,
            repeating: None,
            combo: None,
            sent: false,
            start_in_chord: false,
        }
    }

    pub fn refresh_battery(&mut self) -> bool {
        let Some(slot) = self.slot else { return false };
        if !self.in_use || Instant::now() < self.next_battery {
            return false;
        }
        self.next_battery = Instant::now() + Duration::from_secs(30);
        let mut info = XINPUT_BATTERY_INFORMATION::default();
        let battery = if unsafe {
            XInputGetBatteryInformation(slot, BATTERY_DEVTYPE_GAMEPAD, &mut info)
        } == 0
        {
            Battery::from_info(info)
        } else {
            Battery::Unknown
        };
        let changed = self.battery != battery;
        self.battery = battery;
        changed
    }

    pub fn guide_released(&mut self) -> bool {
        // Do not launch from ordinary buttons or an in-game shortcut.
        matches!(self.sample(0).1, Some(MenuPress::Guide))
    }

    pub fn sample(&mut self, shortcut: usize) -> (u16, Option<MenuPress>) {
        let mut pad = XINPUT_STATE::default();
        let prior = self.slot;
        self.slot = self
            .slot
            .filter(|&i| unsafe { (self.read)(i, &mut pad) } == 0)
            .or_else(|| (0..4).find(|&i| unsafe { (self.read)(i, &mut pad) } == 0));
        self.connected = self.slot.is_some();
        self.current = self.slot.map(|slot| (slot, pad.Gamepad));
        if prior != self.slot {
            self.in_use = false;
            self.battery = Battery::Unknown;
            self.next_battery = Instant::now();
        }
        if !self.connected {
            self.repeating = None;
            self.combo = None;
            self.sent = false;
            self.start_in_chord = false;
            self.previous = 0;
            return (0, None);
        }
        let mut keys = pad.Gamepad.wButtons;
        let (x, y) = (pad.Gamepad.sThumbLX, pad.Gamepad.sThumbLY);
        if x < -16000 {
            keys |= XINPUT_GAMEPAD_DPAD_LEFT;
        }
        if x > 16000 {
            keys |= XINPUT_GAMEPAD_DPAD_RIGHT;
        }
        if y < -16000 {
            keys |= XINPUT_GAMEPAD_DPAD_DOWN;
        }
        if y > 16000 {
            keys |= XINPUT_GAMEPAD_DPAD_UP;
        }
        let (_, chord) = CHORDS[shortcut];
        let analog = pad.Gamepad.sThumbRX.unsigned_abs() > 16000
            || pad.Gamepad.sThumbRY.unsigned_abs() > 16000
            || u16::from(pad.Gamepad.bLeftTrigger) > XINPUT_GAMEPAD_TRIGGER_THRESHOLD
            || u16::from(pad.Gamepad.bRightTrigger) > XINPUT_GAMEPAD_TRIGGER_THRESHOLD;

        let now = Instant::now();
        if prior != self.slot {
            self.analog_pressed = analog;
            self.previous = keys;
            self.repeating = None;
            self.combo = None;
            self.sent = false;
            self.start_in_chord = false;
        }
        let edge = keys & !self.previous;
        if edge != 0 || (analog && !self.analog_pressed) {
            self.in_use = true;
        }
        self.analog_pressed = analog;
        let guide_released = self.previous & GUIDE != 0 && keys & GUIDE == 0;
        let start_released =
            self.previous & XINPUT_GAMEPAD_START != 0 && keys & XINPUT_GAMEPAD_START == 0;
        if keys & CHORDS[0].1 == CHORDS[0].1 {
            self.start_in_chord = true;
        }
        let options = start_released && !self.start_in_chord;
        if start_released {
            self.start_in_chord = false;
        }
        self.previous = keys;
        let mut next = edge;
        if keys & DIRS == 0 {
            self.repeating = None;
        } else if edge & DIRS != 0 {
            self.repeating = Some(now + Duration::from_millis(360));
        } else if self.repeating.is_some_and(|deadline| now >= deadline) {
            next |= keys & DIRS;
            self.repeating = Some(now + Duration::from_millis(115));
        }
        if keys & chord == chord {
            next &= !chord;
            let start = self.combo.get_or_insert(now);
            if !self.sent && start.elapsed() >= Duration::from_millis(450) {
                self.in_use = true;
                self.sent = true;
                self.repeating = None;
                return (0, Some(MenuPress::Shortcut));
            }
        } else {
            self.combo = None;
            self.sent = false;
        }
        if guide_released {
            self.in_use = true;
            self.repeating = None;
            return (0, Some(MenuPress::Guide));
        }
        if options {
            self.in_use = true;
            self.repeating = None;
            return (0, Some(MenuPress::Options));
        }
        self.in_use |= next != 0;
        (next, None)
    }

    pub fn accept_or_back_held(&self) -> bool {
        self.previous & (XINPUT_GAMEPAD_A | XINPUT_GAMEPAD_B) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU16, Ordering};

    #[test]
    fn battery_levels_are_only_used_for_known_wireless_types() {
        let reading = |kind, level| {
            Battery::from_info(XINPUT_BATTERY_INFORMATION {
                BatteryType: kind,
                BatteryLevel: level,
            })
        };
        for level in BATTERY_LEVEL_EMPTY..=BATTERY_LEVEL_FULL {
            assert_eq!(reading(BATTERY_TYPE_ALKALINE, level), Battery::Bars(level));
            assert_eq!(reading(BATTERY_TYPE_NIMH, level), Battery::Bars(level));
        }
        assert_eq!(reading(BATTERY_TYPE_WIRED, 0), Battery::Wired);
        assert_eq!(reading(BATTERY_TYPE_UNKNOWN, 3), Battery::Unknown);
        assert_eq!(reading(BATTERY_TYPE_NIMH, 255), Battery::Unknown);
    }

    #[test]
    fn a_connected_pad_needs_input_before_it_replaces_the_keyboard() {
        static BUTTONS: AtomicU16 = AtomicU16::new(0);
        unsafe extern "system" fn read(_: u32, state: *mut XINPUT_STATE) -> u32 {
            let buttons = BUTTONS.load(Ordering::Relaxed);
            if buttons == u16::MAX {
                return 1167;
            }
            unsafe { (*state).Gamepad.wButtons = buttons };
            0
        }
        let mut pad = Pad::new();
        pad.read = read;
        pad.sample(0);
        assert!(pad.connected && !pad.in_use);
        BUTTONS.store(XINPUT_GAMEPAD_A, Ordering::Relaxed);
        pad.sample(0);
        assert!(pad.in_use);
        pad.battery = Battery::Bars(2);
        BUTTONS.store(u16::MAX, Ordering::Relaxed);
        pad.sample(0);
        assert!(!pad.connected && !pad.in_use);
        assert_eq!(pad.battery, Battery::Unknown);
    }

    #[test]
    fn steam_shortcut_presses_and_releases_shift_and_tab_in_order() {
        let sequence = steam_shortcut();
        let actual = sequence.map(|input| {
            assert_eq!(input.r#type, INPUT_KEYBOARD);
            let key = unsafe { input.Anonymous.ki };
            (key.wVk, key.dwFlags)
        });
        assert_eq!(
            actual,
            [
                (VK_LSHIFT, 0),
                (VK_TAB, 0),
                (VK_TAB, KEYEVENTF_KEYUP),
                (VK_LSHIFT, KEYEVENTF_KEYUP),
            ]
        );
    }

    #[test]
    fn guide_activates_once_when_released() {
        static BUTTONS: AtomicU16 = AtomicU16::new(0);
        unsafe extern "system" fn read(_: u32, state: *mut XINPUT_STATE) -> u32 {
            unsafe { (*state).Gamepad.wButtons = BUTTONS.load(Ordering::Relaxed) };
            0
        }

        let mut pad = Pad::new();
        pad.read = read;
        assert!(pad.sample(0).1.is_none());
        BUTTONS.store(GUIDE, Ordering::Relaxed);
        assert!(pad.sample(0).1.is_none());
        assert!(pad.sample(0).1.is_none());
        BUTTONS.store(0, Ordering::Relaxed);
        assert!(pad.guide_released());
        assert!(!pad.guide_released());
        for buttons in [XINPUT_GAMEPAD_A, 0, XINPUT_GAMEPAD_START, 0, CHORDS[0].1, 0] {
            BUTTONS.store(buttons, Ordering::Relaxed);
            assert!(!pad.guide_released());
        }
    }

    #[test]
    fn options_activates_once_and_respects_the_menu_view_shortcut() {
        static BUTTONS: AtomicU16 = AtomicU16::new(0);
        unsafe extern "system" fn read(_: u32, state: *mut XINPUT_STATE) -> u32 {
            unsafe { (*state).Gamepad.wButtons = BUTTONS.load(Ordering::Relaxed) };
            0
        }

        let mut pad = Pad::new();
        pad.read = read;
        assert!(pad.sample(0).1.is_none());
        BUTTONS.store(XINPUT_GAMEPAD_START, Ordering::Relaxed);
        assert!(pad.sample(0).1.is_none());
        assert!(pad.sample(0).1.is_none());
        BUTTONS.store(0, Ordering::Relaxed);
        assert!(matches!(pad.sample(0).1, Some(MenuPress::Options)));
        assert!(pad.sample(0).1.is_none());

        BUTTONS.store(CHORDS[0].1, Ordering::Relaxed);
        assert!(pad.sample(0).1.is_none());
        pad.combo = Some(Instant::now() - Duration::from_millis(500));
        assert!(matches!(pad.sample(0).1, Some(MenuPress::Shortcut)));
        BUTTONS.store(XINPUT_GAMEPAD_START, Ordering::Relaxed);
        assert!(pad.sample(0).1.is_none());
        BUTTONS.store(0, Ordering::Relaxed);
        assert!(pad.sample(0).1.is_none());
    }
}
