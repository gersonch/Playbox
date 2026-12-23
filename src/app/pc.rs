use super::*;
use crate::clients::{self, Manager, Outcome, Report, Search};

struct Entry {
    store: Store,
    result: String,
    close: String,
}

#[derive(Default)]
pub(super) struct Pc {
    pub(super) clients: Manager,
    pub(super) playing: Option<Store>,
    pub(super) browsing: Option<Store>,
    rows: Vec<Entry>,
    index: usize,
    worker: Option<Search>,
    deadline: Option<Instant>,
    stopped: bool,
}

impl Pc {
    pub(super) fn searching(&self) -> bool {
        self.index < self.rows.len() && !self.stopped
    }
    pub(super) fn info(&self) -> String {
        if self.searching() {
            let step = if self.worker.is_some() {
                "Consultando"
            } else {
                "Comprobando el cierre de"
            };
            format!(
                "{} de {}   ·   {step} {}…",
                self.index + 1,
                self.rows.len(),
                self.rows[self.index].store.name()
            )
        } else if self.stopped {
            "Búsqueda detenida. Se conservaron los resultados anteriores.".into()
        } else {
            "Búsqueda finalizada. La colección depende de los datos locales de cada cliente.".into()
        }
    }
    pub(super) fn choices(&self) -> Vec<Choice> {
        let mut rows = if self.searching() {
            vec![Choice::new(
                "Detener búsqueda",
                "Conservar lo encontrado",
                Action::StopSearch,
            )]
        } else {
            vec![
                Choice::new(
                    "Ver Biblioteca",
                    "Juegos sin instalar",
                    Action::ShowResults(None),
                ),
                Choice::new("Volver a Juegos", "Instalados", Action::ReturnHome),
            ]
        };
        for entry in &self.rows {
            let title = if entry.close.is_empty() {
                entry.store.name().into()
            } else {
                format!("{} · {}", entry.store.name(), entry.close)
            };
            rows.push(Choice::new(
                title,
                &entry.result,
                if self.searching() {
                    Action::Noop
                } else {
                    Action::ShowResults(Some(entry.store))
                },
            ));
        }
        rows
    }
}

impl App {
    pub(super) fn hold_game_client(&mut self, next: Option<Store>) {
        if let Some(previous) = self.pc.browsing.take().filter(|s| Some(*s) != next) {
            self.pc.clients.release(previous, 5, &self.games);
        }
        if self.pc.playing != next {
            self.release_game_client();
            if let Some(store) = next {
                self.pc.clients.acquire(store);
            }
            self.pc.playing = next;
        }
    }
    pub(super) fn release_game_client(&mut self) {
        if let Some(store) = self.pc.playing.take()
            && !self.installing_from(store)
        {
            // Give cloud saves time to start before probing for idle clients.
            self.pc.clients.release(store, 20, &self.games);
        }
    }

