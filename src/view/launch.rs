use super::*;

pub(super) fn launch_screen(c: &mut Canvas, app: &mut App) {
    let Some(launch) = &app.launch else { return };
    let Some(layer) = app.layers.last() else {
        return;
    };
    let steps = layer.page == Page::LaunchSteps;
    let focus = layer.focus;
    let left = (c.w - c.w.min(1620)) / 2 + 68;
    let right = c.w - left;
    let top = c.h - 358 + c.motion.lift();
    let width = (right - left).min(if steps { 630 } else { 790 });
    let store = launch.store.map_or("Local", Store::name);
    c.logo(r(left, 27, 37, 37));
    c.text(
        r(right - 100, 24, 100, 42),
        &app.clock,
        18,
        false,
        LIGHT,
        DT_RIGHT,
    );
    c.fill(r(left, top + 11, 24, 1), INDIGO_ACCENT);
    c.text(
        r(left + 36, top - 4, width - 36, 31),
        &store.to_uppercase(),
        15,
        false,
        INDIGO_ACCENT,
        DT_LEFT,
    );
    c.title(
        r(left, top + 24, width + 12, 79),
        &launch.game.name,
        if launch.game.name.chars().count() > 23 {
            39
        } else {
            51
        },
    );
    c.text(
        r(left, top + 117, width - 96, 36),
        launch.label(),
        21,
        false,
        LIGHT,
        DT_LEFT,
    );
    let y = top + 170;
    c.fill(r(left, y, width, 5), LINE);
    if let Some(percent) = launch.sample.percent {
        c.text(
            r(left + width - 95, top + 117, 95, 36),
            &format!("{percent} %"),
            21,
            true,
            WHITE,
            DT_RIGHT,
        );
        let done = width * i32::from(percent) / 100;
        if done > 0 {
            c.fill(r(left, y, done.max(5), 5), INDIGO_ACCENT);
        }
    } else if launch.indeterminate() {
        // An indeterminate light travels across the rail without implying a percentage.
        let t = if app.motion.enabled {
            launch.since.elapsed().as_secs_f32()
        } else {
            0.0
        };
        let x = ((t * 1.25).sin() * 0.5 + 0.5) * (width - 90) as f32;
        c.fill(r(left + x as i32, y, 90, 5), INDIGO_ACCENT);
    }
    c.text(
        r(left, top + 184, width, 40),
        &launch.detail(),
        16,
        false,
        MUTED,
        DT_LEFT,
    );
    if steps {
        let x = right - 409 + c.motion.lift() * 2;
        let y = (c.h - 470) / 2;
        c.dialog_surface(r(x, y, 419, 470));
        c.title(r(x + 28, y + 17, 363, 54), "Estado del lanzamiento", 31);
        c.fill(r(x + 32, y + 85, 355, 1), LINE);
        let history = &launch.history;
        let start = history.len().saturating_sub(5);
        for (i, p) in history[start..].iter().enumerate() {
            let current = i + start + 1 == history.len();
            let cy = y + 122 + i as i32 * 53;
            if !current {
                c.fill(r(x + 44, cy + 11, 1, 33), LINE);
            }
            c.dot(
                r(x + 38, cy - 6, 12, 12),
                if current { WHITE } else { INDIGO_ACCENT },
            );
            if current {
                c.outline(r(x + 34, cy - 10, 20, 20), 20, ACCENT, 1);
            }
            c.text(
                r(x + 68, cy - 20, 325, 40),
                if current { launch.label() } else { p.label() },
                16,
                current,
                if current { WHITE } else { MUTED },
                DT_LEFT,
            );
        }
        c.button(
            app,
            r(x + 33, y + 397, 147, 43),
            "B   Volver",
            true,
            Hit::Back,
        );
    } else if layer.page == Page::Launch {
        let mut x = left;
        for (i, Choice(title, _, action)) in app.choices().into_iter().enumerate() {
            let w = match action {
                crate::app::Action::Update(crate::updates::Control::Cancel) => 245,
                crate::app::Action::StopLaunch => 191,
                crate::app::Action::ViewClient => 169,
                _ => 144,
            };
            c.button(
                app,
                r(x, top + 255, w, 47),
                &title,
                focus == i,
                Hit::Choice(i),
            );
            x += w + 15;
        }
    }
}
