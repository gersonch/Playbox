//! Virtual mouse for minimized Playbox windows. Shares the launcher's XInput sample.
mod notice;

use super::*;
use notice::Notice;
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint},
    UI::Input::KeyboardAndMouse::*,
};

const CHORD: u16 = XINPUT_GAMEPAD_BACK | XINPUT_GAMEPAD_START;
const HOLD: Duration = Duration::from_secs(2);
const SHOULDERS: u16 = XINPUT_GAMEPAD_LEFT_SHOULDER | XINPUT_GAMEPAD_RIGHT_SHOULDER;

#[derive(Default)]
pub(super) struct Mouse {
    enabled: bool,
    speed: i32,
    scroll: i32,
    vibration: bool,
    in_game: bool,
    slot: Option<u32>,
    active: bool,
    hold: Option<Instant>,
    wait_release: bool,
    previous: u16,
    shoulders: bool,
    last: Option<Instant>,
    fractions: [f32; 4],
    pressed: u16,
    checked: Option<(HWND, u32, bool)>,
    pulse: Option<(Instant, u8)>,
    notice: Notice,
}

impl Mouse {
    pub(super) fn new(db: &Db) -> Self {
        let speed = |key| db.setting(key).parse::<i32>().unwrap_or(5).clamp(1, 10);
        Self {
            enabled: db.setting("pad_mouse") != "0",
            speed: speed("pad_mouse_speed"),
            scroll: speed("pad_mouse_scroll"),
            vibration: db.setting("pad_mouse_vibration") != "0",
            in_game: db.setting("pad_mouse_in_game") == "1",
            notice: Notice::default(),
            ..Self::default()
        }
    }

    pub(super) fn choices(&self) -> Vec<Choice> {
        let toggle = |name: &str, enabled: bool, action| {
            Choice::new(
                name,
                if enabled { "Activado" } else { "Desactivado" },
                action,
            )
        };
        vec![
            toggle("Habilitar modo mouse", self.enabled, Action::MouseEnabled),
            Choice::new(
                "Sensibilidad del cursor",
                format!("‹   {} / 10   ›", self.speed),
                Action::MouseSpeed,
            ),
            Choice::new(
                "Velocidad del scroll",
                format!("‹   {} / 10   ›", self.scroll),
                Action::ScrollSpeed,
            ),
            toggle(
                "Vibración de confirmación",
                self.vibration,
                Action::MouseVibration,
            ),
            toggle(
                "Permitir modo mouse durante partidas",
                self.in_game,
                Action::MouseInGame,
            ),
        ]
    }

    pub(super) fn enabled_now(&self) -> bool {
        self.active
    }
    pub(super) fn busy(&self) -> bool {
        self.active || self.hold.is_some()
    }

    fn motor(&self, on: bool) {
        if let Some(slot) = self.slot {
            let vibration = XINPUT_VIBRATION {
                wLeftMotorSpeed: if on { 13500 } else { 0 },
                wRightMotorSpeed: if on { 20000 } else { 0 },
            };
            unsafe { XInputSetState(slot, &vibration) };
        }
    }

    fn vibrate(&mut self, now: Instant) {
        if self.vibration {
            self.motor(true);
            self.pulse = Some((
                now + Duration::from_millis(95),
                if self.active { 1 } else { 3 },
            ));
        }
    }

    fn feedback(&mut self, now: Instant) {
        self.notice.tick(now);
        if let Some((due, steps)) = self.pulse
            && now >= due
        {
            self.motor(steps == 2);
            self.pulse = (steps > 1).then_some((now + Duration::from_millis(95), steps - 1));
        }
    }

    fn stop(&mut self) {
        self.release_buttons();
        if self.pulse.take().is_some() {
            self.motor(false);
        }
        self.notice.hide();
        self.active = false;
        self.hold = None;
        self.wait_release = true;
        self.last = None;
        self.shoulders = false;
        self.checked = None;
        self.fractions = [0.; 4];
    }

    // Only release mouse buttons that Playbox pressed successfully.
    fn release_buttons(&mut self) {
        for (key, up) in [
            (XINPUT_GAMEPAD_A, MOUSEEVENTF_LEFTUP),
            (XINPUT_GAMEPAD_X, MOUSEEVENTF_RIGHTUP),
        ] {
            if self.pressed & key != 0 && send_mouse(up, 0) {
                self.pressed &= !key;
            }
        }
    }

