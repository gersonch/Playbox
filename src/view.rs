mod buffer;
mod cards;
mod collection;
mod cover_editor;
mod dialogs;
mod home;
mod keyboard;
mod launch;
mod playtime;
mod settings;

use self::{
    cards::{collection_card, game_card, placeholder},
    collection::collection_grid,
    cover_editor::cover_editor,
    dialogs::modal,
    home::library,
    keyboard::keyboard,
    launch::launch_screen,
    playtime::{playtime_labels, weekly_chart},
};
use crate::{
    app::{App, Choice, HeaderIcon, Hit, MenuIcon, Page, Status, note_label},
    covers::{Cover, Crop},
    db::Game,
    duration,
    os::Battery,
    stores::Store,
};
pub(crate) use buffer::BackBuffer;
use std::{
    mem::size_of,
    ptr,
    sync::OnceLock,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::{
        KillTimer, SPI_GETCLIENTAREAANIMATION, SetTimer, SystemParametersInfoW,
    },
};

type Color = u32;
const fn rgb(r: u8, g: u8, b: u8) -> Color {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}
const BG: Color = rgb(8, 10, 24);
const LINE: Color = rgb(52, 63, 100);
const LIGHT: Color = rgb(243, 244, 255);
const WHITE: Color = rgb(255, 255, 255);
const MUTED: Color = rgb(173, 182, 213);
const ACCENT: Color = rgb(187, 192, 255);
// Approved Indigo Suave surfaces used by the home screen and settings.
const DIALOG_CORNERS: i32 = 12;
const CONTROL_CORNERS: i32 = 8;
const ROW_CORNERS: i32 = 6;
const INDIGO_PANEL: Color = rgb(21, 27, 53);
const INDIGO_CONTROL: Color = rgb(32, 39, 67);
const INDIGO_EDGE: Color = rgb(82, 90, 130);
const INDIGO_ACCENT: Color = rgb(201, 202, 255);
const INDIGO_MUTED: Color = rgb(201, 205, 235);
const FOCUS: Color = rgb(219, 227, 255);
static WALLPAPER: OnceLock<Option<Cover>> = OnceLock::new();
static PLAYBOX_LOGO: OnceLock<Option<(isize, isize, i32, i32)>> = OnceLock::new();
static EDGE_VIGNETTE: OnceLock<Option<(isize, isize)>> = OnceLock::new();
pub const FRAME_TIMER: usize = 2;
pub const NOTICE_TIMER: usize = 3;
const NOTICE_HOLD: Duration = Duration::from_secs(5);
const NOTICE_FADE: Duration = Duration::from_millis(320);
const MOTION_TIME: Duration = Duration::from_millis(230);
const BACKGROUND_TIME: Duration = Duration::from_millis(340);

#[derive(Clone, Copy, PartialEq, Eq)]
enum RailFocus {
    Header,
    Cards,
    Detail,
}

impl RailFocus {
    fn offset(self) -> f32 {
        match self {
            Self::Header => -1.,
            Self::Cards => 0.,
            Self::Detail => 1.,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Scene {
    game: Option<i64>,
    position: usize,
    actions: RailFocus,
    panel: Option<(Page, usize, Option<MenuIcon>)>,
}

pub struct Motion {
    enabled: bool,
    timer_ms: u32,
    previous: Option<Scene>,
    game_started: Option<Instant>,
    panel_started: Option<Instant>,
    focus_started: Option<Instant>,
    ring: Option<MovingRing>,
    rail_started: Option<Instant>,
    rail_from: f32,
    actions_started: Option<Instant>,
    actions_from: f32,
    direction: i32,
    background_key: Option<String>,
    background_started: Option<Instant>,
}

#[derive(Clone, Copy)]
struct Frame {
    game: f32,
    panel: f32,
    focus: f32,
    rail: f32,
    actions: f32,
    direction: i32,
    active: bool,
}

impl Frame {
    fn lift(self) -> i32 {
        ((1.0 - self.panel) * 12.0).round() as i32
    }
}

impl Motion {
    pub fn new() -> Self {
        let mut state = Self {
            enabled: true,
            timer_ms: 0,
            previous: None,
            game_started: None,
            panel_started: None,
            focus_started: None,
            ring: None,
            rail_started: None,
            rail_from: 0.0,
            actions_started: None,
            actions_from: 0.0,
            direction: 1,
            background_key: None,
            background_started: None,
        };
        state.read_system_preference();
        state
    }

    pub fn read_system_preference(&mut self) {
        let mut enabled = 1i32;
        let known = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&mut enabled as *mut i32).cast(),
                0,
            )
        };
        self.enabled = known == 0 || enabled != 0;
    }

    pub fn stop(&mut self, hwnd: HWND) {
        self.set_timer(hwnd, 0);
        self.game_started = None;
        self.panel_started = None;
        self.focus_started = None;
        self.ring = None;
        self.rail_started = None;
        self.actions_started = None;
    }

    fn set_timer(&mut self, hwnd: HWND, interval: u32) {
        if hwnd.is_null() || interval == self.timer_ms {
            return;
        }
        if interval != 0 {
            if unsafe { SetTimer(hwnd, FRAME_TIMER, interval, None) } != 0 {
                self.timer_ms = interval;
            }
        } else {
            unsafe { KillTimer(hwnd, FRAME_TIMER) };
            self.timer_ms = 0;
        }
    }

    fn sample(&mut self, scene: Scene, now: Instant) -> Frame {
        if self.enabled
            && let Some(previous) = self.previous
        {
            if previous.position != scene.position {
                let blend = progress(self.rail_started, now);
                self.rail_from += (previous.position as f32 - self.rail_from) * blend;
                self.rail_started = Some(now);
            }
            if previous.game != scene.game {
                self.direction = if scene.position >= previous.position {
                    1
                } else {
                    -1
                };
                self.game_started = Some(now);
            }
            if previous.actions != scene.actions {
                let amount = progress(self.actions_started, now);
                let current = previous.actions.offset();
                self.actions_from += (current - self.actions_from) * amount;
                self.actions_started = Some(now);
            }
            if previous.panel.map(|p| p.0) != scene.panel.map(|p| p.0) {
                self.panel_started = scene.panel.map(|_| now);
                self.focus_started = None;
                self.ring = None;
            } else if previous.panel != scene.panel {
                self.focus_started = Some(now);
            }
        } else if self.previous.is_none() || !self.enabled {
            self.rail_from = scene.position as f32;
            self.rail_started = None;
        }
        self.previous = Some(scene);
        let phase = |start| {
            if self.enabled {
                progress(start, now)
            } else {
                1.0
            }
        };
        let game = phase(self.game_started);
        let panel = phase(self.panel_started);
        let focus = phase(self.focus_started);
        let rail_progress = phase(self.rail_started);
        let rail = self.rail_from + (scene.position as f32 - self.rail_from) * rail_progress;
        let actions_progress = phase(self.actions_started);
        let actions_target = scene.actions.offset();
        let actions = self.actions_from + (actions_target - self.actions_from) * actions_progress;
        Frame {
            game,
            panel,
            focus,
            rail,
            actions,
            direction: self.direction,
            active: game < 1.0
                || panel < 1.0
                || focus < 1.0
                || rail_progress < 1.0
                || actions_progress < 1.0,
        }
    }

