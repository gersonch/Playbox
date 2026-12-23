#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod activator;
mod app;
mod audio;
mod bluetooth;
mod catalog;
mod clients;
mod covers;
mod db;
mod install;
mod library;
mod online_cover;
mod os;
mod permissions;
mod playtime;
mod running;
mod steam;
mod stores;
mod updates;
mod view;

use app::{App, Input, Page};
use std::{cell::RefCell, env, fs, path::PathBuf, ptr};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize},
        LibraryLoader::GetModuleHandleW,
    },
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

fn duration(seconds: u64) -> String {
    let minutes = seconds / 60;
    if minutes >= 60 {
        format!("{} h {:02} min", minutes / 60, minutes % 60)
    } else if minutes != 0 {
        format!("{minutes} min")
    } else {
        format!("{seconds} s")
    }
}

fn main() {
    if let Err(error) = run() {
        if env::args_os()
            .nth(1)
            .is_some_and(|arg| arg == "--sync-playtime" || arg == "--migrate-library")
        {
            eprintln!("{error}");
            std::process::exit(1);
        }
        unsafe {
            MessageBoxW(
                ptr::null_mut(),
                os::wide(error).as_ptr(),
                os::wide("Playbox").as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}

fn run() -> Result<(), String> {
    let custom_data = env::var_os("PLAYBOX_DATA_DIR");
    let name = if let Some(path) = &custom_data {
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        path.hash(&mut hash);
        format!("Local\\MedulaLauncher-{:x}", hash.finish())
    } else {
        "Local\\MedulaLauncher".to_string()
    };
    let pad = match env::args_os()
        .nth(1)
        .as_deref()
        .and_then(|arg| arg.to_str())
    {
        Some("--migrate-library") => {
            let _guard = os::single_instance(&name)?
                .ok_or("Cierra Playbox antes de actualizar la biblioteca.")?;
            let db = db::Db::open(&library_root(custom_data)?.join("biblioteca.sqlite3"))?;
            db.games()?;
            db.store_collection()?;
            return Ok(());
        }
        Some("--sync-playtime") => {
            let db = db::Db::open(&library_root(custom_data)?.join("biblioteca.sqlite3"))?;
            db.save_playtime(&playtime::read())?;
            db.games()?;
            return Ok(());
        }
        Some("--stop-listener") => {
            activator::stop(&name);
            return Ok(());
        }
        Some("--listen") => {
            let Some(pad) = activator::wait(&name)? else {
                return Ok(());
            };
            Some(pad)
        }
        _ => None,
    };
    let Some(instance) = os::single_instance(&name)? else {
        return Ok(());
    };
    activator::stop(&name);
    let primary = custom_data.is_none();
    run_ui(custom_data, pad)?;
    drop(instance);
    if primary && os::controller_enabled() {
        activator::restart()?;
    }
    Ok(())
}

fn library_root(custom_data: Option<std::ffi::OsString>) -> Result<PathBuf, String> {
    let root = custom_data
        .map(PathBuf::from)
        .or_else(|| env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Medula")))
        .ok_or("Windows no informó la carpeta de datos del usuario.")?;
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    Ok(root)
}

fn run_ui(custom_data: Option<std::ffi::OsString>, pad: Option<os::Pad>) -> Result<(), String> {
    let _shell_apartment = ShellApartment::open()?;
    let _bluetooth_runtime = bluetooth::Runtime::open();
    let root = library_root(custom_data)?;
    let db = db::Db::open(&root.join("biblioteca.sqlite3"))?;

    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let module = unsafe { GetModuleHandleW(ptr::null()) };
    let icon = unsafe {
        let icon = LoadIconW(module, 1usize as *const u16);
        if icon.is_null() {
            LoadIconW(ptr::null_mut(), IDI_APPLICATION)
        } else {
            icon
        }
    };
    let class_name = os::wide("MedulaLauncher");
    let class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: module,
        hCursor: unsafe { LoadCursorW(ptr::null_mut(), IDC_ARROW) },
        hIcon: icon,
        lpszClassName: class_name.as_ptr(),
        ..Default::default()
    };
    if unsafe { RegisterClassW(&class) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let title = os::wide("Playbox");
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1280,
            750,
            ptr::null_mut(),
            ptr::null_mut(),
            module,
            ptr::null(),
        )
    };
    if hwnd.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let app = RefCell::new(App::new(hwnd, db, Some(root.join("caratulas")))?);
    app.borrow_mut().prompt_player_name();
    app.borrow().place_window();
    unsafe {
        // All messages run on this thread. The pointer stays valid until the window is destroyed.
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &app as *const RefCell<App> as isize);
    }
    if let Some(pad) = pad {
        // Consume any initial hidden startup state before restoring the window.
        unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        app.borrow_mut().opened_by_guide(pad);
    } else {
        unsafe { ShowWindow(hwnd, SW_SHOW) };
        app.borrow_mut().active(true);
    }
    app.borrow_mut().scan(true);
    let mut msg = MSG::default();
    loop {
        let result = unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) };
        if result < 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        if result == 0 {
            break;
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message == WM_DESTROY {
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            PostQuitMessage(0);
        }
        return 0;
    }
    if message == WM_ERASEBKGND {
        return 1;
    }
    let data = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<App> };
    if let Some(data) = unsafe { data.as_ref() }
        && let Ok(mut app) = data.try_borrow_mut()
    {
        match message {
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let mut rect = RECT::default();
                let dc = unsafe {
                    GetClientRect(hwnd, &mut rect);
                    BeginPaint(hwnd, &mut paint)
                };
                if !dc.is_null() {
                    view::paint(&mut app, dc, rect.right, rect.bottom);
                }
                unsafe { EndPaint(hwnd, &paint) };
                return 0;
            }
            WM_PRINTCLIENT => {
                let mut rect = RECT::default();
                unsafe { GetClientRect(hwnd, &mut rect) };
                view::print_client(&mut app, w as HDC, rect.right, rect.bottom);
                return 0;
            }
            WM_CLOSE => {
                app.checkpoint();
                unsafe { DestroyWindow(hwnd) };
                return 0;
            }
            WM_ENDSESSION if w != 0 => {
                app.checkpoint();
                return 0;
            }
            WM_ACTIVATE => {
                app.active(w & 0xffff != 0);
                return 0;
            }
            WM_TIMER if w == 1 => {
                app.tick();
                return 0;
            }
            WM_TIMER if w == view::NOTICE_TIMER => {
                unsafe { KillTimer(hwnd, view::NOTICE_TIMER) };
                if let Some(start) = app.status.fade_at {
                    let remaining = start.saturating_duration_since(std::time::Instant::now());
                    if remaining.is_zero() {
                        app.repaint();
                    } else {
                        // A queued timer can belong to the previous notice.
                        unsafe {
                            SetTimer(
                                hwnd,
                                view::NOTICE_TIMER,
                                remaining.as_millis() as u32 + 1,
                                None,
                            )
                        };
                    }
                }
                return 0;
            }
            WM_TIMER if w == view::FRAME_TIMER => {
                if unsafe { IsIconic(hwnd) } == 0 {
                    app.repaint();
                } else {
                    app.motion.stop(hwnd);
                }
                return 0;
            }
            WM_TIMECHANGE => {
                app.refresh_clock();
                return 0;
            }
            WM_SETTINGCHANGE => {
                app.motion.read_system_preference();
                app.repaint();
            }
            WM_DISPLAYCHANGE => {
                app.display_changed();
                return 0;
            }
            WM_DEVICECHANGE if w == DBT_DEVNODES_CHANGED as usize => {
                app.display_changed();
                return 1;
            }
            WM_SIZE => {
                if w == SIZE_MINIMIZED as usize {
                    app.draw_buffer.clear();
                    app.trim_game_backgrounds();
                    app.motion.stop(hwnd);
                } else {
                    app.reset_mouse();
                }
                app.repaint();
                return 0;
            }
            WM_KEYDOWN => {
                app.desktop_input();
                if w as u16 == VK_ESCAPE && app.layers.is_empty() {
                    app.input(Input::Menu);
                    return 0;
                }
                let keyboard = app.layers.last().is_some_and(|l| l.page == Page::Keyboard);
                if app
                    .layers
                    .last()
                    .is_some_and(|l| matches!(l.page, Page::Launch | Page::LaunchSteps))
                    && matches!(w as u16, VK_F2 | VK_F3)
                {
                    app.input(if w as u16 == VK_F2 {
                        Input::Favorite
                    } else {
                        Input::Details
                    });
                    return 0;
                }
                if let Some(input) = input_for(w as u16, keyboard) {
                    app.input(input);
                    return 0;
                }
            }
            WM_CHAR => {
                app.desktop_input();
                if let Some(ch) = char::from_u32(w as u32)
                    && app.text_input(ch)
                {
                    return 0;
                }
            }
            WM_MOUSEMOVE => {
                app.mouse_moved(l as i16 as i32, (l >> 16) as i16 as i32);
            }
            WM_MOUSEWHEEL | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONDOWN => {
                app.desktop_input();
            }
            WM_LBUTTONUP => {
                app.desktop_input();
                app.click(l as i16 as i32, (l >> 16) as i16 as i32);
                return 0;
            }
            covers::READY => {
                app.covers.receive();
                app.repaint();
                return 0;
            }
            app::IMPORT_DONE => {
                app.import_done(w != 0);
                return 0;
            }
            app::SCAN_DONE => {
                app.scan_done();
                return 0;
            }
            app::HIBERNATE_DONE => {
                app.hibernate_done();
                return 0;
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, message, w, l) }
}

struct ShellApartment;
impl ShellApartment {
    fn open() -> Result<Self, String> {
        let status = unsafe {
            CoInitializeEx(
                ptr::null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        };
        if status < 0 {
            Err(format!(
                "Windows no pudo iniciar los servicios del escritorio (0x{status:08X})."
            ))
        } else {
            Ok(Self)
        }
    }
}

impl Drop for ShellApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn input_for(key: u16, keyboard: bool) -> Option<Input> {
    Some(match key {
        VK_LEFT => Input::Left,
        VK_RIGHT => Input::Right,
        VK_UP => Input::Up,
        VK_DOWN => Input::Down,
        VK_RETURN if keyboard => Input::Favorite,
        VK_RETURN => Input::Accept,
        VK_SPACE if !keyboard => Input::Accept,
        VK_ESCAPE => Input::Back,
        VK_F1 => Input::Menu,
        VK_PRIOR => Input::PreviousTab,
        VK_NEXT => Input::NextTab,
        0x58 if !keyboard => Input::Details,
        0x59 if !keyboard => Input::Favorite,
        _ => return None,
    })
}
