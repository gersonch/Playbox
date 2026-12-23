use super::*;

pub(super) fn library(c: &mut Canvas, app: &mut App, notice: u8) {
    let left = (c.w - c.w.min(1680)) / 2 + 55;
    let right = c.w - left;
    let width = right - left;
    c.logo(r(left, 21, 34, 34));
    let header_left = right - 46 - (HeaderIcon::ALL.len() as i32 - 1) * 52;
    let progress = app.progress_available();
    if progress {
        let caption = if let Some(l) = &app.launch {
            if l.failed {
                "Revisar inicio".to_owned()
            } else if let Some(p) = l.sample.percent {
                format!("↓   {p} %")
            } else {
                match l.sample.phase {
                    crate::updates::Phase::Paused => "En pausa",
                    crate::updates::Phase::Attention | crate::updates::Phase::Cancelled => {
                        "Revisar inicio"
                    }
                    crate::updates::Phase::Installing => "Instalando",
                    crate::updates::Phase::Verifying => "Verificando",
                    p if p.updating() => "Actualizando",
                    _ => "Preparando…",
                }
                .to_owned()
            }
        } else {
            if let Some(task) = app.installation.as_ref().filter(|_| app.running.is_none()) {
                if task.state.attention || task.state.offer.is_some() {
                    "Ver instalación".to_owned()
                } else if let Some(p) = task.state.percent {
                    format!("↓   {p} %")
                } else {
                    "Instalando".to_owned()
                }
            } else {
                "En ejecución".to_owned()
            }
        };
        c.button(
            app,
            r(header_left - 342, 21, 155, 38),
            &caption,
            app.header == Some(HeaderIcon::Progress),
            Hit::Header(HeaderIcon::Progress),
        );
    }
    if !app.player.is_empty() {
        c.text(
            r(
                left + 49,
                20,
                header_left - left - if progress { 410 } else { 250 },
                39,
            ),
            &format!("Hola, {}", app.player),
            18,
            false,
            LIGHT,
            DT_LEFT,
        );
    }
    c.input_indicator(header_left - 94, app.pad.in_use.then_some(app.pad.battery));
    c.text(
        r(header_left - 86, 20, 68, 40),
        &app.clock,
        18,
        false,
        LIGHT,
        DT_RIGHT,
    );
    for (index, icon) in HeaderIcon::ALL.into_iter().enumerate() {
        let button = r(header_left + index as i32 * 52, 20, 40, 40);
        c.button(app, button, "", app.header == Some(icon), Hit::Header(icon));
    }

    const RAIL_GUTTER: i32 = 10;
    let rail = r(
        left + RAIL_GUTTER,
        92,
        (width - RAIL_GUTTER * 2).min(1150),
        170,
    );
    carousel(c, app, rail);
    let lift = (44. * c.motion.actions.max(0.)).round() as i32;
    let top = 273 + ((c.h - 730).min(130) / 3) - lift;
    let buttons = app.action_focused && app.chart_day.is_none();
    let first_focused = buttons && app.action_selected == 0;
    let second_focused = buttons && app.action_selected == 1;
    if let Some(game) = app.current().cloned() {
        let last_session = app.selected_playtime().last_session;
        let drift = ((1.0 - c.motion.game) * 12.0).round() as i32 * c.motion.direction;
        let text_left = left + drift;
        let location = game.source.store.map_or("Local", Store::name);
        let loading = app.launch.as_ref().filter(|l| l.game.id == game.id);
        let state = loading.map_or_else(|| app.game_state(&game), |l| l.label());
        let active = state == "Abierto";
        let mut info = location.to_owned();
        if !matches!(state, "Abierto" | "Cerrado" | "Comprobando…") {
            info.push_str(&format!("   ·   {state}"));
        }
        if !game.note.is_empty() {
            info.push_str(&format!("   ·   {}", note_label(&game.note)));
        }
        let text_width = width - 24;
        c.text(
            r(text_left, top, text_width, 31),
            &info,
            18,
            false,
            INDIGO_MUTED,
            DT_LEFT,
        );
        c.title(r(text_left, top + 43, text_width, 60), &game.name, 43);
        playtime_labels(c, &game, last_session, text_left, top + 119, 416);
        if app.play_blocked() {
            let area = r(text_left, top + 188, 166, 43);
            c.veil_rounded(area, INDIGO_PANEL, 154, CONTROL_CORNERS);
            c.outline(area, CONTROL_CORNERS, INDIGO_EDGE, 1);
            let (x, y) = (area.x + 34, area.y + 21);
            c.outline(r(x - 5, y - 9, 10, 13), 9, MUTED, 2);
            c.tile(r(x - 8, y - 2, 16, 12), 4, MUTED, MUTED, 1);
            c.text(
                r(area.x + 43, area.y, 99, 43),
                "Jugar",
                16,
                false,
                MUTED,
                DT_CENTER,
            );
        } else {
            c.button(
                app,
                r(text_left, top + 188, 166, 43),
                if loading.is_some() {
                    "A   Ver progreso"
                } else if active {
                    "A   Volver al juego"
                } else {
                    "A   Jugar"
                },
                first_focused,
                Hit::Play,
            );
        }
        c.button(
            app,
            r(text_left + 178, top + 188, 58, 43),
            "",
            second_focused,
            Hit::Details,
        );
        if app
            .layers
            .last()
            .is_none_or(|layer| layer.page == Page::ManageGames)
        {
            let chart = r(text_left, top + 249, 492, 142 + lift);
            weekly_chart(c, app, chart, app.chart_day);
        }
    } else if app.collection_card_focused() {
        c.text(
            r(left, top, width, 35),
            "Colección",
            16,
            true,
            ACCENT,
            DT_LEFT,
        );
        c.text(
            r(left, top + 35, width, 80),
            "Biblioteca",
            43,
            false,
            LIGHT,
            DT_LEFT,
        );
        c.text(
            r(left, top + 119, width, 34),
            "Explora tus juegos disponibles para instalar.",
            19,
            false,
            MUTED,
            DT_LEFT,
        );
        c.button(
            app,
            r(left, top + 188, 194, 43),
            "A   Abrir biblioteca",
            first_focused,
            Hit::CollectionCard,
        );
        c.button(
            app,
            r(left + 206, top + 188, 128, 43),
            "X   Tiendas",
            second_focused,
            Hit::CollectionStores,
        );
    } else {
        c.text(
            r(left, top + 35, width, 80),
            "Sin resultados",
            47,
            true,
            LIGHT,
            DT_LEFT,
        );
    }
    c.fill(r(left, c.h - 49, width, 1), LINE);
    let hints = if app.header.is_some() {
        "← →  Cambiar     ↓  Volver al carrusel".to_owned()
    } else if app.chart_day.is_some() {
        "← →  Cambiar día     ↑  Volver a los botones".to_owned()
    } else if app.action_focused {
        format!(
            "← →  Acciones     {}  Elegir     ↓  Gráfico",
            app.input_prompts().accept()
        )
    } else {
        "← →  Tarjetas     ↑  Accesos rápidos     ↓  Acciones".to_owned()
    };
    c.text(
        r(left, c.h - 42, width * 65 / 100, 32),
        &hints,
        14,
        false,
        MUTED,
        DT_LEFT,
    );
    c.text(
        r(left + width * 65 / 100, c.h - 42, width * 35 / 100, 32),
        &format!(
            "{} en juego   ·   {}",
            duration(app.all_time()),
            app.screen_label()
        ),
        14,
        false,
        MUTED,
        DT_RIGHT,
    );
    if notice != 0 && app.layers.is_empty() {
        c.notice(r(right - 520, top + 242, 520, 36), &app.status.text, notice);
    }
}

