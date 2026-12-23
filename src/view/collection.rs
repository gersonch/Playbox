use super::*;

pub(super) fn collection_grid(c: &mut Canvas, app: &mut App, focus: usize) {
    let columns = rail_columns(c);
    app.collection_columns = columns;
    let filter = app.collection_store();
    let count = app.collection_rows(filter).count();
    let page_size = columns * 2;
    let focus = focus.min(count.saturating_sub(1));
    let first = focus / page_size * page_size;
    let page: Vec<_> = app
        .collection_rows(filter)
        .skip(first)
        .take(page_size)
        .map(|(game, title)| (game.clone(), title.label(), title.multiple()))
        .collect();
    let left = (c.w - c.w.min(1680)) / 2 + 55;
    let width = c.w - left * 2;
    c.veil(r(0, 0, c.w, c.h), BG, 161);
    c.title(
        r(left, 25, width - 160, 63),
        &filter.map_or_else(
            || "Biblioteca".into(),
            |s| format!("Biblioteca · {}", s.name()),
        ),
        44,
    );
    let label = if count == 1 {
        "1 juego".into()
    } else {
        format!("{count} juegos")
    };
    c.text(
        r(left, 86, width - 160, 28),
        &app.installation.as_ref().map_or(label.clone(), |task| {
            format!(
                "{}   ·   {}   ·   {}",
                label, task.game.name, task.state.text
            )
        }),
        16,
        false,
        MUTED,
        DT_LEFT,
    );
    if count > page_size {
        c.text(
            r(left + width - 120, 86, 120, 28),
            &format!("{} / {}", first / page_size + 1, count.div_ceil(page_size)),
            16,
            false,
            MUTED,
            DT_RIGHT,
        );
    }
    c.fill(r(left, 120, width, 1), LINE);
    let footer = c.h - 59;
    c.fill(r(left, footer - 9, width, 1), LINE);
    let tile_h = ((footer - 149) / 2).min(252);
    let tile_w = (tile_h - 49) / 3 * 2 + 10;
    let free = width - tile_w * columns as i32;
    let gap = (free / (columns as i32 - 1)).min(42);
    let start = left + (free - gap * (columns as i32 - 1)) / 2;
    for (slot, (game, source, _)) in page.iter().enumerate() {
        let index = first + slot;
        let selected = index == focus;
        let tile = r(
            start + (slot % columns) as i32 * (tile_w + gap),
            136 + (slot / columns) as i32 * (tile_h + 12),
            tile_w,
            tile_h,
        );
        c.control_surface(tile, selected);
        if selected {
            c.focus_on(Hit::CollectionGame(index), tile, CONTROL_CORNERS);
        }
        game_card(
            c,
            tile,
            game,
            app.covers.for_game(game),
            selected,
            Some(source),
        );
        app.hits.push((c.rect(tile), Hit::CollectionGame(index)));
    }
    if count == 0 {
        c.text(
            r(left, 151, width, 40),
            "No hay juegos por instalar en la colección local.",
            19,
            false,
            MUTED,
            DT_LEFT,
        );
    }
    if count > 0 || app.installation.is_some() {
        c.button(
            app,
            r(left, footer - 1, 181, 38),
            if app.installation.is_some() {
                "A   Ver descarga"
            } else if page[focus - first].2 {
                "A   Elegir cliente"
            } else {
                "A   Instalar"
            },
            true,
            Hit::CollectionOpen,
        );
    }
    c.button(
        app,
        r(left + 193, footer - 1, 125, 38),
        "X   Tiendas",
        false,
        Hit::CollectionStores,
    );
    c.button(
        app,
        r(left + 330, footer - 1, 206, 38),
        "Y   Filtrar por cliente",
        false,
        Hit::ClientFilter,
    );
    let (previous, next) = app.input_prompts().page_keys();
    let pages = (count > page_size).then(|| format!("{previous} / {next}  Página"));
    c.text(
        r(left + 554, footer - 1, width - 691, 38),
        if app.status.text.is_empty() {
            pages.as_deref().unwrap_or("")
        } else {
            &app.status.text
        },
        14,
        false,
        MUTED,
        DT_LEFT,
    );
    c.button(
        app,
        r(left + width - 115, footer - 1, 115, 38),
        "B   Volver",
        false,
        Hit::Back,
    );
}

fn rail_columns(c: &Canvas) -> usize {
    if c.big { 5 } else { 6 }
}
