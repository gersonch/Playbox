use super::*;

pub(super) fn cover_editor(c: &mut Canvas, app: &mut App) {
    let Some((path, crop)) = app.cover_preview.clone() else {
        return;
    };
    let area = r((c.w - 888) / 2, (c.h - 546) / 2 + c.motion.lift(), 888, 546);
    c.dialog_surface(area);
    c.title(
        r(area.x + 28, area.y + 17, area.w - 56, 50),
        "Vista previa de la carátula",
        36,
    );

    let preview = r(area.x + 32, area.y + 105, 300, 370);
    let picture = preview.inset(5).fit(2, 3);
    c.tile(preview, CONTROL_CORNERS, BG, INDIGO_EDGE, 1);
    let image = match &app.online_preview {
        Some(lookup) => app.covers.get_online(lookup, false),
        None => app.covers.get(&path),
    };
    let loaded = if let Some(image) = image {
        c.cover(picture, image, crop);
        true
    } else {
        let message = match (app.online_preview.is_some(), app.covers.failed(&path)) {
            (true, true) => "Sin carátula en Internet",
            (true, false) => "Buscando carátula…",
            (false, true) => "Imagen no disponible",
            (false, false) => "Cargando imagen…",
        };
        c.text(
            r(area.x + 46, area.y + 275, 272, 40),
            message,
            17,
            false,
            MUTED,
            DT_CENTER,
        );
        false
    };
    let left = area.x + 366;
    let prompts = app.input_prompts();
    let (less, more) = prompts.page_keys();
    let controls = [
        (
            "Mover el recorte",
            if app.pad.in_use {
                "Cruceta o stick izquierdo".into()
            } else {
                "← ↑ ↓ →".into()
            },
        ),
        ("Acercar o alejar", format!("{less} / {more}")),
        ("Restablecer", prompts.secondary().to_owned()),
    ];
    for (index, (title, detail)) in controls.iter().enumerate() {
        let y = area.y + 135 + 65 * index as i32;
        c.text(r(left, y, 470, 27), title, 19, false, LIGHT, DT_LEFT);
        c.text(
            r(left, y + 28, 470, 26),
            detail,
            16,
            false,
            INDIGO_MUTED,
            DT_LEFT,
        );
    }
    c.text(
        r(left, area.y + 345, 470, 26),
        &format!("Zoom {}%", crop.zoom),
        18,
        false,
        INDIGO_ACCENT,
        DT_LEFT,
    );
    c.button(
        app,
        r(left, area.y + 423, 160, 46),
        "Restablecer",
        false,
        Hit::ResetCrop,
    );
    if loaded {
        c.button(
            app,
            r(left + 173, area.y + 423, 182, 46),
            "A  Usar recorte",
            true,
            Hit::ApplyCrop,
        );
    }
    let status = app.status.text.clone();
    dialogs::menu_footer(
        c,
        app,
        r(area.x + 28, area.y + area.h - 49, area.w - 56, 34),
        None,
        &status,
        "Volver",
    );
}