// The selected card grows as the row moves. All positions are continuous, so
// repeated controller input can interrupt a transition without a page jump.
fn carousel(c: &mut Canvas, app: &mut App, area: Rect) {
    let count = app.rail_count();
    if count == 0 || area.w <= 0 {
        return;
    }
    let small = 78.0_f32;
    // Keep the same slots, scroll offset and size ratio between the selected
    // game and its neighbors while moving down to the buttons and chart.
    let card_focus = 1.0 + c.motion.actions.min(0.);
    let height_scale = 1.0 - 0.28 * c.motion.actions.max(0.);
    let extra = 34.0_f32 * card_focus;
    let gap = 10.0_f32;
    const FRAME_GUTTER: f32 = 6.0;
    let step = small + gap;
    let content_width = area.w as f32 - FRAME_GUTTER * 2.0;
    let position = c.motion.rail.clamp(0.0, (count - 1) as f32);
    let whole = position.floor() as usize;
    let fraction = position - whole as f32;
    let geometry = |index: usize| {
        let weight = (1.0 - (index as f32 - position).abs()).max(0.0) * card_focus;
        let before = if whole < index { 1.0 - fraction } else { 0.0 }
            + if whole + 1 < index { fraction } else { 0.0 };
        (index as f32 * step + extra * before, small + extra * weight)
    };
    let center = |index: usize| {
        let (x, w) = geometry(index);
        x + w / 2.0
    };
    let focus_center =
        center(whole) * (1.0 - fraction) + center((whole + 1).min(count - 1)) * fraction;
    let total = count as f32 * step - gap + extra;
    let scroll = (focus_center - content_width * 0.24).clamp(0.0, (total - content_width).max(0.0));
    app.visible = ((content_width / step) as usize).max(1);
    let first = ((scroll / step).floor() as usize).saturating_sub(2);
    let last = (((scroll + content_width) / step).ceil() as usize + 2).min(count);
    let clip = c.rect(r(area.x, area.y - 3, area.w, area.h + 3));
    let saved = unsafe { SaveDC(c.dc) };
    if saved != 0 {
        unsafe {
            IntersectClipRect(c.dc, clip.left, clip.top, clip.right, clip.bottom);
        }
    }
    for index in first..last {
        let (x, w) = geometry(index);
        let x = area.x + FRAME_GUTTER as i32 + (x - scroll).round() as i32;
        let w = w.round() as i32;
        let full_height = w * 3 / 2 - 2;
        let h = (full_height as f32 * height_scale).round() as i32;
        let tile = r(x, area.y, w, h);
        if tile.x + tile.w <= area.x || tile.x >= area.x + area.w {
            continue;
        }
        c.tile(tile, 8, INDIGO_CONTROL, INDIGO_EDGE, 1);
        if app.header.is_none() && !app.action_focused && index == app.rail_position() {
            c.focus_on(Hit::Card(index), tile, 8);
        }
        let art = tile.inset(4);
        if index == app.filtered.len() {
            collection_card(c, tile);
        } else {
            c.fill(art, BG);
            let game = &app.games[app.filtered[index]];
            if let Some(cover) = app.covers.for_game(game) {
                // Keep the original artwork scale and crop the top and bottom equally.
                let cut = full_height - h;
                let saved_art = if cut > 0 { unsafe { SaveDC(c.dc) } } else { 0 };
                if saved_art != 0 {
                    let clip = c.rect(art);
                    unsafe {
                        IntersectClipRect(c.dc, clip.left, clip.top, clip.right, clip.bottom)
                    };
                    c.cover(
                        r(art.x, art.y - cut / 2, art.w, art.h + cut),
                        cover,
                        game.crop,
                    );
                    unsafe { RestoreDC(c.dc, saved_art) };
                } else {
                    c.cover(art, cover, game.crop);
                }
            } else {
                placeholder(c, art, &game.name, game.id);
            }
            if let Some(l) = app.launch.as_ref().filter(|l| l.game.id == game.id) {
                c.fill(r(art.x, art.y + art.h - 6, art.w, 6), INDIGO_CONTROL);
                if let Some(p) = l.sample.percent {
                    c.fill(
                        r(art.x, art.y + art.h - 6, art.w * i32::from(p) / 100, 6),
                        FOCUS,
                    );
                } else {
                    for x in (0..art.w - 4).step_by(9) {
                        c.fill(r(art.x + x, art.y + art.h - 5, 4, 4), ACCENT);
                    }
                }
            }
        }
        let hit = r(
            tile.x.max(area.x),
            tile.y,
            (tile.x + tile.w).min(area.x + area.w) - tile.x.max(area.x),
            tile.h,
        );
        app.hits.push((
            c.rect(hit),
            if index == app.filtered.len() {
                Hit::CollectionCard
            } else {
                Hit::Card(index)
            },
        ));
    }
    if saved != 0 {
        unsafe {
            RestoreDC(c.dc, saved);
        }
    }
}