    pub(super) fn start_pc_search(&mut self, only: Option<Store>) {
        if self.pc.searching() || self.import.is_some() || self.progress_available() {
            self.status
                .set("Espera a que termine la búsqueda, instalación o partida en curso.");
            return;
        }
        self.status.clear();
        self.pc.rows = Store::ALL
            .into_iter()
            .filter(|&s| only.is_none_or(|choice| choice == s))
            .map(|store| Entry {
                store,
                result: "Pendiente".into(),
                close: String::new(),
            })
            .collect();
        self.pc.index = 0;
        self.pc.stopped = false;
        self.hits.clear();
        self.push(Page::SearchProgress);
        self.begin_store();
    }
    fn begin_store(&mut self) {
        if !self.pc.searching() {
            return;
        }
        let entry = &mut self.pc.rows[self.pc.index];
        entry.result = "Buscando juegos…".into();
        if !self.pc.clients.acquire(entry.store) {
            entry.close = "Ya abierto".into();
        }
        self.pc.worker = Some(Search::start(entry.store, self.games.clone()));
        self.pc.deadline = Some(Instant::now() + Duration::from_secs(40));
    }
    pub(super) fn stop_pc_search(&mut self) {
        if !self.pc.searching() {
            return;
        }
        if let Some(worker) = self.pc.worker.take() {
            worker.cancel();
            let store = self.pc.rows[self.pc.index].store;
            self.pc.clients.release(store, 6, &self.games);
        }
        self.pc.stopped = true;
        for entry in self.pc.rows.iter_mut().skip(self.pc.index) {
            if matches!(entry.result.as_str(), "Pendiente" | "Buscando juegos…") {
                entry.result = "Omitido".into()
            }
        }
        self.pc.deadline = None;
        self.reset_pc_focus();
    }
    fn reset_pc_focus(&mut self) {
        if let Some(layer) = self.layers.last_mut() {
            layer.focus = 0;
        }
        self.hits.clear();
        self.repaint();
    }
    fn advance_store(&mut self) {
        self.pc.index += 1;
        self.pc.deadline = None;
        self.begin_store();
        self.reset_pc_focus();
    }
    pub(super) fn poll_pc(&mut self) {
        for (store, event) in self.pc.clients.poll() {
            let close = match event {
                Outcome::Closed => "Cerrado",
                Outcome::Busy => "Ocupado",
                Outcome::Tray => "Sigue abierto",
                Outcome::Unverified => "Sin verificar",
            };
            if let Some(entry) = self.pc.rows.iter_mut().find(|e| e.store == store) {
                entry.close = close.into();
            }
            if self.pc.searching()
                && self.pc.worker.is_none()
                && self.pc.rows[self.pc.index].store == store
            {
                self.advance_store();
            } else if self
                .layers
                .last()
                .is_some_and(|l| l.page == Page::SearchProgress)
            {
                self.repaint();
            } else if event == Outcome::Tray {
                self.status.set(format!(
                    "{} sigue abierto tras pedirle que salga.",
                    store.name()
                ));
                self.repaint();
            }
        }
        if !self.pc.searching() {
            return;
        }
        let timed_out = self.pc.deadline.is_some_and(|t| Instant::now() >= t);
        let Some(worker) = &self.pc.worker else {
            if timed_out {
                self.pc.rows[self.pc.index].close = "Cierre pendiente".into();
                self.advance_store();
            }
            return;
        };
        let step = self.pc.index;
        let store = self.pc.rows[step].store;
        let result = match worker.result.try_recv() {
            Ok(report) => self.save_store_report(store, report),
            Err(mpsc::TryRecvError::Empty) if !timed_out => return,
            _ => {
                worker.cancel();
                Err("No se pudo completar la lectura".to_owned())
            }
        };
        self.pc.worker = None;
        self.pc.rows[step].result = result.unwrap_or_else(|e| format!("Error · {e}"));
        if !self.active
            && os::window_pid(unsafe { GetForegroundWindow() })
                .is_some_and(|pid| clients::pids(store).contains(&pid))
        {
            self.show_from_controller();
        }
        if self.pc.clients.release(store, 1, &self.games) {
            self.pc.deadline = Some(Instant::now() + Duration::from_secs(9));
            self.pc.rows[step].close = "Comprobando".into();
            self.repaint();
        } else {
            self.advance_store();
        }
    }

