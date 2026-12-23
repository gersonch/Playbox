use super::*;

pub(super) fn modal(c: &mut Canvas, app: &mut App) {
    let Some(layer) = app.layers.last() else {
        return;
    };
    let (page, selected) = (layer.page, layer.focus);
    let chart_day = layer.chart_day;
    let menu_icon = layer.menu_icon;
    if page == Page::CoverPreview {
        cover_editor(c, app);
        return;
    }
    if page == Page::ManageGames {
        settings::manage_games(c, app, selected);
        return;
    }
    let (heading, context) = app.heading(page);
    let heading = heading.to_owned();
    let choices = app.choices();
    let key_mode = page == Page::Keyboard;
    let side_width = if page == Page::Menu { 113 } else { 0 };
    let width = if key_mode {
        864
    } else if page == Page::Menu {
        743
    } else if page == Page::Details {
        680
    } else if matches!(
        page,
        Page::Exit
            | Page::Hibernate
            | Page::DisconnectBluetooth
            | Page::FilterClients
            | Page::ChooseClient
    ) {
        630
    } else {
        904
    };
    let bar = if page == Page::Details {
        150
    } else if context.is_empty() {
        84
    } else {
        113
    };
    let row_h = 48;
    let chart_height = if page == Page::Details { 178 } else { 0 };
    let footer_height = 68;
    let max_rows = ((c.h - 36 - bar - chart_height - footer_height) / row_h).clamp(3, 8) as usize;
    // The power icons and their label depend on a minimum list height.
    let count = choices
        .len()
        .clamp(if page == Page::Menu { 3 } else { 1 }, max_rows);
    let height = if key_mode {
        478
    } else {
        bar + count as i32 * row_h + footer_height + chart_height
    };
    let area = r(
        (c.w - width) / 2,
        (c.h - height) / 2 + c.motion.lift(),
        width,
        height,
    );
    c.dialog_surface(area);
    c.title(r(area.x + 28, area.y + 17, area.w - 56, 50), &heading, 36);
    if !context.is_empty() {
        c.text(
            r(area.x + 29, area.y + 70, area.w - 58, 31),
            &context,
            16,
            false,
            INDIGO_MUTED,
            DT_LEFT,
        );
    }
    if key_mode {
        keyboard(c, app, area, selected);
    } else {
        let first = selected
            .saturating_sub(max_rows - 1)
            .min(choices.len().saturating_sub(max_rows));
        for (i, Choice(title, detail, _)) in choices.iter().enumerate().skip(first).take(max_rows) {
            let row = r(
                area.x + 27,
                area.y + bar + (i - first) as i32 * row_h,
                area.w - 54 - side_width,
                row_h - 4,
            );
            let active = i == selected && menu_icon.is_none() && chart_day.is_none();
            c.choice_surface(row, active, Some(Hit::Choice(i)));
            let details = if detail.is_empty() {
                0
            } else if page == Page::SearchProgress {
                row.w * 61 / 100
            } else if page == Page::Menu {
                row.w - 200
            } else {
                row.w * 45 / 100
            };
            c.text(
                r(row.x + 14, row.y, row.w - details - 26, row.h),
                title,
                19,
                false,
                LIGHT,
                DT_LEFT,
            );
            if details != 0 {
                c.text(
                    r(row.x + row.w - details - 14, row.y, details, row.h),
                    detail,
                    15,
                    false,
                    if active { LIGHT } else { INDIGO_MUTED },
                    DT_RIGHT,
                );
            }
            if !matches!(choices[i].2, crate::app::Action::Noop) {
                app.hits.push((c.rect(row), Hit::Choice(i)));
            }
        }
    }
    if page == Page::Menu {
        let side = r(area.x + area.w - 134, area.y + bar, 107, height - bar - 68);
        menu_icons(c, app, side, menu_icon);
    }
    let last_session = if page == Page::Details {
        app.selected_playtime().last_session
    } else {
        0
    };
    if page == Page::Details
        && let Some(game) = app.current()
    {
        playtime_labels(c, game, last_session, area.x + 32, area.y + 81, area.w - 64);
        let y = area.y + bar + count as i32 * row_h + 12;
        weekly_chart(c, app, r(area.x + 27, y, area.w - 54, 166), chart_day);
    }
    let prompts = app.input_prompts();
    let (accept, mut help) = if chart_day.is_some() {
        (None, "← →  Cambiar día     ↑  Volver a los botones".into())
    } else if key_mode && prompts == crate::app::InputPrompts::Desktop {
        (Some("Listo"), String::new())
    } else if key_mode {
        let (left, right) = prompts.page_keys();
        (
            Some("Escribir"),
            format!(
                "{} Borrar     {} Listo     {left} Mayús     {right} Símbolos",
                prompts.secondary(),
                prompts.alternate()
            ),
        )
    } else if menu_icon.is_some() {
        (Some("Elegir"), "←  Volver a la lista".into())
    } else if page == Page::Menu {
        (Some("Elegir"), "→  Acciones".into())
    } else {
        (Some("Elegir"), String::new())
    };
    if !app.status.text.is_empty() {
        help.clone_from(&app.status.text);
    }
    let footer = r(area.x + 28, area.y + area.h - 49, area.w - 56, 34);
    menu_footer(
        c,
        app,
        footer,
        accept,
        &help,
        if page == Page::Playing {
            "Minimizar"
        } else {
            "Volver"
        },
    );
}

