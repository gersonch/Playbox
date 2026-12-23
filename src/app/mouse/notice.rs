//! Click-through feedback. The window exists only during the gesture or toast.
use crate::os::wide;
use std::{
    ptr,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::*,
};

pub(super) const ON: usize = 201;
pub(super) const OFF: usize = 202;
pub(super) const BLOCKED: usize = 203;

#[derive(Default)]
pub(super) struct Notice {
    window: HWND,
    until: Option<Instant>,
}

impl Notice {
    pub(super) fn hide(&mut self) {
        if !self.window.is_null() {
            unsafe {
                DestroyWindow(self.window);
            }
            self.window = ptr::null_mut();
        }
        self.until = None;
    }

    pub(super) fn tick(&mut self, now: Instant) {
        if let Some(until) = self.until {
            let ms = until.saturating_duration_since(now).as_millis();
            if ms == 0 {
                self.hide();
            } else if ms < 250 {
                unsafe {
                    SetLayeredWindowAttributes(self.window, 0, ms as u8, LWA_ALPHA);
                }
            }
        }
    }

    pub(super) fn progress(&mut self, active: bool, percent: usize) {
        self.until = None;
        self.draw(usize::from(active) * 100 + percent);
    }

    pub(super) fn show(&mut self, message: usize, now: Instant) {
        self.draw(message);
        self.until = Some(now + Duration::from_secs(3));
    }

    fn draw(&mut self, state: usize) {
        unsafe {
            if self.window.is_null() {
                let class = wide("PlayboxMouseFeedback");
                let instance = GetModuleHandleW(ptr::null());
                let wc = WNDCLASSW {
                    hInstance: instance,
                    lpfnWndProc: Some(proc),
                    lpszClassName: class.as_ptr(),
                    ..Default::default()
                };
                RegisterClassW(&wc);
                let mut point = POINT::default();
                GetCursorPos(&mut point);
                let mut info = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST), &mut info)
                    == 0
                {
                    return;
                }
                let area = info.rcWork;
                let h = ((area.bottom - area.top) / 12).clamp(74, 180);
                let w = (h * 5).min(area.right - area.left);
                let x = (area.left + area.right - w) / 2;
                let y = area.bottom - h - h / 2;
                self.window = CreateWindowExW(
                    WS_EX_TOOLWINDOW
                        | WS_EX_NOACTIVATE
                        | WS_EX_TOPMOST
                        | WS_EX_LAYERED
                        | WS_EX_TRANSPARENT,
                    class.as_ptr(),
                    ptr::null(),
                    WS_POPUP,
                    x,
                    y,
                    w,
                    h,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    instance,
                    ptr::null(),
                );
                if self.window.is_null() {
                    return;
                }
                let mask = CreateRoundRectRgn(0, 0, w + 1, h + 1, h / 3, h / 3);
                if !mask.is_null() && SetWindowRgn(self.window, mask, 0) == 0 {
                    DeleteObject(mask);
                }
            }
            SetWindowLongPtrW(self.window, GWLP_USERDATA, state as isize);
            SetLayeredWindowAttributes(self.window, 0, 249, LWA_ALPHA);
            if IsWindowVisible(self.window) == 0 {
                ShowWindow(self.window, SW_SHOWNOACTIVATE);
            }
            InvalidateRect(self.window, ptr::null(), 0);
        }
    }
}

unsafe extern "system" fn proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCHITTEST => HTTRANSPARENT as LRESULT,
            WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(window, &mut paint);
                let mut area = RECT::default();
                GetClientRect(window, &mut area);
                let state = GetWindowLongPtrW(window, GWLP_USERDATA) as usize;
                let h = area.bottom;
                let fill = |rect: RECT, color| {
                    let brush = CreateSolidBrush(color);
                    FillRect(dc, &rect, brush);
                    DeleteObject(brush);
                };
                fill(area, 0x20150f);
                SetBkMode(dc, TRANSPARENT as i32);
                let text = |s: &str, top, height, size: i32, color| {
                    let font = CreateFontW(
                        -size,
                        0,
                        0,
                        0,
                        500,
                        0,
                        0,
                        0,
                        1,
                        0,
                        0,
                        5,
                        0,
                        wide("Segoe UI").as_ptr(),
                    );
                    let old = SelectObject(dc, font);
                    SetTextColor(dc, color);
                    let mut rect = RECT {
                        top,
                        bottom: top + height,
                        ..area
                    };
                    DrawTextW(
                        dc,
                        wide(s).as_ptr(),
                        -1,
                        &mut rect,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                    SelectObject(dc, old);
                    DeleteObject(font);
                };
                let (title, detail) = match state {
                    ON => (
                        "Modo mouse activado",
                        "A   Clic      X   Clic derecho      B   Esc      Y   Enter",
                    ),
                    OFF => (
                        "Modo mouse desactivado",
                        "Select + Start    ·    Mantén 2 s para activar",
                    ),
                    BLOCKED => (
                        "Mouse bloqueado durante la partida",
                        "Puedes cambiarlo en Configuración → Mando",
                    ),
                    0..=99 => ("Activando modo mouse…", ""),
                    _ => ("Desactivando modo mouse…", ""),
                };
                text(title, h / 12, h / 2, h / 4, 0xffffff);
                if detail.is_empty() {
                    let mut bar = RECT {
                        left: h / 2,
                        top: h * 2 / 3,
                        right: area.right - h / 2,
                        bottom: h * 2 / 3 + h / 18,
                    };
                    fill(bar, 0x48362d);
                    bar.right = bar.left + (bar.right - bar.left) * (state % 100) as i32 / 100;
                    fill(bar, 0xffc6bb);
                } else {
                    text(detail, h / 2, h * 2 / 5, h / 5, 0xffd5cc);
                }
                EndPaint(window, &paint);
                0
            }
            _ => DefWindowProcW(window, msg, w, l),
        }
    }
}