    fn save_store_report(&mut self, store: Store, report: Report) -> Result<String, String> {
        let Report { scan, source } = report;
        let current = self.current().map(|game| game.id);
        let found = scan.installed.len();
        let games: Vec<_> = scan
            .installed
            .iter()
            .filter(|g| {
                !self
                    .games
                    .iter()
                    .any(|old| old.source.is_local() && library::already_added(g, old))
            })
            .cloned()
            .collect();
        self.db.import(&games)?;
        self.sync_collections(&scan.collections)?;
        self.installed_sources.retain(|s| s.store != Some(store));
        self.installed_sources
            .extend(scan.installed.iter().map(|g| g.source.clone()));
        self.unavailable_sources.retain(|s| s.store != Some(store));
        self.unavailable_sources.extend(scan.unavailable);
        self.discovered
            .retain(|(g, _)| g.source.store != Some(store));
        self.review_queued &= !self.discovered.is_empty();
        self.covers.retry_missing();
        self.reload(current);
        self.stats.request();
        let other = self.cards_for_store(Some(store)).len();
        let installed = if found == 1 {
            "1 instalado".into()
        } else {
            format!("{found} instalados")
        };
        Ok(format!("{installed} · {other} en Biblioteca · {source}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn game(id: &str) -> Game {
        Game {
            source: id.into(),
            name: id.into(),
            ..Game::default()
        }
    }
    #[test]
    fn quiet_startup_populates_steam_and_epic_and_survives_missing_caches() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.import(&[game("42"), game("epic:installed")]).unwrap();
        db.save_collection(&[game("gog:1")], None).unwrap();
        let mut app = App::new(std::ptr::null_mut(), db, None).unwrap();
        for pass in 0..3 {
            let (send, receive) = mpsc::channel();
            let collections = if pass == 2 {
                vec![(Store::Epic, vec![])]
            } else {
                vec![
                    (Store::Steam, vec![game("42"), game("43")]),
                    (
                        Store::Epic,
                        vec![game("epic:installed"), game("epic:other")],
                    ),
                ]
            };
            send.send(stores::Discovery {
                installed: vec![game("42"), game("epic:installed")],
                collections,
                unavailable: HashSet::new(),
            })
            .unwrap();
            app.import = Some(receive);
            app.import_done(true);
            assert!(app.layers.is_empty());
            assert_eq!(app.filtered.len(), 2);
            assert_eq!(app.db.store_collection().unwrap().len(), 5);
            for (store, expected) in [
                (Store::Steam, "43"),
                (Store::Epic, "epic:other"),
                (Store::Gog, "gog:1"),
            ] {
                let cards = app.cards_for_store(Some(store));
                assert_eq!(cards.len(), 1);
                assert_eq!(cards[0].source, expected.into());
            }
        }
    }
    #[test]
    fn targeted_passes_preserve_other_stores_and_hidden_games() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.import(&[game("42")]).unwrap();
        let mut app = App::new(std::ptr::null_mut(), db, None).unwrap();
        app.installed_sources.insert("42".into());
        for _ in 0..2 {
            app.save_store_report(
                Store::Epic,
                Report {
                    scan: stores::Discovery {
                        installed: vec![game("epic:a")],
                        collections: vec![(Store::Epic, vec![game("epic:a"), game("epic:b")])],
                        unavailable: HashSet::new(),
                    },
                    source: "Cuenta local",
                },
            )
            .unwrap();
        }
        assert_eq!(app.filtered.len(), 2);
        let id = app
            .games
            .iter()
            .find(|g| g.source.legacy_key() == "epic:a")
            .unwrap()
            .id;
        app.db.set_hidden(id, true).unwrap();
        assert!(app.installed_sources.contains(&"42".into()));
        let items = app.collection_cards();
        assert_eq!(
            items
                .iter()
                .filter(|g| g.source.legacy_key() == "epic:b")
                .count(),
            1
        );
        assert!(!items.iter().any(|g| g.source.legacy_key() == "epic:a"));
        app.apply_discovery(stores::Discovery {
            installed: vec![game("42"), game("epic:a")],
            collections: vec![(Store::Gog, vec![game("gog:1")])],
            unavailable: HashSet::new(),
        })
        .unwrap();
        assert!(
            app.collection_cards()
                .iter()
                .any(|g| g.source.legacy_key() == "epic:b")
        );
        assert_eq!(app.db.store_collection().unwrap().len(), 3);
        assert_eq!(app.filtered.len(), 1);
        assert!(
            !app.collection_cards()
                .iter()
                .any(|g| g.source.legacy_key() == "epic:a")
        );
        app.action(Action::ShowResults(Some(Store::Epic)));
        assert_eq!(app.collection_cards().len(), 1);
        assert_eq!(app.collection_cards()[0].source.legacy_key(), "epic:b");
        app.input(Input::Back);
        app.open_collection();
        assert!(app.collection_cards().len() > 1);
    }
}
