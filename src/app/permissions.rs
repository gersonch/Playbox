use super::*;
use crate::permissions::{Entry, approved, inspect};

pub(super) struct Review {
    id: i64,
    entries: Vec<Entry>,
    entry: usize,
    reason: Option<&'static str>,
    bound: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn controller_can_review_and_leave_permissions_without_registering_anything() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let file = std::env::current_exe().unwrap();
        let id = db
            .save(&Game {
                name: "Prueba".into(),
                launch: file.to_string_lossy().into_owned(),
                ..Game::default()
            })
            .unwrap();
        let mut app = App::new(std::ptr::null_mut(), db, None).unwrap();
        app.controller_input(XINPUT_GAMEPAD_X, None, true);
        for _ in 0..2 {
            app.controller_input(XINPUT_GAMEPAD_DPAD_DOWN, None, true);
        }
        app.controller_input(XINPUT_GAMEPAD_A, None, true);
        assert!(app.layers.last().unwrap().page == Page::Permissions);
        assert!(matches!(app.choices()[0].2, Action::PermissionEntry(0)));
        app.input(Input::Accept);
        assert!(app.layers.last().unwrap().page == Page::PermissionEntry);
        assert!(matches!(app.choices()[0].2, Action::Back));
        app.input(Input::Back);
        app.input(Input::Down);
        app.input(Input::Accept);
        assert!(app.layers.last().unwrap().page == Page::PreviousApproval);
        assert_eq!(app.choices().len(), 1);
        app.input(Input::Back);
        app.input(Input::Back);
        assert!(app.layers.last().unwrap().page == Page::Details);
        assert!(app.db.setting(&approved::key(id)).is_empty());
    }
}
impl App {
    pub(super) fn permissions(&mut self, open: bool) {
        let Some(game) = self.current() else { return };
        if self.layers.iter().any(|l| l.page == Page::Form)
            && (self.draft.id != game.id
                || self.draft.launch != game.launch
                || self.draft.args != game.args
                || self.draft.process != game.process
                || self.draft.folder != game.folder)
        {
            self.status
                .set("Guarda primero los cambios del ejecutable.");
            return;
        }
        let review = Review {
            id: game.id,
            entries: inspect(game, &self.db),
            entry: 0,
            reason: approved::eligible(game).err(),
            bound: !self.db.setting(&approved::key(game.id)).is_empty(),
        };
        self.permission_review = Some(review);
        self.status.clear();
        self.hits.clear();
        if open {
            self.push(Page::Permissions)
        } else if let Some(l) = self.layers.last_mut() {
            l.focus = 0;
        }
    }
    pub(super) fn permission_entry(&mut self, i: usize) {
        let Some(review) = &mut self.permission_review else {
            return;
        };
        if i >= review.entries.len() {
            return;
        }
        review.entry = i;
        self.status.clear();
        self.push(Page::PermissionEntry);
    }
    pub(super) fn permission_heading(&self, page: Page) -> (&'static str, String) {
        let Some(r) = &self.permission_review else {
            return ("Permisos", String::new());
        };
        match page {
            Page::PermissionEntry => {
                let entry = &r.entries[r.entry];
                let title = if entry.restore.is_some() {
                    "¿Restaurar la marca de administrador?"
                } else if entry.can_remove() {
                    "¿Quitar la marca de administrador?"
                } else {
                    "Permisos del archivo"
                };
                (title, entry.path.to_string_lossy().into_owned())
            }
            Page::PreviousApproval => (
                "Autorización previa",
                r.reason.map(str::to_owned).unwrap_or_else(|| {
                    format!(
                        "Windows debe tener una tarea aprobada para este juego · {}",
                        approved::name(r.id)
                    )
                }),
            ),
            _ => (
                "Permisos de ejecución",
                format!(
                    "{}  ·  {}",
                    self.current().map_or("Juego", |g| &g.name),
                    if r.bound {
                        "Autorización vinculada"
                    } else {
                        "Inicio normal de Windows"
                    }
                ),
            ),
        }
    }
    pub(super) fn permission_choices(&self, page: Page) -> Vec<Choice> {
        let Some(review) = &self.permission_review else {
            return Vec::new();
        };
        let mut rows = vec![];
        let back = Choice::new("Volver", "", Action::Back);
        match page {
            Page::Permissions => {
                for (i, e) in review.entries.iter().enumerate() {
                    let name = e.path.file_name().unwrap_or_default().to_string_lossy();
                    let label = if e.restore.is_some() {
                        "Inicio normal · Restaurar marca"
                    } else {
                        e.label()
                    };
                    rows.push(Choice::new(name, label, Action::PermissionEntry(i)));
                }
                let state = if review.bound {
                    "Vinculada"
                } else if review.reason.is_some() {
                    "No aplicable"
                } else {
                    "Verificar en Windows"
                };
                rows.push(Choice::new(
                    "Autorización previa",
                    state,
                    Action::PreviousApproval,
                ));
                rows.push(Choice::new(
                    "Revisar de nuevo",
                    "",
                    Action::RefreshPermissions,
                ));
                rows.push(back);
            }
            Page::PermissionEntry => {
                let e = &review.entries[review.entry];
                rows.push(Choice::new("Volver", e.label(), Action::Back));
                if !self.in_progress(review.id) && (e.restore.is_some() || e.can_remove()) {
                    let label = if e.restore.is_some() {
                        "Restaurar marca de administrador"
                    } else {
                        "Quitar marca de administrador"
                    };
                    rows.push(Choice::new(
                        label,
                        "Toda tu cuenta · Incluye otros juegos del cliente",
                        Action::ChangePermission,
                    ));
                }
            }
            Page::PreviousApproval => {
                rows.push(back);
                if review.bound {
                    rows.push(Choice::new(
                        "Desvincular de Playbox",
                        "Conservar tarea de Windows",
                        Action::UnlinkApproval,
                    ));
                } else if review.reason.is_none() && !self.in_progress(review.id) {
                    rows.push(Choice::new(
                        "Verificar y vincular tarea",
                        approved::name(review.id),
                        Action::LinkApproval,
                    ));
                }
            }
            _ => {}
        }
        rows
    }
    pub(super) fn change_permission(&mut self) {
        let Some(review) = &self.permission_review else {
            return;
        };
        if self.in_progress(review.id) || self.current().is_none_or(|g| g.id != review.id) {
            return;
        }
        let change = review.entries[review.entry].change(&self.db);
        self.pop();
        self.permissions(false);
        self.status.set(change.err().unwrap_or_else(|| {
            "Cambio guardado. Cierra el cliente y vuelve a abrirlo para aplicarlo.".into()
        }));
    }
    pub(super) fn bind_approval(&mut self, enable: bool) {
        let (Some(game), Some(r)) = (self.current(), &self.permission_review) else {
            return;
        };
        if game.id != r.id {
            return;
        }
        if enable && let Err(reason) = approved::verify(game, false) {
            self.status.set(reason);
            return;
        }
        let value = if enable { &game.launch } else { "" };
        if let Err(e) = self.db.set(&approved::key(game.id), value) {
            self.status.set(e);
            return;
        }
        self.pop();
        self.permissions(false);
        self.status.set(if enable {
            "Tarea comprobada. Se verificará al iniciar el juego."
        } else {
            "Se restauró el inicio normal de Playbox."
        });
    }
}
