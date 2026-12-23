use super::*;
use crate::{
    clients,
    install::{Command, Event, Task},
};

impl App {
    pub(super) fn installing_from(&self, store: Store) -> bool {
        self.installation.as_ref().is_some_and(|t| t.store == store)
    }

    pub(super) fn prepare_install(&mut self, store: Store) {
        if self.installation.is_some() {
            self.open_install_progress();
            return;
        }
        if self.pc.searching()
            || self.import.is_some()
            || self.launch.is_some()
            || self.running.is_some()
        {
            self.status
                .set("Espera a que termine la búsqueda o la partida en curso.");
            return;
        }
        if self.installation_game(store).is_some() {
            self.hits.clear();
            self.status.clear();
            self.push(Page::ConfirmInstall(store));
        }
    }

    pub(super) fn begin_install(&mut self, store: Store) {
        if self.progress_available()
            || self.pc.searching()
            || self.import.is_some()
            || !self
                .layers
                .last()
                .is_some_and(|l| l.page == Page::ConfirmInstall(store))
        {
            return;
        }
        let Some(game) = self.installation_game(store) else {
            return;
        };
        self.pc.clients.acquire(store);
        if self.pc.browsing == Some(store) {
            self.pc.browsing = None;
        }
        match Task::start(game, store) {
            Ok(t) => {
                self.installation = Some(t);
                self.pop();
                if self
                    .layers
                    .last()
                    .is_some_and(|l| l.page == Page::ChooseClient)
                {
                    self.pop();
                }
                self.open_install_progress();
            }
            Err(e) => {
                self.pc.clients.release(store, 5, &self.games);
                self.status.set(e);
            }
        }
    }

    pub(super) fn open_install_progress(&mut self) {
        if self.installation.is_some() && !self.layers.iter().any(|l| l.page == Page::Installation)
        {
            self.status.clear();
            self.hits.clear();
            self.push(Page::Installation);
        }
    }

    pub(super) fn install_choices(&self) -> Vec<Choice> {
        let Some(task) = &self.installation else {
            return vec![];
        };
        let mut rows = vec![Choice::new(
            "Seguir navegando",
            "En segundo plano",
            Action::Back,
        )];
        if let Some(offer) = &task.state.offer {
            rows.push(Choice::new(
                &offer.button,
                if offer.locations.is_empty() {
                    "Ubicación del cliente"
                } else {
                    "Confirmar instalación"
                },
                Action::InstallCommand(Command::Confirm(offer.clone())),
            ));
            for (path, selected) in &offer.locations {
                rows.push(Choice::new(
                    path,
                    if *selected {
                        "Ubicación elegida"
                    } else {
                        "Elegir ubicación"
                    },
                    Action::InstallCommand(Command::Select(offer.clone(), path.clone())),
                ));
            }
        }
        rows.push(Choice::new(
            "Comprobar estado",
            "Actualizar",
            Action::InstallCommand(Command::Refresh),
        ));
        rows.push(Choice::new(
            "Ver cliente",
            task.store.name(),
            Action::ShowInstaller,
        ));
        rows.push(Choice::new(
            "Dejar de seguir",
            "No cancela la descarga",
            Action::StopInstall,
        ));
        rows
    }

    pub(super) fn show_installer(&mut self) {
        let Some(task) = &mut self.installation else {
            return;
        };
        let store = task.store;
        task.handed_off = true;
        let pids = clients::pids(store);
        self.clear_raise();
        if let Some(window) = os::find_game_window(|p| pids.contains(&p)) {
            unsafe {
                ShowWindowAsync(window, SW_RESTORE);
                SetForegroundWindow(window);
            }
        } else if let Err(e) = store.open() {
            self.status.set(e);
            return;
        }
        self.minimize();
    }

