use super::*;
use crate::playtime::{self, Snapshot};

#[derive(Default)]
pub(super) struct Sync {
    pending: bool,
    last: Option<Instant>,
    retry: Option<Instant>,
    worker: Option<Receiver<Vec<Snapshot>>>,
}

impl Sync {
    pub(super) fn request(&mut self) {
        self.pending = true;
    }

    pub(super) fn after_game(&mut self) {
        self.request();
        // The client may write its cache after the game window has closed.
        self.retry = Some(Instant::now() + Duration::from_secs(30));
    }

    pub(super) fn on_details(&mut self) {
        if self
            .last
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(60))
        {
            self.request();
        }
    }
}

impl App {
    pub fn selected_playtime(&mut self) -> crate::db::PlaytimeDetail {
        let Some(id) = self.current().map(|g| g.id) else {
            return crate::db::PlaytimeDetail::default();
        };
        if let Some((cached_id, detail)) = self.playtime_detail
            && cached_id == id
        {
            return detail;
        }
        let detail = self.db.playtime_detail(id).unwrap_or_else(|error| {
            self.status
                .set(format!("No se pudo leer el historial del juego. {error}"));
            crate::db::PlaytimeDetail::default()
        });
        self.playtime_detail = Some((id, detail));
        detail
    }

    pub(super) fn poll_stats(&mut self) {
        if self.running.is_some() || self.launch.is_some() || self.pc.searching() {
            return;
        }
        if let Some(worker) = &self.stats.worker {
            let result = match worker.try_recv() {
                Ok(values) => self
                    .db
                    .save_playtime(&values)
                    .and_then(|_| self.db.update_playtime_summaries(&mut self.games)),
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => Err("No se pudo leer el tiempo de juego.".into()),
            };
            self.stats.worker = None;
            if let Err(e) = result {
                self.status.set(e);
            }
            self.repaint();
        }
        if self.stats.retry.is_some_and(|when| Instant::now() >= when) {
            self.stats.retry = None;
            self.stats.request();
        }
        if self.stats.pending {
            self.stats.pending = false;
            self.stats.last = Some(Instant::now());
            let (tx, rx) = mpsc::channel();
            match thread::Builder::new()
                .name("playbox-stats".into())
                .spawn(move || {
                    let _ = tx.send(playtime::read());
                }) {
                Ok(_) => self.stats.worker = Some(rx),
                Err(e) => self
                    .status
                    .set(format!("No se pudo actualizar el tiempo de juego. {e}")),
            }
        }
    }
}