    fn focus_ring(&mut self, target: Option<(Hit, Ring)>, now: Instant) -> Option<(Ring, bool)> {
        let Some((hit, destination)) = target else {
            self.ring = None;
            return None;
        };
        let ring = self.ring.get_or_insert(MovingRing {
            hit,
            from: destination,
            shown: destination,
            started: None,
        });
        // Use the last painted outline when a second press interrupts a move.
        // The destination can itself move as the carousel scrolls or a panel opens.
        if ring.hit != hit {
            ring.hit = hit;
            ring.from = ring.shown;
            ring.started = Some(now);
        }
        if !self.enabled {
            ring.started = None;
        }
        let t = progress(ring.started, now);
        ring.shown = ring.from.interpolate(destination, t);
        Some((ring.shown, t < 1.0))
    }

    fn notice_opacity(&self, hwnd: HWND, status: &mut Status, visible: bool, now: Instant) -> u8 {
        if status.text.is_empty() {
            return 0;
        }
        let Some(start) = status.fade_at else {
            if !visible {
                return 0;
            }
            status.fade_at = Some(now + NOTICE_HOLD);
            unsafe { SetTimer(hwnd, NOTICE_TIMER, NOTICE_HOLD.as_millis() as u32, None) };
            return 255;
        };
        if now < start {
            return 255;
        }
        let elapsed = now.duration_since(start);
        if !self.enabled || elapsed >= NOTICE_FADE {
            status.clear();
            return 0;
        }
        let t = elapsed.as_secs_f32() / NOTICE_FADE.as_secs_f32();
        (255.0 * (1.0 - t * t * (3.0 - 2.0 * t)))
            .round()
            .clamp(1.0, 254.0) as u8
    }

    fn background_frame(&mut self, key: &str, now: Instant) -> (f32, bool) {
        if self.background_key.as_deref() != Some(key) {
            self.background_started =
                (self.enabled && self.background_key.is_some()).then_some(now);
            self.background_key = Some(key.to_owned());
        }
        if !self.enabled {
            self.background_started = None;
        }
        let Some(started) = self.background_started else {
            return (1.0, false);
        };
        let linear = (now.saturating_duration_since(started).as_secs_f32()
            / BACKGROUND_TIME.as_secs_f32())
        .min(1.0);
        let amount = 1.0 - (1.0 - linear).powi(3);
        if amount >= 1.0 {
            self.background_started = None;
            return (1.0, false);
        }
        (amount, true)
    }
}

fn progress(start: Option<Instant>, now: Instant) -> f32 {
    let Some(start) = start else {
        return 1.0;
    };
    let linear =
        (now.saturating_duration_since(start).as_secs_f32() / MOTION_TIME.as_secs_f32()).min(1.0);
    1.0 - (1.0 - linear).powi(3)
}