    pub(super) fn poll_install(&mut self) {
        while let Some(task) = &mut self.installation {
            let event = match task.events.try_recv() {
                Ok(e) => e,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Event::Failed("Se perdió el seguimiento de la instalación.".into())
                }
            };
            match event {
                Event::Changed(state) => {
                    if task.state.offer != state.offer
                        && let Some(layer) = self
                            .layers
                            .last_mut()
                            .filter(|l| l.page == Page::Installation)
                    {
                        layer.focus = 0;
                        self.hits.clear();
                    }
                    task.state = state;
                    self.repaint();
                }
                Event::ClientForeground(pid) => {
                    if !task.handed_off
                        && !self.mouse.busy()
                        && self.running.is_none()
                        && self.launch.is_none()
                        && os::window_pid(unsafe { GetForegroundWindow() }) == Some(pid)
                    {
                        self.show_from_controller();
                    }
                }
                Event::Failed(error) => {
                    self.end_install(Some(Err(error)));
                    return;
                }
                Event::Completed(game) => {
                    self.end_install(Some(Ok(*game)));
                    return;
                }
            }
        }
    }

    pub(super) fn end_install(&mut self, outcome: Option<Result<Game, String>>) {
        let Some(task) = self.installation.take() else {
            return;
        };
        let store = task.store;
        self.layers
            .retain(|l| !matches!(l.page, Page::Installation | Page::StopInstall));
        self.hits.clear();
        if self.header == Some(HeaderIcon::Progress) && !self.progress_available() {
            self.header = None;
        }
        let finished = matches!(outcome, Some(Ok(_)));
        let message = match outcome {
            Some(Ok(game)) => match self.record_install(&game, &task.game.source) {
                Ok(()) => format!("{} se instaló y está en Juegos.", game.name),
                Err(e) => format!("Instalado. No se pudo actualizar la biblioteca. {e}"),
            },
            Some(Err(error)) => format!("{} · {error}", store.name()),
            None => "Seguimiento detenido. La descarga puede continuar en el cliente.".into(),
        };
        if self.pc.playing != Some(store) {
            if finished {
                self.pc.clients.release(store, 20, &self.games);
            } else {
                self.pc.clients.abandon(store);
            }
        }
        self.status.set(message);
        self.repaint();
    }

    fn record_install(&mut self, game: &Game, source: &GameSource) -> Result<(), String> {
        let current = self.current().map(|g| g.id);
        self.db
            .record_install(game, self.games.iter().find(|g| g.source == game.source))?;
        for key in [source, &game.source] {
            self.installed_sources.insert(key.clone());
            self.unavailable_sources.remove(key);
            self.discovered.retain(|(g, _)| &g.source != key);
        }
        self.review_queued &= !self.discovered.is_empty();
        self.covers.retry_missing();
        self.reload(current);
        self.stats.request();
        if let Some((i, filter)) =
            self.layers
                .iter()
                .enumerate()
                .rev()
                .find_map(|(i, l)| match l.page {
                    Page::Collection(s) => Some((i, s)),
                    _ => None,
                })
        {
            let last = self.collection_rows(filter).count().saturating_sub(1);
            self.layers[i].focus = self.layers[i].focus.min(last);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reinstall_repairs_paths_keeps_customization_and_leaves_other_stores_available() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let old = Game {
            source: "gog:17".into(),
            name: "Mi título".into(),
            folder: r"C:\playbox-test-missing".into(),
            launch: r"C:\playbox-test-missing\demo.exe".into(),
            process: r"C:\playbox-test-missing\demo.exe".into(),
            args: "--fullscreen".into(),
            ..Game::default()
        };
        db.import(std::slice::from_ref(&old)).unwrap();
        let mut saved = db.games().unwrap().remove(0);
        saved.cover = "custom.jpg".into();
        db.save(&saved).unwrap();
        let installed = Game {
            name: "Demo".into(),
            folder: r"D:\Games".into(),
            launch: r"D:\Games\demo.exe".into(),
            process: r"D:\Games\demo.exe".into(),
            ..old.clone()
        };
        db.save_collection(
            &[
                installed.clone(),
                Game {
                    source: "123".into(),
                    name: "Demo".into(),
                    ..Game::default()
                },
            ],
            None,
        )
        .unwrap();
        let mut app = App::new(std::ptr::null_mut(), db, None).unwrap();
        app.unavailable_sources.insert(old.source.clone());
        app.open_collection();
        for _ in 0..2 {
            app.record_install(&installed, &old.source).unwrap();
        }
        assert_eq!(app.games.len(), 1);
        assert_eq!(app.filtered.len(), 1);
        let game = &app.games[0];
        assert_eq!(game.id, saved.id);
        assert_eq!(game.name, old.name);
        assert_eq!(game.launch, installed.launch);
        assert_eq!(game.process, installed.process);
        assert_eq!(game.args, old.args);
        assert_eq!(game.cover, saved.cover);
        assert_eq!(app.collection_rows(Some(Store::Gog)).count(), 0);
        assert_eq!(app.collection_rows(Some(Store::Steam)).count(), 1);
    }
}
