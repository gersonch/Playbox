use super::*;
use crate::app::{Action, SettingsCategory};

const ROW: i32 = 54;
const ROW_STEP: i32 = 56;
const PAGE_EDGE: i32 = 72;
const RADIO_LIST_WIDTH: i32 = 842;

pub(super) fn page(c: &mut Canvas, app: &mut App, index: usize) {
    let layer = &app.layers[index];
    let (page, selected, category, sidebar) = (
        layer.page,
        layer.focus,
        layer.settings_category,
        layer.settings_sidebar,
    );
    let choices = app.layer_choices(layer);
    let (title, context) = app.heading(page);
    let title = title.to_owned();
    let selected = selected.min(choices.len().saturating_sub(1));
    let left = (c.w - c.w.min(1680)) / 2 + PAGE_EDGE;
    let width = c.w - 2 * left;
    let footer_top = c.h - 77;
    let rows_top = 211 + c.motion.lift();
    let full = r(0, 0, c.w, c.h);
    c.fill(full, BG);
    backdrop(c, full);
    c.logo(r(left, 42, 32, 32));
    c.text(
        r(c.w - left - 100, 42, 100, 32),
        &app.clock,
        19,
        false,
        MUTED,
        DT_RIGHT,
    );
    c.title(r(left, 107, width, 66), &title, 51);

    let mut list = r(
        left,
        rows_top,
        RADIO_LIST_WIDTH.min(width),
        footer_top - rows_top - 20,
    );
    match page {
        Page::Settings => {
            let sidebar_width = 250;
            for (i, item) in SettingsCategory::ALL.into_iter().enumerate() {
                let area = r(left, rows_top + 4 + i as i32 * ROW_STEP, 208, ROW - 2);
                let hit = Hit::SettingsCategory(item);
                let active = item == category;
                row(c, app, area, item.title(), "", active && sidebar, Some(hit));
                if active {
                    c.fill(r(left, area.y + 12, 2, 27), INDIGO_ACCENT);
                }
            }
            c.fill(r(left + sidebar_width + 28, rows_top, 1, ROW * 5), LINE);
            list.x += sidebar_width + 65;
            list.w = width - sidebar_width - 65;
        }
        Page::AudioOutputs => {
            group(c, list.x, list.y, list.w, "Dispositivos de salida");
            list.y += 28;
            list.h -= 47;
            if choices.len() == 1 {
                c.text(
                    r(left + 15, 168, width - 30, 33),
                    "Windows no informa salidas disponibles.",
                    16,
                    false,
                    MUTED,
                    DT_LEFT,
                );
            }
        }
        Page::Bluetooth if choices.len() > 1 => {
            // The discovery action is in the list, so it keeps its normal focus order.
            list.h -= 58;
        }
        _ => {}
    }
    if !context.is_empty() && !matches!(page, Page::Settings | Page::AudioOutputs | Page::Bluetooth)
    {
        c.text(r(left, 169, width, 32), &context, 17, false, MUTED, DT_LEFT);
    } else if page == Page::Bluetooth && choices.len() <= 1 {
        c.text(
            r(left + 15, rows_top + ROW + 9, width - 30, 34),
            &context,
            17,
            false,
            MUTED,
            DT_LEFT,
        );
    }
    let capacity = (list.h / ROW_STEP).max(1) as usize;
    let first = selected.saturating_sub(capacity - 1);
    for (i, Choice(title, detail, action)) in choices.iter().enumerate().skip(first).take(capacity)
    {
        let mut y = list.y + (i - first) as i32 * ROW_STEP;
        if page == Page::AudioOutputs && matches!(action, Action::SoundSettings) && i != first {
            y += 20;
        }
        if page == Page::Bluetooth && i > 0 && first == 0 {
            if i == 1 {
                group(c, list.x, y + 27, list.w, "Dispositivos vinculados");
            }
            y += 58;
        }
        let area = r(list.x, y, list.w, ROW - 2);
        row(
            c,
            app,
            area,
            title,
            detail,
            i == selected && !sidebar,
            (!matches!(action, Action::Noop)).then_some(Hit::Choice(i)),
        );
    }
    let status = app.status.text.as_str();
    let extra = if !status.is_empty() {
        status
    } else if page == Page::Settings {
        "← →  Cambiar de columna"
    } else {
        ""
    }
    .to_owned();
    dialogs::menu_footer(
        c,
        app,
        r(left, footer_top + 12, width, 34),
        Some("Elegir"),
        &extra,
        "Volver",
    );
}

