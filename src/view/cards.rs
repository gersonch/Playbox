use super::*;

pub(super) fn game_card(
    c: &mut Canvas,
    tile: Rect,
    game: &Game,
    cover: Option<&Cover>,
    selected: bool,
    source: Option<&str>,
) {
    let caption = if source.is_some() { 49 } else { 38 };
    let art_height = (tile.h - caption) / 3 * 3;
    let picture = r(tile.x + 5, tile.y + 5, tile.w - 10, art_height);
    if let Some(cover) = cover {
        c.fill(picture, BG);
        c.cover(picture, cover, game.crop);
    } else {
        placeholder(c, picture, &game.name, game.id);
    }
    let text_y = tile.y + tile.h - caption + 6;
    if game.favorite && source.is_none() {
        let badge = r(tile.x + tile.w - 26, text_y, 20, 28);
        c.text(badge, "★", 13, true, ACCENT, DT_CENTER);
    }
    let title_width = tile.w
        - if game.favorite && source.is_none() {
            40
        } else {
            18
        };
    c.text(
        r(tile.x + 9, text_y, title_width, 27),
        &game.name,
        15,
        selected,
        if selected { LIGHT } else { MUTED },
        DT_LEFT,
    );
    if let Some(source) = source {
        c.text(
            r(tile.x + 9, text_y + 23, tile.w - 18, 17),
            source,
            13,
            false,
            MUTED,
            DT_LEFT,
        );
    }
}

pub(super) fn collection_card(c: &mut Canvas, tile: Rect) {
    let x = tile.x + (tile.w - 18) / 2;
    let y = tile.y + tile.h * 35 / 100;
    c.outline(r(x, y, 18, 18), 2, INDIGO_ACCENT, 1);
    for line in [6, 12] {
        c.fill(r(x + 1, y + line, 16, 1), INDIGO_ACCENT);
    }
    c.text(
        r(tile.x + 4, tile.y + tile.h * 61 / 100, tile.w - 8, 26),
        "Biblioteca",
        14,
        false,
        LIGHT,
        DT_CENTER,
    );
}

pub(super) fn placeholder(c: &mut Canvas, area: Rect, name: &str, id: i64) {
    let palettes = [
        (rgb(31, 40, 66), rgb(63, 85, 136)),
        (rgb(45, 34, 73), rgb(82, 69, 132)),
        (rgb(57, 40, 63), rgb(113, 69, 106)),
        (rgb(29, 55, 68), rgb(58, 102, 123)),
    ];
    let (base, line) = palettes[id.unsigned_abs() as usize % palettes.len()];
    c.fill(area, base);
    let x = area.x + area.w / 2;
    let y = area.y + area.h / 2;
    for percent in [31, 40] {
        let radius = area.w.min(area.h) * percent / 100;
        c.stroke(
            &[
                (x - radius, y),
                (x, y - radius),
                (x + radius, y),
                (x, y + radius),
                (x - radius, y),
            ],
            line,
            1,
        );
    }
    let label: String = name
        .split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    c.text(
        r(area.x, y - 26, area.w, 52),
        &label,
        34,
        true,
        LIGHT,
        DT_CENTER,
    );
}