pub(super) fn menu_footer(
    c: &mut Canvas,
    app: &mut App,
    area: Rect,
    accept: Option<&str>,
    help: &str,
    back_label: &str,
) {
    let prompts = app.input_prompts();
    let desktop = prompts == crate::app::InputPrompts::Desktop;
    let accept_width = if desktop { 48 } else { 25 };
    let back_width = if desktop { 35 } else { 25 };
    let back_text_width = if back_label == "Minimizar" { 73 } else { 61 };
    let back_button_width = back_width + back_text_width + 16;
    let back = r(
        area.x + area.w - back_button_width,
        area.y,
        back_button_width,
        area.h,
    );
    c.fill(r(area.x, area.y - 12, area.w, 1), LINE);
    c.control_surface(back, false);
    let badge = |x, width| r(x, area.y + 5, width, area.h - 10);
    c.keycap(badge(back.x + 6, back_width), prompts.back(), desktop);
    c.text(
        r(back.x + back_width + 16, area.y, back_text_width, area.h),
        back_label,
        16,
        false,
        LIGHT,
        DT_LEFT,
    );
    let mut help_x = area.x;
    if let Some(accept) = accept {
        c.keycap(badge(area.x, accept_width), prompts.accept(), desktop);
        let guide = if desktop && accept == "Elegir" {
            "Elegir · o clic"
        } else {
            accept
        };
        c.text(
            r(area.x + accept_width + 10, area.y, 115, area.h),
            guide,
            16,
            false,
            LIGHT,
            DT_LEFT,
        );
        help_x += 182;
    }
    c.text(
        r(help_x, area.y, back.x - help_x - 14, area.h),
        help,
        16,
        false,
        INDIGO_MUTED,
        DT_LEFT,
    );
    app.hits.push((c.rect(back), Hit::Back));
}

fn menu_icons(c: &mut Canvas, app: &mut App, side: Rect, selected: Option<MenuIcon>) {
    c.fill(r(side.x, side.y + 5, 1, side.h - 10), LINE);
    for (index, icon) in MenuIcon::ALL.into_iter().enumerate() {
        let button = r(side.x + 33, side.y + 2 + 56 * index as i32, 50, 47);
        let focused = Some(icon) == selected;
        if focused {
            c.focus_on(Hit::MenuIcon(icon), button, CONTROL_CORNERS);
        }
        c.control_surface(button, focused);
        let x = button.x + button.w / 2;
        let y = button.y + button.h / 2;
        let ink = if focused { LIGHT } else { INDIGO_MUTED };
        match icon {
            MenuIcon::Exit => {
                c.stroke(
                    &[
                        (x + 1, y - 10),
                        (x - 9, y - 10),
                        (x - 9, y + 10),
                        (x + 1, y + 10),
                    ],
                    ink,
                    2,
                );
                c.stroke(&[(x - 3, y), (x + 11, y)], ink, 2);
                c.stroke(&[(x + 5, y - 5), (x + 11, y), (x + 5, y + 5)], ink, 2);
            }
            MenuIcon::Hibernate => {
                c.stroke(&[(x, y - 12), (x, y - 2)], ink, 2);
                c.stroke(
                    &[
                        (x - 5, y - 8),
                        (x - 8, y - 5),
                        (x - 10, y - 1),
                        (x - 9, y + 4),
                        (x - 6, y + 8),
                        (x - 2, y + 10),
                        (x + 2, y + 10),
                        (x + 6, y + 8),
                        (x + 9, y + 4),
                        (x + 10, y - 1),
                        (x + 8, y - 5),
                        (x + 5, y - 8),
                    ],
                    ink,
                    2,
                );
            }
        }
        app.hits.push((c.rect(button), Hit::MenuIcon(icon)));
    }
    if let Some(icon) = selected {
        c.text(
            r(side.x + 8, side.y + 113, side.w - 8, 25),
            icon.label(),
            14,
            true,
            FOCUS,
            DT_CENTER,
        );
    }
}
