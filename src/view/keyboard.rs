use super::*;

pub(super) fn keyboard(c: &mut Canvas, app: &mut App, area: Rect, selected: usize) {
    let pad = 30;
    let input = r(area.x + pad, area.y + 90, area.w - 2 * pad, 53);
    c.tile(input, CONTROL_CORNERS, BG, INDIGO_EDGE, 1);
    let value = app.key_text();
    let suffix: String = if value.chars().count() > 70 {
        let tail: Vec<char> = value.chars().rev().take(69).collect();
        std::iter::once('…').chain(tail.into_iter().rev()).collect()
    } else {
        value.into()
    };
    let placeholder = app.editing_player() && value.is_empty();
    let display = if placeholder {
        "Escribe tu nombre".to_owned()
    } else {
        format!("{suffix}▏")
    };
    c.text(
        input.inset(13),
        &display,
        21,
        false,
        if placeholder { MUTED } else { LIGHT },
        DT_LEFT,
    );
    let y = input.y + input.h + 16;
    for (i, (title, _)) in app.keys().into_iter().enumerate() {
        let (row, col, columns) = if i < 40 {
            (i / 10, i % 10, 10)
        } else {
            (4, i - 40, 6)
        };
        let cell = (area.w - 2 * pad) / columns;
        let rect = r(
            area.x + pad + col as i32 * cell,
            y + row as i32 * 51,
            cell - 7,
            43,
        );
        let focus = selected == i;
        if focus {
            c.focus_on(Hit::Key(i), rect, CONTROL_CORNERS);
        }
        c.control_surface(rect, focus);
        c.text(rect.inset(2), &title, 18, false, LIGHT, DT_CENTER);
        app.hits.push((c.rect(rect), Hit::Key(i)));
    }
}