pub(super) fn manage_games(c: &mut Canvas, app: &mut App, selected: usize) {
    let width = 744;
    let height = 508;
    let area = r(
        (c.w - width) / 2,
        (c.h - height) / 2 + c.motion.lift(),
        width,
        height,
    );
    c.dialog_surface(area);
    c.title(
        r(area.x + 28, area.y + 17, width - 56, 50),
        "Administrar juegos",
        36,
    );
    let x = area.x + 28;
    let inner_width = width - 56;
    let mut y = area.y + 75;
    let choices = app.choices();
    for (index, Choice(title, detail, action)) in choices.iter().enumerate() {
        let heading = match action {
            Action::SearchPc => Some("Agregar a la biblioteca"),
            Action::Duplicates => Some("Organizar"),
            _ => None,
        };
        if let Some(heading) = heading {
            if index != 0 {
                y += 15;
            }
            group(c, x, y, inner_width, heading);
            y += 26;
        }
        row(
            c,
            app,
            r(x, y, inner_width, 46),
            title,
            detail,
            selected == index,
            Some(Hit::Choice(index)),
        );
        y += 48;
    }
    let status = app.status.text.clone();
    dialogs::menu_footer(
        c,
        app,
        r(x, area.y + height - 49, inner_width, 34),
        Some("Elegir"),
        &status,
        "Volver",
    );
}

fn row(
    c: &mut Canvas,
    app: &mut App,
    area: Rect,
    title: &str,
    detail: &str,
    focused: bool,
    hit: Option<Hit>,
) {
    c.choice_surface(area, focused, hit);
    let output_active = detail == "En uso";
    let text_left = if output_active {
        c.dot(r(area.x + 16, area.y + area.h / 2 - 2, 5, 5), INDIGO_ACCENT);
        32
    } else {
        16
    };
    let detail_width = if detail.is_empty() {
        0
    } else {
        area.w * 46 / 100
    };
    c.text(
        r(
            area.x + text_left,
            area.y,
            area.w - detail_width - text_left - 16,
            area.h,
        ),
        title,
        20,
        false,
        LIGHT,
        DT_LEFT,
    );
    if detail_width != 0 {
        let color = if detail == "En uso" || detail.starts_with("Conectado") {
            ACCENT
        } else {
            MUTED
        };
        c.text(
            r(
                area.x + area.w - detail_width - 16,
                area.y,
                detail_width,
                area.h,
            ),
            detail,
            17,
            false,
            color,
            DT_RIGHT,
        );
    }
    if let Some(hit) = hit {
        app.hits.push((c.rect(area), hit));
    }
}

fn group(c: &mut Canvas, x: i32, y: i32, width: i32, text: &str) {
    c.text(
        r(x + 15, y, width - 30, 24),
        text,
        15,
        false,
        ACCENT,
        DT_LEFT,
    );
}

fn backdrop(c: &Canvas, area: Rect) {
    const COLS: usize = 9;
    const ROWS: usize = 7;
    const VERTICES: usize = COLS * ROWS;
    const QUADS: usize = (COLS - 1) * (ROWS - 1);
    static COLORS: OnceLock<[Color; VERTICES]> = OnceLock::new();
    let colors = COLORS.get_or_init(|| {
        std::array::from_fn(|i| {
            let x = (i % COLS) as f32 / (COLS - 1) as f32;
            let y = (i / COLS) as f32 / (ROWS - 1) as f32;
            let base = mix(
                rgb(37, 46, 79),
                rgb(11, 16, 32),
                (0.72 * x + 0.43 * y).min(1.0),
            );
            let halo = (-(((x - 0.66) / 0.26).powi(2) + ((y - 0.62) / 0.2).powi(2))).exp();
            mix(base, rgb(71, 76, 133), 0.35 * halo)
        })
    });

    let screen = c.rect(area);
    let vertices: [TRIVERTEX; VERTICES] = std::array::from_fn(|i| {
        let tint = colors[i];
        TRIVERTEX {
            x: screen.left + (screen.right - screen.left) * (i % COLS) as i32 / (COLS - 1) as i32,
            y: screen.top + (screen.bottom - screen.top) * (i / COLS) as i32 / (ROWS - 1) as i32,
            Red: ((tint & 255) as u16) << 8,
            Green: (((tint >> 8) & 255) as u16) << 8,
            Blue: (((tint >> 16) & 255) as u16) << 8,
            Alpha: 0,
        }
    });
    let mesh: [GRADIENT_TRIANGLE; QUADS * 2] = std::array::from_fn(|i| {
        let cell = i / 2;
        let top = (cell / (COLS - 1) * COLS + cell % (COLS - 1)) as u32;
        let bottom = top + COLS as u32;
        if i % 2 == 0 {
            GRADIENT_TRIANGLE {
                Vertex1: top,
                Vertex2: top + 1,
                Vertex3: bottom,
            }
        } else {
            GRADIENT_TRIANGLE {
                Vertex1: top + 1,
                Vertex2: bottom,
                Vertex3: bottom + 1,
            }
        }
    });
    unsafe {
        GdiGradientFill(
            c.dc,
            vertices.as_ptr(),
            vertices.len() as u32,
            mesh.as_ptr().cast(),
            mesh.len() as u32,
            GRADIENT_FILL_TRIANGLE,
        );
    }
}