    fn drive(&mut self, pad: XINPUT_GAMEPAD, now: Instant, shortcut: usize) {
        let dt = self
            .last
            .replace(now)
            .map_or(0., |t| (now - t).as_secs_f32().min(0.05));
        let buttons = pad.wButtons;
        let down = buttons & !self.previous;
        for (key, press, release, vk) in [
            (
                XINPUT_GAMEPAD_A,
                MOUSEEVENTF_LEFTDOWN,
                MOUSEEVENTF_LEFTUP,
                VK_LBUTTON,
            ),
            (
                XINPUT_GAMEPAD_X,
                MOUSEEVENTF_RIGHTDOWN,
                MOUSEEVENTF_RIGHTUP,
                VK_RBUTTON,
            ),
        ] {
            if down & key != 0
                && unsafe { GetAsyncKeyState(vk as i32) } >= 0
                && send_mouse(press, 0)
            {
                self.pressed |= key;
            } else if buttons & key == 0 && self.pressed & key != 0 && send_mouse(release, 0) {
                self.pressed &= !key;
            }
        }
        for (key, vk) in [(XINPUT_GAMEPAD_B, VK_ESCAPE), (XINPUT_GAMEPAD_Y, VK_RETURN)] {
            if down & key != 0 {
                tap(vk);
            }
        }
        // When both bumpers are the return shortcut, defer single presses until release.
        let mut navigation = down;
        if os::CHORDS[shortcut].1 == SHOULDERS {
            self.shoulders |= buttons & SHOULDERS == SHOULDERS;
            navigation = if self.shoulders {
                0
            } else {
                self.previous & !buttons
            };
            if buttons & SHOULDERS == 0 {
                self.shoulders = false;
            }
        }
        for (key, vk) in [
            (XINPUT_GAMEPAD_LEFT_SHOULDER, VK_BROWSER_BACK),
            (XINPUT_GAMEPAD_RIGHT_SHOULDER, VK_BROWSER_FORWARD),
        ] {
            if navigation & key != 0 {
                tap(vk);
            }
        }
        let (x, y) = stick(pad.sThumbLX, pad.sThumbLY);
        if x != 0. || y != 0. {
            let mut point = POINT::default();
            if unsafe { GetCursorPos(&mut point) } != 0 {
                let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
                let mut info = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                let height = if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
                    info.rcMonitor.bottom - info.rcMonitor.top
                } else {
                    1080
                };
                let factor = if pad.bLeftTrigger > 30 {
                    0.20
                } else if pad.bRightTrigger > 30 {
                    2.1
                } else {
                    1.
                };
                let scale = height as f32 * self.speed as f32 * 0.225 * dt * factor;
                let dx = whole(&mut self.fractions[0], x * scale);
                let dy = whole(&mut self.fractions[1], -y * scale);
                if dx != 0 || dy != 0 {
                    unsafe { SetCursorPos(point.x + dx, point.y + dy) };
                }
            }
        }
        let (sx, sy) = stick(pad.sThumbRX, pad.sThumbRY);
        for (axis, amount, flag) in [(2, sx, MOUSEEVENTF_HWHEEL), (3, sy, MOUSEEVENTF_WHEEL)] {
            if amount == 0. {
                self.fractions[axis] = 0.;
                continue;
            }
            let notches = whole(
                &mut self.fractions[axis],
                amount * dt * self.scroll as f32 * 2.5,
            );
            if notches != 0 {
                send_mouse(flag, notches * 120);
            }
        }
    }
}

impl App {
    pub(super) fn mouse_setting(&mut self, action: &Action, change: i32) {
        let mouse = &mut self.mouse;
        // A or a mouse click cycles through all values. D-pad stops at each end.
        let adjust = |v: i32| {
            if change == 0 {
                v % 10 + 1
            } else {
                (v + change).clamp(1, 10)
            }
        };
        let (key, value) = match action {
            Action::MouseSpeed => {
                mouse.speed = adjust(mouse.speed);
                ("pad_mouse_speed", mouse.speed)
            }
            Action::ScrollSpeed => {
                mouse.scroll = adjust(mouse.scroll);
                ("pad_mouse_scroll", mouse.scroll)
            }
            Action::MouseEnabled => {
                mouse.enabled = !mouse.enabled;
                ("pad_mouse", mouse.enabled as i32)
            }
            Action::MouseVibration => {
                mouse.vibration = !mouse.vibration;
                ("pad_mouse_vibration", mouse.vibration as i32)
            }
            Action::MouseInGame => {
                mouse.in_game = !mouse.in_game;
                ("pad_mouse_in_game", mouse.in_game as i32)
            }
            _ => return,
        };
        if let Err(error) = self.db.set(key, &value.to_string()) {
            self.status.set(error);
        }
    }

    pub fn reset_mouse(&mut self) {
        let was_active = self.mouse.active;
        self.mouse.stop();
        if was_active {
            self.update_timer();
        }
    }