fn mix(from: Color, to: Color, fraction: f32) -> Color {
    let channel = |shift| {
        let a = ((from >> shift) & 255u32) as f32;
        let b = ((to >> shift) & 255u32) as f32;
        (a + (b - a) * fraction).round() as u8
    };
    rgb(channel(0), channel(8), channel(16))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

fn r(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}
impl Rect {
    fn inset(self, pad: i32) -> Self {
        r(
            self.x + pad,
            self.y + pad,
            self.w - 2 * pad,
            self.h - 2 * pad,
        )
    }

    fn fit(self, width: i32, height: i32) -> Self {
        let (w, h) = if self.w * height <= self.h * width {
            (self.w, (self.w * height / width).max(1))
        } else {
            ((self.h * width / height).max(1), self.h)
        };
        r(self.x + (self.w - w) / 2, self.y + (self.h - h) / 2, w, h)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ring {
    area: Rect,
    diameter: i32,
}

struct MovingRing {
    hit: Hit,
    from: Ring,
    shown: Ring,
    started: Option<Instant>,
}

impl Ring {
    fn interpolate(self, to: Self, t: f32) -> Self {
        let lerp = |a: i32, b: i32| a + ((b - a) as f32 * t).round() as i32;
        Self {
            area: r(
                lerp(self.area.x, to.area.x),
                lerp(self.area.y, to.area.y),
                lerp(self.area.w, to.area.w),
                lerp(self.area.h, to.area.h),
            ),
            diameter: lerp(self.diameter, to.diameter),
        }
    }
}

// Draw in a 24-unit square and smooth each edge over one physical pixel.
fn gear_alpha(x: i32, y: i32, size: i32) -> u8 {
    let unit = 24.0 / size as f32;
    let coord = |v: i32| ((v as f32 + 0.5) * unit - 12.0).abs();
    let (x, y) = (coord(x), coord(y));
    let radius = (x * x + y * y).sqrt();
    // Fold the eight teeth onto the nearest horizontal, vertical or diagonal axis.
    let (along, across) = if x.min(y) > x.max(y) * (std::f32::consts::SQRT_2 - 1.0) {
        let diagonal = std::f32::consts::FRAC_1_SQRT_2;
        ((x + y) * diagonal, (x - y).abs() * diagonal)
    } else {
        (x.max(y), x.min(y))
    };
    let tip = along - 11.1;
    let side = across - (1.15 + 0.32 * (11.1 - along));
    let corner = (tip.max(0.0).powi(2) + side.max(0.0).powi(2)).sqrt();
    let tooth = 0.6 - corner - tip.max(side).min(0.0);
    let ring = (9.0 - radius).max(tooth).min(radius - 4.75);
    (255.0 * (0.5 + ring / unit).clamp(0.0, 1.0)).round() as u8
}

// Mirror the upper half of each glyph. Distances are in a 24-unit square,
// with a one-pixel antialiasing ramp at the actual display scale.
fn header_alpha(icon: HeaderIcon, x: i32, y: i32, size: i32) -> u8 {
    let unit = 24.0 / size as f32;
    let px = (x as f32 + 0.5) * unit;
    let py = ((y as f32 + 0.5) * unit - 12.0).abs();
    let line = |ax: f32, ay: f32, bx: f32, by: f32| {
        let (dx, dy) = (bx - ax, by - ay);
        let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        ((px - ax - t * dx).powi(2) + (py - ay - t * dy).powi(2)).sqrt()
    };
    let (distance, half_width) = match icon {
        HeaderIcon::Progress => return 0,
        HeaderIcon::Menu => return gear_alpha(x, y, size),
        HeaderIcon::Bluetooth => {
            let shape = line(12.0, 0.0, 12.0, 10.0)
                .min(line(12.0, 10.0, 17.2, 5.0))
                .min(line(17.2, 5.0, 12.0, 0.0))
                .min(line(12.0, 0.0, 6.5, 5.3));
            (shape, 1.12)
        }
        HeaderIcon::Audio => {
            let speaker = line(1.6, 0.0, 1.6, 3.0)
                .min(line(1.6, 3.0, 5.3, 3.0))
                .min(line(5.3, 3.0, 10.0, 7.2))
                .min(line(10.0, 7.2, 10.0, 0.0));
            let dx = px - 11.3;
            let radius = (dx * dx + py * py).sqrt();
            let wave = |r: f32| {
                if dx >= py {
                    (radius - r).abs()
                } else {
                    let end = r * std::f32::consts::FRAC_1_SQRT_2;
                    ((dx - end).powi(2) + (py - end).powi(2)).sqrt()
                }
            };
            (speaker.min(wave(3.5)).min(wave(7.1)).min(wave(10.7)), 0.8)
        }
    };
    (255.0 * (0.5 + (half_width - distance) / unit).clamp(0.0, 1.0)).round() as u8
}

// Signed distance to a rounded rectangle, centered at the origin.
fn rounded_box(x: f32, y: f32, w: f32, h: f32, radius: f32) -> f32 {
    let dx = x.abs() - w * 0.5 + radius;
    let dy = y.abs() - h * 0.5 + radius;
    (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt() + dx.max(dy).min(0.0) - radius
}

fn desk_icon(x: f32, y: f32) -> f32 {
    if x > 32.0 {
        let x = x - 40.0;
        let mouse = rounded_box(x, y, 11.5, 18.0, 5.6).abs() - 0.85;
        return mouse.min(rounded_box(x, y + 4.0, 1.8, 4.5, 0.9));
    }
    let x = x - 15.5;
    let keyboard = rounded_box(x, y, 28.0, 17.0, 2.4).abs() - 0.85;
    let col = (x / 4.0).round().clamp(-2.0, 2.0);
    let keys = rounded_box(x - col * 4.0, (y + 2.0).abs() - 2.0, 2.1, 2.0, 0.4);
    keyboard
        .min(keys)
        .min(rounded_box(x, y - 4.2, 14.0, 1.9, 0.8))
}

fn gamepad_icon(x: f32, y: f32) -> f32 {
    let side = x.abs();
    let body = rounded_box(x, y + 1.8, 27.0, 14.6, 6.4);
    let grip = rounded_box(side - 10.1 - y * 0.18, y - 2.0, 7.6, 15.6, 3.8);
    let cross = rounded_box(x + 7.2, y + 1.8, 7.2, 2.0, 0.5).min(rounded_box(
        x + 7.2,
        y + 1.8,
        2.0,
        7.2,
        0.5,
    ));
    let a = (x - 7.1).abs();
    let b = (y + 1.8).abs();
    let buttons = ((a.max(b) - 2.6).powi(2) + a.min(b).powi(2)).sqrt() - 1.2;
    body.min(grip).max(-cross).max(-buttons)
}

// Premultiplied BGRA for AlphaBlend. Normalize both axes so even a wide
// menu row has a diagonal highlight. Only shade the rounded perimeter.
fn ring_pixels(pixels: &mut [u32], width: usize, radius: f32, stroke: f32) {
    let height = pixels.len() / width;
    let band = (radius.max(stroke) + 1.0).ceil() as usize;
    let edge = band.min(width / 2);
    let dark = rgb(63, 76, 109);
    pixels.fill(0);
    for (y, row) in pixels.chunks_exact_mut(width).enumerate() {
        let dy = y.min(height - 1 - y) as f32 + 0.5;
        let shade = |x: usize, pixel: &mut u32| {
            let dx = x.min(width - 1 - x) as f32 + 0.5;
            let depth = if dx < radius && dy < radius {
                radius - ((radius - dx).powi(2) + (radius - dy).powi(2)).sqrt()
            } else {
                dx.min(dy)
            };
            let coverage = (0.5 + depth.min(stroke - depth)).clamp(0.0, 1.0);
            if coverage == 0.0 {
                return;
            }
            let t = 0.5 * ((x as f32 + 0.5) / width as f32 + (y as f32 + 0.5) / height as f32);
            let tint = mix(WHITE, dark, t * t * (3.0 - 2.0 * t));
            let alpha = (coverage * 255.0).round() as u32;
            let channel = |shift: u32| (((tint >> shift) & 255) * alpha + 127) / 255;
            *pixel = alpha << 24 | channel(0) << 16 | channel(8) << 8 | channel(16);
        };
        if dy <= band as f32 {
            for (x, pixel) in row.iter_mut().enumerate() {
                shade(x, pixel);
            }
        } else {
            for x in 0..edge {
                shade(x, &mut row[x]);
                shade(width - 1 - x, &mut row[width - 1 - x]);
            }
        }
    }
}

struct Canvas {
    dc: HDC,
    scale: f64,
    w: i32,
    h: i32,
    big: bool,
    motion: Frame,
    focus: Option<(Hit, Ring)>,
    fonts: Vec<(i32, i32, HFONT)>,
}

impl Drop for Canvas {
    fn drop(&mut self) {
        for &(_, _, font) in &self.fonts {
            unsafe { DeleteObject(font) };
        }
    }
}

impl Canvas {
    fn px(&self, units: i32) -> i32 {
        (f64::from(units) * self.scale).round() as i32
    }

    fn rect(&self, area: Rect) -> RECT {
        RECT {
            left: self.px(area.x),
            top: self.px(area.y),
            right: self.px(area.x + area.w),
            bottom: self.px(area.y + area.h),
        }
    }

    fn fill(&self, area: Rect, color: Color) {
        unsafe {
            let fill = CreateSolidBrush(color);
            FillRect(self.dc, &self.rect(area), fill);
            DeleteObject(fill);
        }
    }

    fn tile(&self, area: Rect, radius: i32, fill: Color, stroke: Color, width: i32) {
        let rect = self.rect(area);
        unsafe {
            let brush = CreateSolidBrush(fill);
            let pen = CreatePen(PS_SOLID, self.px(width).max(1), stroke);
            let previous_brush = SelectObject(self.dc, brush);
            let previous_pen = SelectObject(self.dc, pen);
            RoundRect(
                self.dc,
                rect.left,
                rect.top,
                rect.right,
                rect.bottom,
                self.px(radius),
                self.px(radius),
            );
            SelectObject(self.dc, previous_pen);
            SelectObject(self.dc, previous_brush);
            DeleteObject(brush);
            DeleteObject(pen);
        }
    }

    fn outline(&self, area: Rect, radius: i32, color: Color, width: i32) {
        let rect = self.rect(area);
        unsafe {
            let pen = CreatePen(PS_SOLID, self.px(width).max(1), color);
            let old_pen = SelectObject(self.dc, pen);
            let old_brush = SelectObject(self.dc, GetStockObject(HOLLOW_BRUSH));
            RoundRect(
                self.dc,
                rect.left,
                rect.top,
                rect.right,
                rect.bottom,
                self.px(radius),
                self.px(radius),
            );
            SelectObject(self.dc, old_brush);
            SelectObject(self.dc, old_pen);
            DeleteObject(pen);
        }
    }

    fn veil_rounded(&self, area: Rect, color: Color, opacity: u8, radius: i32) {
        let state = unsafe { SaveDC(self.dc) };
        if state == 0 {
            return;
        }
        let rect = self.rect(area);
        let region = unsafe {
            CreateRoundRectRgn(
                rect.left,
                rect.top,
                rect.right,
                rect.bottom,
                self.px(radius),
                self.px(radius),
            )
        };
        if !region.is_null() {
            unsafe { ExtSelectClipRgn(self.dc, region, RGN_AND) };
            self.veil(area, color, opacity);
            unsafe { DeleteObject(region) };
        }
        unsafe { RestoreDC(self.dc, state) };
    }

    fn dot(&self, area: Rect, color: Color) {
        let rect = self.rect(area);
        unsafe {
            let brush = CreateSolidBrush(color);
            let pen = CreatePen(PS_SOLID, 1, color);
            let old_brush = SelectObject(self.dc, brush);
            let old_pen = SelectObject(self.dc, pen);
            Ellipse(self.dc, rect.left, rect.top, rect.right, rect.bottom);
            SelectObject(self.dc, old_pen);
            SelectObject(self.dc, old_brush);
            DeleteObject(pen);
            DeleteObject(brush);
        }
    }

    fn header_icon(&self, area: Rect, icon: HeaderIcon) {
        let dest = self.rect(area);
        let size = self.px(24).max(1);
        let x = (dest.left + dest.right - size) / 2;
        let y = (dest.top + dest.bottom - size) / 2;
        self.blend_pixels(x, y, size, size, |pixels| {
            for (i, pixel) in pixels.iter_mut().enumerate() {
                let alpha = header_alpha(icon, i as i32 % size, i as i32 / size, size);
                *pixel = u32::from(alpha) * 0x01010101;
            }
        });
    }

    fn input_indicator(&mut self, right: i32, battery: Option<Battery>) {
        let width = if battery.is_some() { 68 } else { 48 };
        let left = right - width;
        let (w, h) = (self.px(width), self.px(24));
        let unit = 1.0 / self.scale as f32;
        self.blend_pixels(self.px(left), self.px(40) - h / 2, w, h, |pixels| {
            for (i, pixel) in pixels.iter_mut().enumerate() {
                let x = ((i as i32 % w) as f32 + 0.5) * unit;
                let y = ((i as i32 / w) as f32 + 0.5 - h as f32 * 0.5) * unit;
                let distance = match battery {
                    None => desk_icon(x, y),
                    Some(_) if x < 34.0 => gamepad_icon(x - 16.0, y),
                    Some(Battery::Wired) => {
                        let dx = (x - 54.0).abs();
                        let pins = rounded_box(dx - 3.2, y + 6.3, 2.0, 5.6, 0.8);
                        let plug = rounded_box(dx, y, 12.0, 9.0, 2.6);
                        pins.min(plug).min(rounded_box(dx, y - 6.4, 2.4, 6.6, 1.0))
                    }
                    Some(level) => {
                        let body = rounded_box(x - 53.0, y, 22.5, 12.5, 2.0).abs() - 0.8;
                        let cap = rounded_box(x - 66.5, y, 1.8, 5.0, 0.8);
                        let mut d = body.min(cap);
                        if let Battery::Bars(n) = level {
                            for bar in 0..n {
                                d = d.min(rounded_box(
                                    x - 47.0 - f32::from(bar) * 6.0,
                                    y,
                                    4.7,
                                    8.0,
                                    0.6,
                                ));
                            }
                        }
                        d
                    }
                };
                let alpha = (255.0 * (0.5 - distance / unit).clamp(0.0, 1.0)).round() as u32;
                *pixel = alpha * 0x01010101;
            }
        });
        if battery == Some(Battery::Unknown) {
            self.text(r(left + 43, 31, 20, 18), "?", 13, true, WHITE, DT_CENTER);
        }
    }

    fn focus_on(&mut self, hit: Hit, area: Rect, diameter: i32) {
        self.focus = Some((hit, Ring { area, diameter }));
    }

    fn draw_ring(&self, ring: Ring) {
        let bounds = self.rect(ring.area);
        let stroke = self.px(2).max(2);
        let pad = stroke / 2;
        let w = bounds.right - bounds.left + 2 * pad;
        let h = bounds.bottom - bounds.top + 2 * pad;
        let radius = (self.px(ring.diameter) + 2 * pad).min(w).min(h) as f32 * 0.5;
        self.blend_pixels(bounds.left - pad, bounds.top - pad, w, h, |pixels| {
            ring_pixels(pixels, w as usize, radius, stroke as f32);
        });
    }

    fn blend_pixels(&self, x: i32, y: i32, w: i32, h: i32, draw: impl FnOnce(&mut [u32])) {
        if w <= 0 || h <= 0 {
            return;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let source = CreateCompatibleDC(self.dc);
            if source.is_null() {
                return;
            }
            let mut bits = ptr::null_mut();
            let bitmap =
                CreateDIBSection(source, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
            if !bitmap.is_null() && !bits.is_null() {
                draw(std::slice::from_raw_parts_mut(
                    bits.cast::<u32>(),
                    w as usize * h as usize,
                ));
                let old = SelectObject(source, bitmap);
                GdiAlphaBlend(
                    self.dc,
                    x,
                    y,
                    w,
                    h,
                    source,
                    0,
                    0,
                    w,
                    h,
                    BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: 255,
                        AlphaFormat: AC_SRC_ALPHA as u8,
                    },
                );
                SelectObject(source, old);
            }
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
            DeleteDC(source);
        }
    }

    fn veil(&self, area: Rect, color: Color, opacity: u8) {
        if opacity == 0 {
            return;
        }
        let dest = self.rect(area);
        unsafe {
            let source = CreateCompatibleDC(self.dc);
            if source.is_null() {
                return;
            }
            let pixel = CreateCompatibleBitmap(self.dc, 1, 1);
            if !pixel.is_null() {
                let old = SelectObject(source, pixel);
                SetPixelV(source, 0, 0, color);
                GdiAlphaBlend(
                    self.dc,
                    dest.left,
                    dest.top,
                    dest.right - dest.left,
                    dest.bottom - dest.top,
                    source,
                    0,
                    0,
                    1,
                    1,
                    BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: opacity,
                        AlphaFormat: 0,
                    },
                );
                SelectObject(source, old);
                DeleteObject(pixel);
            }
            DeleteDC(source);
        }
    }

    fn notice(&mut self, area: Rect, message: &str, opacity: u8) {
        let draw = |c: &mut Self| {
            c.tile(area, CONTROL_CORNERS, INDIGO_PANEL, INDIGO_EDGE, 1);
            c.text(
                r(area.x + 15, area.y, area.w - 29, area.h),
                message,
                15,
                false,
                LIGHT,
                DT_RIGHT,
            );
        };
        if opacity == 255 {
            draw(self);
            return;
        }
        // Fade the whole bubble, including text and outline, against the current frame.
        let box_px = self.rect(area.inset(-2));
        let (x, y) = (box_px.left, box_px.top);
        let (w, h) = (box_px.right - x, box_px.bottom - y);
        unsafe {
            let saved = CreateCompatibleDC(self.dc);
            if saved.is_null() {
                return;
            }
            let bitmap = CreateCompatibleBitmap(self.dc, w, h);
            if !bitmap.is_null() {
                let old = SelectObject(saved, bitmap);
                if BitBlt(saved, 0, 0, w, h, self.dc, x, y, SRCCOPY) != 0 {
                    draw(self);
                    GdiAlphaBlend(
                        self.dc,
                        x,
                        y,
                        w,
                        h,
                        saved,
                        0,
                        0,
                        w,
                        h,
                        BLENDFUNCTION {
                            BlendOp: AC_SRC_OVER as u8,
                            BlendFlags: 0,
                            SourceConstantAlpha: 255 - opacity,
                            AlphaFormat: 0,
                        },
                    );
                }
                SelectObject(saved, old);
                DeleteObject(bitmap);
            }
            DeleteDC(saved);
        }
    }

    fn edge_vignette(&self, area: Rect) {
        const HEIGHT: i32 = 256;
        let Some((dc, _bitmap)) = EDGE_VIGNETTE.get_or_init(|| unsafe {
            let dc = CreateCompatibleDC(self.dc);
            if dc.is_null() {
                return None;
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: 1,
                    biHeight: -HEIGHT,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut pixels = ptr::null_mut();
            let bitmap =
                CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, ptr::null_mut(), 0);
            if bitmap.is_null() || pixels.is_null() {
                if !bitmap.is_null() {
                    DeleteObject(bitmap);
                }
                DeleteDC(dc);
                return None;
            }
            let mut gradient = [0u8; HEIGHT as usize * 4];
            for y in 0..HEIGHT {
                let top = (1.0 - y as f32 / 76.0).clamp(0.0, 1.0);
                let bottom = (1.0 - (HEIGHT - 1 - y) as f32 / 84.0).clamp(0.0, 1.0);
                let alpha = (196.0 * top.max(bottom)).round() as u8;
                let index = (y * 4) as usize;
                gradient[index..index + 4].copy_from_slice(&[0, 0, 0, alpha]);
            }
            ptr::copy_nonoverlapping(gradient.as_ptr(), pixels.cast(), gradient.len());
            SelectObject(dc, bitmap);
            Some((dc as isize, bitmap as isize))
        }) else {
            return;
        };
        unsafe {
            let dest = self.rect(area);
            GdiAlphaBlend(
                self.dc,
                dest.left,
                dest.top,
                dest.right - dest.left,
                dest.bottom - dest.top,
                *dc as _,
                0,
                0,
                1,
                HEIGHT,
                BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                },
            );
        }
    }

    fn gradient(&self, area: Rect, diameter: i32, top: Color, bottom: Color) {
        let rect = self.rect(area);
        let vertex = |x, y, tint: Color| TRIVERTEX {
            x,
            y,
            Red: ((tint & 255) as u16) << 8,
            Green: (((tint >> 8) & 255) as u16) << 8,
            Blue: (((tint >> 16) & 255) as u16) << 8,
            Alpha: 0,
        };
        let points = [
            vertex(rect.left, rect.top, top),
            vertex(rect.right, rect.bottom, bottom),
        ];
        let mesh = GRADIENT_RECT {
            UpperLeft: 0,
            LowerRight: 1,
        };
        unsafe {
            let state = SaveDC(self.dc);
            if state == 0 {
                return;
            }
            let curve = self.px(diameter);
            let clip =
                CreateRoundRectRgn(rect.left, rect.top, rect.right, rect.bottom, curve, curve);
            if !clip.is_null() {
                ExtSelectClipRgn(self.dc, clip, RGN_AND);
                GdiGradientFill(
                    self.dc,
                    points.as_ptr(),
                    2,
                    (&mesh as *const GRADIENT_RECT).cast(),
                    1,
                    GRADIENT_FILL_RECT_V,
                );
                DeleteObject(clip);
            }
            RestoreDC(self.dc, state);
        }
    }

    fn stroke(&self, points: &[(i32, i32)], color: Color, width: i32) {
        let points: Vec<POINT> = points
            .iter()
            .map(|&(x, y)| POINT {
                x: self.px(x),
                y: self.px(y),
            })
            .collect();
        unsafe {
            let pen = CreatePen(PS_SOLID, self.px(width).max(1), color);
            let old = SelectObject(self.dc, pen);
            Polyline(self.dc, points.as_ptr(), points.len() as i32);
            SelectObject(self.dc, old);
            DeleteObject(pen);
        }
    }

    fn text(
        &mut self,
        area: Rect,
        text: &str,
        size: i32,
        bold: bool,
        color: Color,
        alignment: u32,
    ) {
        self.text_weight(
            area,
            text,
            size,
            if bold { 600 } else { 400 },
            color,
            alignment,
        );
    }

    fn title(&mut self, area: Rect, text: &str, size: i32) {
        self.text_weight(area, text, size, 300, LIGHT, DT_LEFT);
    }

    fn text_weight(
        &mut self,
        area: Rect,
        text: &str,
        size: i32,
        weight: i32,
        color: Color,
        alignment: u32,
    ) {
        if text.is_empty() || area.w <= 0 || area.h <= 0 {
            return;
        }
        let compact = if size <= 26 {
            (size - 2).max(11)
        } else {
            size * 85 / 100
        };
        let size = if self.big && size <= 26 {
            compact + 4
        } else {
            compact
        };
        let font = if let Some(&(_, _, font)) = self
            .fonts
            .iter()
            .find(|&&(n, w, _)| n == size && w == weight)
        {
            font
        } else {
            let face = crate::os::wide(if weight == 300 {
                "Segoe UI Light"
            } else {
                "Segoe UI"
            });
            let font = unsafe {
                CreateFontW(
                    -self.px(size).max(1),
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    OUT_DEFAULT_PRECIS as u32,
                    CLIP_DEFAULT_PRECIS as u32,
                    CLEARTYPE_QUALITY as u32,
                    0,
                    face.as_ptr(),
                )
            };
            self.fonts.push((size, weight, font));
            font
        };
        let text = crate::os::wide(text);
        let mut rect = self.rect(area);
        unsafe {
            let old = SelectObject(self.dc, font);
            SetBkMode(self.dc, TRANSPARENT as i32);
            SetTextColor(self.dc, color);
            DrawTextW(
                self.dc,
                text.as_ptr(),
                -1,
                &mut rect,
                DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | alignment,
            );
            SelectObject(self.dc, old);
        }
    }

    fn picture(&self, area: Rect, image: &Cover, crop: Crop) {
        if area.w > 0 && area.h > 0 {
            self.bitmap(area, image, crop.source(image, area.w, area.h));
        }
    }

    fn logo(&self, area: Rect) {
        let Some((source_dc, _bitmap, source_w, source_h)) = PLAYBOX_LOGO.get_or_init(|| unsafe {
            let decoded = image::load_from_memory(include_bytes!("../assets/playbox-logo.png"))
                .ok()?
                .into_rgba8();
            let (source_w, source_h) = decoded.dimensions();
            let mut pixel_data = decoded.into_raw();
            for pixel in pixel_data.chunks_exact_mut(4) {
                let alpha = u16::from(pixel[3]);
                pixel.swap(0, 2);
                for channel in &mut pixel[..3] {
                    *channel = (*channel as u16 * alpha / 255) as u8;
                }
            }
            let dc = CreateCompatibleDC(self.dc);
            if dc.is_null() {
                return None;
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: source_w as i32,
                    biHeight: -(source_h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut dib_pixels = ptr::null_mut();
            let bitmap = CreateDIBSection(
                dc,
                &info,
                DIB_RGB_COLORS,
                &mut dib_pixels,
                ptr::null_mut(),
                0,
            );
            if bitmap.is_null() || dib_pixels.is_null() {
                DeleteDC(dc);
                return None;
            }
            ptr::copy_nonoverlapping(pixel_data.as_ptr(), dib_pixels.cast(), pixel_data.len());
            SelectObject(dc, bitmap);
            Some((
                dc as isize,
                bitmap as isize,
                source_w as i32,
                source_h as i32,
            ))
        }) else {
            return;
        };
        let dest = self.rect(area);
        let (w, h) = (dest.right - dest.left, dest.bottom - dest.top);
        if w <= 0 || h <= 0 {
            return;
        }
        unsafe {
            GdiAlphaBlend(
                self.dc,
                dest.left,
                dest.top,
                w,
                h,
                *source_dc as _,
                0,
                0,
                *source_w,
                *source_h,
                BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                },
            );
        }
    }

    fn cover(&self, area: Rect, image: &Cover, crop: Crop) {
        if crop == Crop::default() {
            let fitted = area.fit(image.width, image.height);
            self.bitmap(fitted, image, (0, 0, image.width, image.height));
        } else {
            self.picture(area, image, crop);
        }
    }

    fn bitmap(&self, area: Rect, image: &Cover, source: (i32, i32, i32, i32)) {
        let dest = self.rect(area);
        let (w, h) = (dest.right - dest.left, dest.bottom - dest.top);
        if w <= 0 || h <= 0 {
            return;
        }
        let (source_x, source_y, source_w, source_h) = source;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: image.width,
                biHeight: -image.height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            SetStretchBltMode(self.dc, HALFTONE);
            StretchDIBits(
                self.dc,
                dest.left,
                dest.top,
                w,
                h,
                source_x,
                source_y,
                source_w,
                source_h,
                image.bgra.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    }

    fn dialog_surface(&self, area: Rect) {
        let shadow = r(area.x + 7, area.y + 10, area.w, area.h);
        self.tile(shadow, DIALOG_CORNERS, BG, BG, 1);
        self.tile(area, DIALOG_CORNERS, INDIGO_PANEL, INDIGO_EDGE, 1);
    }

    fn choice_surface(&mut self, area: Rect, focused: bool, hit: Option<Hit>) {
        if focused {
            let top = mix(
                INDIGO_CONTROL,
                rgb(47, 55, 88),
                0.55 + 0.45 * self.motion.focus,
            );
            self.gradient(area, ROW_CORNERS, top, rgb(28, 35, 62));
            if let Some(hit) = hit {
                self.focus_on(hit, area, ROW_CORNERS);
            }
        } else {
            self.fill(
                r(area.x + 15, area.y + area.h - 1, area.w - 30, 1),
                mix(BG, INDIGO_EDGE, 0.42),
            );
        }
    }

    fn control_surface(&mut self, area: Rect, primary: bool) {
        let fill = if primary {
            mix(INDIGO_CONTROL, INDIGO_ACCENT, 0.15)
        } else {
            INDIGO_CONTROL
        };
        self.tile(area, CONTROL_CORNERS, fill, INDIGO_EDGE, 1);
    }

    fn keycap(&mut self, area: Rect, glyph: &str, desktop: bool) {
        let corners = if desktop { CONTROL_CORNERS } else { area.h };
        self.tile(area, corners, INDIGO_PANEL, INDIGO_EDGE, 1);
        self.text(area, glyph, 16, true, LIGHT, DT_CENTER);
    }

    fn button(&mut self, app: &mut App, rect: Rect, title: &str, primary: bool, target: Hit) {
        let home_action = matches!(
            target,
            Hit::Play | Hit::Details | Hit::CollectionCard | Hit::CollectionStores
        );
        if let Hit::Header(icon) = target
            && icon != HeaderIcon::Progress
        {
            if primary {
                self.focus_on(target, rect, rect.h);
            }
            self.header_icon(rect, icon);
            app.hits.push((self.rect(rect), target));
            return;
        }
        if primary && !matches!(target, Hit::CollectionOpen) {
            self.focus_on(target, rect, CONTROL_CORNERS);
        }
        self.control_surface(rect, primary);
        let mut label_area = rect.inset(4);
        let mut caption = title;
        if let Some((key, label)) = title.split_once(' ')
            && matches!(key, "A" | "B" | "X" | "Y")
        {
            caption = label.trim_start();
            let prompts = app.input_prompts();
            let desktop = prompts == crate::app::InputPrompts::Desktop;
            if !desktop || key == "B" {
                let glyph = match key {
                    "A" => prompts.accept(),
                    "B" => prompts.back(),
                    "X" => prompts.secondary(),
                    _ => prompts.alternate(),
                };
                let size = if home_action {
                    22
                } else {
                    (rect.h - 16).clamp(18, 26)
                };
                let width = if desktop { 33 } else { size };
                let badge = r(rect.x + 8, rect.y + (rect.h - size) / 2, width, size);
                self.keycap(badge, glyph, desktop || home_action);
                label_area.x += width + 9;
                label_area.w -= width + 10;
            }
        } else if matches!(target, Hit::Details) {
            let x = rect.x + rect.w / 2 - 7;
            let y = rect.y + rect.h / 2 - 1;
            for offset in [0, 6, 12] {
                self.dot(r(x + offset, y, 3, 3), WHITE);
            }
            label_area.w = 0;
        }
        let alignment = if home_action {
            if !app.pad.in_use {
                label_area.x += 7;
                label_area.w -= 7;
            }
            DT_LEFT
        } else {
            DT_CENTER
        };
        self.text(
            label_area,
            caption,
            if home_action { 18 } else { 16 },
            primary,
            WHITE,
            alignment,
        );
        app.hits.push((self.rect(rect), target));
    }
}

pub fn paint(app: &mut App, dc: HDC, w: i32, h: i32) {
    if dc.is_null() || w < 2 || h < 2 {
        return;
    }
    let memory = app.draw_buffer.prepare(dc, w, h);
    if !draw_frame(app, dc, w, h, memory) {
        app.draw_buffer.clear();
        render(app, dc, w, h);
    }
}

// External callers supply their own DC, which can have a different pixel format.
pub fn print_client(app: &mut App, dc: HDC, w: i32, h: i32) {
    if dc.is_null() || w < 2 || h < 2 {
        return;
    }
    let mut scratch = BackBuffer::default();
    let memory = scratch.prepare(dc, w, h);
    if !draw_frame(app, dc, w, h, memory) {
        render(app, dc, w, h);
    }
}

fn draw_frame(app: &mut App, target: HDC, w: i32, h: i32, memory: Option<HDC>) -> bool {
    let Some(memory) = memory else {
        render(app, target, w, h);
        return true;
    };
    let saved = unsafe { SaveDC(memory) };
    if saved == 0 {
        return false;
    }
    render(app, memory, w, h);
    unsafe {
        RestoreDC(memory, saved) != 0 && BitBlt(target, 0, 0, w, h, memory, 0, 0, SRCCOPY) != 0
    }
}

fn render(app: &mut App, dc: HDC, w: i32, h: i32) {
    let scale = (f64::from(w) / 1280.0).min(f64::from(h) / 730.0);
    let scene = Scene {
        game: app.current().map(|game| game.id),
        position: app.rail_position(),
        actions: if app.header.is_some() {
            RailFocus::Header
        } else if app.action_focused {
            RailFocus::Detail
        } else {
            RailFocus::Cards
        },
        panel: app
            .layers
            .last()
            .map(|layer| (layer.page, layer.focus, layer.menu_icon)),
    };
    let now = Instant::now();
    let motion = app.motion.sample(scene, now);
    let mut canvas = Canvas {
        dc,
        scale,
        w: (f64::from(w) / scale).ceil() as i32,
        h: (f64::from(h) / scale).ceil() as i32,
        big: app.tv,
        motion,
        focus: None,
        fonts: Vec::new(),
    };
    let screen = r(0, 0, canvas.w, canvas.h);
    app.hits.clear();
    let full_page = app
        .layers
        .iter()
        .rposition(|layer| layer.page.is_settings_page());
    let background_active = if let Some(index) = full_page {
        settings::page(&mut canvas, app, index);
        false
    } else {
        render_library(&mut canvas, app, now)
    };
    if app.layers.last().is_some_and(|layer| {
        !layer.page.is_settings_page()
            && !matches!(
                layer.page,
                Page::Collection(_) | Page::Launch | Page::LaunchSteps
            )
    }) {
        canvas.veil(screen, BG, (177.0 * canvas.motion.panel) as u8);
        app.hits.clear();
        canvas.focus = None;
        modal(&mut canvas, app);
    }
    let mut animating = motion.active || background_active;
    if let Some((ring, moving)) = app.motion.focus_ring(canvas.focus, now) {
        canvas.draw_ring(ring);
        animating |= moving;
    }
    let waiting = app.motion.enabled
        && app
            .layers
            .last()
            .is_some_and(|l| matches!(l.page, Page::Launch | Page::LaunchSteps))
        && app.launch.as_ref().is_some_and(|l| l.indeterminate());
    app.motion.set_timer(
        app.hwnd,
        if animating {
            16
        } else if waiting {
            80
        } else {
            0
        },
    );
}

fn render_library(canvas: &mut Canvas, app: &mut App, now: Instant) -> bool {
    let screen = r(0, 0, canvas.w, canvas.h);
    canvas.fill(screen, BG);
    let background_path = app.background_path().to_owned();
    let game_background = app.covers.for_background(&background_path);
    let wallpaper =
        WALLPAPER.get_or_init(|| crate::covers::wallpaper(include_bytes!("../assets/aurora.jpg")));
    let background = game_background.or(wallpaper.as_ref());
    let background_key = if game_background.is_some() {
        background_path.as_str()
    } else {
        "__playbox_wallpaper__"
    };
    let (background_progress, background_active) = background.map_or((1.0, false), |_| {
        app.motion.background_frame(background_key, now)
    });
    let notice = app
        .motion
        .notice_opacity(app.hwnd, &mut app.status, app.layers.is_empty(), now);
    if let Some(art) = background {
        let zoom = if app.layers.last().is_some_and(|l| l.page == Page::Launch) {
            (canvas.motion.panel * 5.0) as i32
        } else {
            0
        };
        canvas.picture(screen.inset(-zoom), art, Crop::default());
        let shade = 75 + (85.0 * (1.0 - background_progress)).round() as u8;
        canvas.veil(screen, BG, shade);
    }
    canvas.edge_vignette(screen);
    if app.launch.is_some() && app.layers.iter().any(|l| l.page == Page::Launch) {
        launch_screen(canvas, app);
    } else if let Some(focus) = app
        .layers
        .iter()
        .rfind(|layer| matches!(layer.page, Page::Collection(_)))
        .map(|layer| layer.focus)
    {
        collection_grid(canvas, app, focus);
    } else {
        library(canvas, app, notice);
    }
    background_active || (1..255).contains(&notice)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::Input, db::Db};
    use std::{path::Path, sync::Mutex};

    static RENDER_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn reused_buffer_matches_a_fresh_buffer_across_screens_and_resize() {
        let _guard = RENDER_LOCK.lock().unwrap();
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.save(&Game {
            name: "Demo".into(),
            ..Game::default()
        })
        .unwrap();
        let mut app = App::new(ptr::null_mut(), db, None).unwrap();
        app.motion.enabled = false;
        let (width, height) = (720, 410);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = ptr::null_mut();
        let dc = unsafe { CreateCompatibleDC(ptr::null_mut()) };
        let bitmap =
            unsafe { CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0) };
        assert!(!bitmap.is_null() && !bits.is_null());
        let old = unsafe { SelectObject(dc, bitmap) };
        let pixels = || {
            unsafe { GdiFlush() };
            let words = unsafe {
                std::slice::from_raw_parts(bits.cast::<u32>(), (width * height) as usize)
            };
            words.iter().map(|p| p & 0x00ff_ffff).collect::<Vec<_>>()
        };
        let compare = |app: &mut App, w, h| {
            print_client(app, dc, w, h);
            let fresh = pixels();
            paint(app, dc, w, h);
            assert!(
                pixels() == fresh,
                "The cached surface changed the rendered pixels"
            );
            let first = app.draw_buffer.prepare(dc, w, h).unwrap();
            paint(app, dc, w, h);
            assert_eq!(app.draw_buffer.prepare(dc, w, h), Some(first));
            assert!(
                pixels() == fresh,
                "The next frame changed the rendered pixels for {:?}: {:?}, size {w}×{h}",
                app.layers.last().map(|l| app.heading(l.page).0),
                pixels().iter().zip(&fresh).position(|(a, b)| a != b)
            );
        };
        compare(&mut app, 640, 365);
        app.input(Input::Down);
        app.input(Input::Down);
        compare(&mut app, 640, 365);
        app.input(Input::Menu);
        compare(&mut app, width, height);
        app.input(Input::Accept);
        compare(&mut app, width, height);
        unsafe {
            SelectObject(dc, old);
            DeleteObject(bitmap);
            DeleteDC(dc);
        }
    }

    #[test]
    fn diagonal_ring_preserves_the_center_and_rounds_the_corners() {
        let mut pixels = vec![u32::MAX; 120 * 40];
        ring_pixels(&mut pixels, 120, 20.0, 3.0);
        let at = |x: usize, y: usize| pixels[y * 120 + x];
        assert_eq!(at(0, 0), 0);
        assert_eq!(at(60, 20), 0);
        assert_eq!(at(60, 4), 0);
        assert_eq!(at(20, 1) >> 24, 255);
        let red = |x, y| (at(x, y) >> 16) & 255;
        assert!(red(20, 1) > red(99, 1));
        assert!(red(99, 1) > red(99, 38));
        assert!(red(20, 1) > 240 && red(99, 38) < 85);
    }

    #[test]
    fn focus_travels_from_the_last_frame_and_stops_at_the_new_shape() {
        let mut motion = Motion::new();
        motion.enabled = true;
        let now = Instant::now();
        let card = Ring {
            area: r(80, 96, 112, 166),
            diameter: 10,
        };
        let play = Ring {
            area: r(55, 482, 166, 43),
            diameter: 43,
        };
        let dots = Ring {
            area: r(233, 482, 58, 43),
            diameter: 43,
        };
        let mut sample = |id, ring, time| motion.focus_ring(Some((id, ring)), time).unwrap();
        assert_eq!(sample(Hit::Card(0), card, now), (card, false));
        assert_eq!(sample(Hit::Play, play, now), (card, true));
        let mid = now + MOTION_TIME / 3;
        let (moving, active) = sample(Hit::Play, play, mid);
        assert!(active && moving.area.y > card.area.y && moving.area.y < play.area.y);
        assert!(moving.diameter > card.diameter && moving.diameter < play.diameter);
        assert_eq!(sample(Hit::Details, dots, mid), (moving, true));
        assert_eq!(sample(Hit::Details, dots, mid + MOTION_TIME), (dots, false));
        motion.enabled = false;
        assert_eq!(
            motion.focus_ring(Some((Hit::Play, play)), mid + MOTION_TIME),
            Some((play, false))
        );
        assert!(motion.focus_ring(None, mid + MOTION_TIME).is_none());
    }

    #[test]
    fn full_art_fits_portrait_cards_without_stretching_other_formats() {
        let frame = r(10, 20, 120, 180);
        assert_eq!(frame.fit(600, 900), frame);
        assert_eq!(frame.fit(800, 800), r(10, 50, 120, 120));
        assert_eq!(frame.fit(1200, 600), r(10, 80, 120, 60));
        assert_eq!(frame.fit(300, 900), r(40, 20, 60, 180));
    }

    #[test]
    fn scene_changes_animate_only_until_the_transition_finishes() {
        let mut motion = Motion::new();
        motion.enabled = true;
        let now = Instant::now();
        let start = Scene {
            game: Some(1),
            position: 0,
            actions: RailFocus::Cards,
            panel: None,
        };
        assert!(!motion.sample(start, now).active);

        let menu = Scene {
            game: Some(2),
            position: 1,
            actions: RailFocus::Cards,
            panel: Some((Page::Menu, 0, None)),
        };
        let first = motion.sample(menu, now);
        assert!(first.active);
        assert_eq!(first.lift(), 12);

        let middle = motion.sample(menu, now + MOTION_TIME / 2);
        assert!(middle.active);
        assert!(middle.game > 0.0 && middle.game < 1.0);

        let done = motion.sample(menu, now + MOTION_TIME);
        assert!(!done.active);
        assert_eq!(done.lift(), 0);

        let moved = Scene {
            panel: Some((Page::Menu, 1, None)),
            ..menu
        };
        let focus = motion.sample(moved, now + MOTION_TIME);
        assert!(focus.active);
        assert_eq!(focus.focus, 0.0);
        assert_eq!(focus.lift(), 0);
    }

    #[test]
    fn reduced_motion_applies_selection_and_panels_immediately() {
        let mut motion = Motion::new();
        motion.enabled = false;
        let now = Instant::now();
        motion.sample(
            Scene {
                game: None,
                position: 0,
                actions: RailFocus::Cards,
                panel: None,
            },
            now,
        );
        let frame = motion.sample(
            Scene {
                game: Some(1),
                position: 0,
                actions: RailFocus::Cards,
                panel: Some((Page::Settings, 0, None)),
            },
            now,
        );
        assert!(!frame.active);
        assert_eq!(frame.game, 1.0);
        assert_eq!(frame.lift(), 0);
    }

    #[test]
    fn carousel_continues_from_its_current_position_when_input_repeats() {
        let mut motion = Motion::new();
        motion.enabled = true;
        let now = Instant::now();
        let start = Scene {
            game: None,
            position: 0,
            actions: RailFocus::Cards,
            panel: None,
        };
        motion.sample(start, now);
        let next = Scene {
            position: 1,
            ..start
        };
        assert_eq!(motion.sample(next, now).rail, 0.0);
        let halfway = now + MOTION_TIME / 2;
        let position = motion.sample(next, halfway).rail;
        assert!(position > 0.0 && position < 1.0);
        let again = Scene {
            position: 2,
            ..start
        };
        assert!((motion.sample(again, halfway).rail - position).abs() < 0.001);
        let finished = motion.sample(again, halfway + MOTION_TIME);
        assert_eq!(finished.rail, 2.0);
        assert!(!finished.active);
    }

    #[test]
    fn add_game_renders_the_empty_keyboard_and_saves_a_path() {
        let _guard = RENDER_LOCK.lock().unwrap();
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.set("imported", "2").unwrap();
        let mut app = App::new(ptr::null_mut(), db, None).unwrap();
        let surface = unsafe { CreateCompatibleDC(ptr::null_mut()) };
        assert!(!surface.is_null());

        app.input(Input::Menu);
        assert!(
            app.layers
                .last()
                .is_some_and(|layer| layer.page == Page::Menu)
        );
        for title in ["Administrar juegos", "Agregar juego"] {
            let index = app
                .choices()
                .iter()
                .position(|choice| choice.0 == title)
                .unwrap();
            for _ in 0..index {
                app.input(Input::Down);
            }
            app.input(Input::Accept);
        }
        assert!(
            app.layers
                .last()
                .is_some_and(|layer| layer.page == Page::Browser)
        );
        paint(&mut app, surface, 1280, 730);
        app.input(Input::Accept);
        assert!(
            app.layers
                .last()
                .is_some_and(|layer| layer.page == Page::Keyboard)
        );
        assert!(app.key_text().is_empty());
        paint(&mut app, surface, 1280, 730);

        let path = std::env::current_exe().unwrap();
        for ch in path.to_string_lossy().chars() {
            assert!(app.text_input(ch));
        }
        app.input(Input::Favorite);
        assert!(
            app.layers
                .last()
                .is_some_and(|layer| layer.page == Page::Form)
        );
        app.input(Input::Accept);
        assert_eq!(
            app.current().map(|game| Path::new(&game.launch)),
            Some(path.as_path())
        );
        unsafe { DeleteDC(surface) };
    }
}
