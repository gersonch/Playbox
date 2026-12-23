use super::*;

pub(super) fn playtime_labels(
    c: &mut Canvas,
    game: &Game,
    last_session: u64,
    x: i32,
    y: i32,
    width: i32,
) {
    let source = game.time_source.map_or("Playbox", Store::name);
    let last = if last_session == 0 {
        "Sin registro".into()
    } else {
        duration(last_session)
    };
    let cells = [
        (format!("Total · {source}"), duration(game.seconds)),
        ("Última sesión · Playbox".into(), last),
    ];
    let col = width / 2;
    for (i, (label, value)) in cells.iter().enumerate() {
        let left = x + i as i32 * col;
        c.text(
            r(left, y, col - 8, 22),
            label,
            18,
            false,
            INDIGO_MUTED,
            DT_LEFT,
        );
        c.title(r(left, y + 20, col - 8, 36), value, 28);
    }
}

pub(super) fn weekly_chart(c: &mut Canvas, app: &mut App, area: Rect, selected: Option<usize>) {
    let week = app.selected_playtime().week;
    let total = week.iter().sum::<u64>();
    let peak = week.iter().copied().max().unwrap_or(0);
    let label = |index: usize| {
        if index == 6 {
            "Hoy"
        } else {
            ["Lun", "Mar", "Mié", "Jue", "Vie", "Sáb", "Dom"][(app.weekday + index + 1) % 7]
        }
    };
    let summary = if let Some(index) = selected {
        format!("{}  ·  {}", label(index), duration(week[index]))
    } else {
        duration(total)
    };
    let title = if selected.is_some() {
        format!("Últimos 7 días  ·  {}", duration(total))
    } else {
        "Últimos 7 días  ·  Playbox".into()
    };
    c.tile(area, 8, INDIGO_PANEL, INDIGO_PANEL, 1);
    if selected.is_some() {
        c.focus_on(Hit::Chart(0), area, 8);
    }
    c.text(
        r(area.x + 17, area.y + 9, area.w - 207, 26),
        &title,
        18,
        false,
        LIGHT,
        DT_LEFT,
    );
    c.text(
        r(area.x + area.w - 185, area.y + 9, 168, 26),
        &summary,
        18,
        false,
        INDIGO_MUTED,
        DT_RIGHT,
    );
    let bottom = area.y + area.h - 35;
    let available = area.h - 104;
    let step = (area.w - 24) / 7;
    let start = area.x + (area.w - 7 * step) / 2;
    c.fill(r(start, bottom, step * 7, 1), LINE);
    for (i, &seconds) in week.iter().enumerate() {
        let x = start + i as i32 * step;
        let active = i == selected.unwrap_or(6);
        let color = if active { LIGHT } else { MUTED };
        let column = r(x, area.y + 36, step, area.h - 41);
        app.hits.push((c.rect(column), Hit::Chart(i)));
        if selected == Some(i) {
            c.veil_rounded(column.inset(2), INDIGO_ACCENT, 56, CONTROL_CORNERS);
        }
        c.text(
            r(x, bottom + 4, step, 24),
            label(i),
            15,
            active,
            color,
            DT_CENTER,
        );
        if seconds == 0 {
            c.fill(
                r(x + step / 2 - 9, bottom - 2, 18, 2),
                if active { INDIGO_ACCENT } else { INDIGO_MUTED },
            );
            continue;
        }
        let height = ((seconds as f64 / peak as f64 * available as f64).round() as i32).max(3);
        let tint = if selected == Some(i) {
            LIGHT
        } else {
            INDIGO_ACCENT
        };
        c.fill(r(x + step / 2 - 10, bottom - height, 20, height), tint);
    }
}