    fn game_in_front(&mut self, hwnd: HWND) -> bool {
        if self.mouse.in_game {
            return false;
        }
        let Some(pid) = os::window_pid(hwnd) else {
            return false;
        };
        if let Some((window, process, blocked)) = self.mouse.checked
            && window == hwnd
            && process == pid
        {
            return blocked;
        }
        let blocked = self
            .running
            .as_ref()
            .is_some_and(|game| game.owns_window(hwnd))
            || os::process_path(pid).is_some_and(|path| {
                self.games.iter().any(|game| {
                    GameProcess::for_game(game).is_some_and(|target| target.accepts_path(&path))
                })
            });
        self.mouse.checked = Some((hwnd, pid, blocked));
        blocked
    }

    pub(super) fn mouse_tick(&mut self, foreground: HWND, menu: &mut Option<MenuPress>) {
        let Some((slot, pad)) = self.pad.current else {
            if self.mouse.slot.is_some() {
                self.mouse.stop();
                self.mouse.slot = None;
            }
            return;
        };
        let buttons = pad.wButtons;
        if self.mouse.slot != Some(slot) {
            self.mouse.stop();
            self.mouse.slot = Some(slot);
            self.mouse.previous = buttons;
        }
        if !self.mouse.enabled || self.active || unsafe { IsIconic(self.hwnd) } == 0 {
            if self.mouse.busy() || self.mouse.pulse.is_some() || self.mouse.pressed != 0 {
                self.mouse.stop();
            }
            self.mouse.wait_release = buttons & CHORD != 0;
            return;
        }
        // The default shortcut also uses Back + Start. Defer it until release
        // so the 450 ms shortcut cannot interrupt a two-second mouse gesture.
        let shared = os::CHORDS[self.shortcut].1 == CHORD;
        if shared && matches!(menu, Some(MenuPress::Shortcut)) {
            *menu = None;
        }
        if matches!(menu, Some(MenuPress::Guide | MenuPress::Shortcut)) {
            self.mouse.stop();
            return;
        }
        let now = Instant::now();
        self.mouse.feedback(now);
        let chord = buttons & CHORD;
        let holding = chord == CHORD && !self.mouse.wait_release;
        let blocked = (holding || self.mouse.active) && self.game_in_front(foreground);
        let mouse = &mut self.mouse;
        if blocked && mouse.active {
            mouse.stop();
            mouse.notice.show(notice::OFF, now);
            mouse.vibrate(now);
            return;
        }
        if holding {
            let start = *mouse.hold.get_or_insert(now);
            let elapsed = now - start;
            if elapsed >= HOLD {
                let turn_on = !mouse.active && !blocked;
                mouse.stop();
                mouse.active = turn_on;
                mouse.notice.show(
                    if blocked {
                        notice::BLOCKED
                    } else if turn_on {
                        notice::ON
                    } else {
                        notice::OFF
                    },
                    now,
                );
                if !blocked {
                    mouse.vibrate(now);
                }
            } else if !blocked {
                mouse
                    .notice
                    .progress(mouse.active, (elapsed.as_millis() / 20) as usize);
            }
        } else if let Some(start) = mouse.hold.take() {
            mouse.notice.hide();
            mouse.wait_release = true;
            mouse.checked = None;
            if shared && (Duration::from_millis(450)..HOLD).contains(&(now - start)) {
                mouse.stop();
                *menu = Some(MenuPress::Shortcut);
            }
        }
        if chord == 0 {
            mouse.wait_release = false;
        }
        if mouse.active && chord == 0 && !foreground.is_null() {
            mouse.drive(pad, now, self.shortcut);
        } else {
            mouse.release_buttons();
            mouse.last = None;
        }
        mouse.previous = buttons;
    }
}

impl Drop for Mouse {
    fn drop(&mut self) {
        self.stop();
    }
}

fn whole(fraction: &mut f32, delta: f32) -> i32 {
    *fraction += delta;
    let pixels = *fraction as i32;
    *fraction -= pixels as f32;
    pixels
}

fn stick(x: i16, y: i16) -> (f32, f32) {
    let (x, y) = (x as f32 / 32768., y as f32 / 32768.);
    let magnitude = x.hypot(y);
    if magnitude <= 0.24 {
        return (0., 0.);
    }
    let strength = ((magnitude.min(1.) - 0.24) / 0.76).powi(2);
    (x / magnitude * strength, y / magnitude * strength)
}

fn send_mouse(flags: MOUSE_EVENT_FLAGS, data: i32) -> bool {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                mouseData: data as u32,
                ..Default::default()
            },
        },
    };
    unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) == 1 }
}

fn tap(key: VIRTUAL_KEY) {
    if unsafe { GetAsyncKeyState(key as i32) } < 0 {
        return;
    }
    let inputs = [0, KEYEVENTF_KEYUP].map(|flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                dwFlags: flags,
                ..Default::default()
            },
        },
    });
    let size = size_of::<INPUT>() as i32;
    unsafe {
        if SendInput(2, inputs.as_ptr(), size) == 1 {
            SendInput(1, &inputs[1], size);
        }
    }
}
