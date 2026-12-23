use super::*;
use crate::updates::{Event, Phase};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::Sample;
    use std::ptr;

    fn fixture() -> (App, std::sync::mpsc::Receiver<crate::updates::Request>) {
        let db = Db::open(Path::new(":memory:")).unwrap();
        for name in ["First", "Second"] {
            db.save(&Game {
                name: name.into(),
                launch: format!("{name}.exe"),
                ..Game::default()
            })
            .unwrap();
        }
        let mut app = App::new(ptr::null_mut(), db, None).unwrap();
        let mut game = app.current().unwrap().clone();
        game.source = "42".into();
        let (mut launch, _, rx) = Launch::channels(game);
        let mut sample = Sample::new(Phase::Downloading);
        sample.controls = vec![Control::Pause, Control::Cancel];
        launch.update(sample);
        app.launch = Some(launch);
        app.open_progress();
        (app, rx)
    }

    #[test]
    fn can_browse_and_manage_but_cannot_start_another_game() {
        let (mut app, _) = fixture();
        let id = app.current().unwrap().id;
        app.controller_input(XINPUT_GAMEPAD_Y, None, true);
        assert!(app.layers.last().unwrap().page == Page::LaunchSteps);
        for _ in 0..2 {
            app.controller_input(XINPUT_GAMEPAD_B, None, true);
        }
        assert!(app.layers.is_empty());
        app.input(Input::Right);
        assert!(app.play_blocked());
        app.input(Input::Accept);
        assert!(app.running.is_none() && app.launch.as_ref().unwrap().game.id == id);
        app.input(Input::Down);
        assert_eq!(app.action_selected, 1);
        app.input(Input::Accept);
        assert!(!app.choices().iter().any(|c| matches!(c.2, Action::Play)));
        app.input(Input::Back);
        app.input(Input::Up);
        for _ in 0..3 {
            app.input(Input::Left);
        }
        assert!(app.header == Some(HeaderIcon::Progress));
        app.input(Input::Accept);
        assert!(app.layers.last().unwrap().page == Page::Launch);
        assert!(
            app.launch
                .as_mut()
                .is_some_and(|l| !l.refresh(Instant::now() + Duration::from_secs(600)))
        );
        app.clear_launch();
        assert!(!app.play_blocked() && app.header.is_none());
    }

    #[test]
    fn cancellation_is_confirmed_twice_and_never_implied_by_a_timeout() {
        let (mut app, rx) = fixture();
        app.input(Input::Right);
        app.input(Input::Accept);
        assert!(app.layers.last().unwrap().page == Page::CancelUpdate);
        assert_eq!(app.layers.last().unwrap().focus, 0);
        app.input(Input::Accept);
        assert!(rx.try_recv().is_err());
        app.input(Input::Accept);
        app.input(Input::Down);
        app.input(Input::Accept);
        let (control, token) = rx.try_recv().unwrap();
        assert_eq!(control, Control::Cancel);
        let l = app.launch.as_mut().unwrap();
        l.requested(Control::Cancel, true);
        assert!(l.busy());
        assert!(l.refresh(Instant::now() + Duration::from_secs(15)));
        assert_eq!(l.sample.phase, Phase::Downloading);
        assert!(l.message.contains("Sin confirmación"));
        assert!(token.upgrade().is_none());
        l.request(Control::Cancel);
        l.update(Sample::new(Phase::Cancelled));
        assert!(!l.busy() && l.message.is_empty());
    }
}

impl App {
    pub fn in_progress(&self, id: i64) -> bool {
        self.launch.as_ref().is_some_and(|l| l.game.id == id)
            || self.running.as_ref().is_some_and(|r| r.game == id)
    }
    pub fn progress_available(&self) -> bool {
        self.launch.is_some() || self.running.is_some() || self.installation.is_some()
    }
    pub fn play_blocked(&self) -> bool {
        (self.launch.is_some() || self.running.is_some())
            && self.current().is_some_and(|g| !self.in_progress(g.id))
    }
    pub(super) fn begin_launch(&mut self, game: Game) {
        self.hold_game_client(game.source.store);
        let binding = self.db.setting(&crate::permissions::approved::key(game.id));
        let approved = !binding.is_empty() && binding == game.launch;
        self.launch = Some(Launch::start(game, approved));
        self.status.clear();
        self.header = None;
        self.action_focused = false;
        self.chart_day = None;
        self.layers.clear();
        self.open_progress();
    }
    pub(super) fn open_progress(&mut self) {
        if self.launch.is_some() {
            if self.layers.last().is_some_and(|l| l.page == Page::Details) {
                self.pop();
            }
            if !self.layers.iter().any(|l| l.page == Page::Launch) {
                self.hits.clear();
                self.push(Page::Launch);
            }
        } else if self.running.is_some() {
            self.open_game_menu()
        } else if self.installation.is_some() {
            self.open_install_progress()
        }
    }
    pub(super) fn clear_launch(&mut self) {
        if self.running.is_none() {
            self.release_game_client();
        }
        self.launch = None;
        self.layers.retain(|l| {
            !matches!(
                l.page,
                Page::Launch | Page::LaunchSteps | Page::StopLaunch | Page::CancelUpdate
            )
        });
        if self.header == Some(HeaderIcon::Progress) {
            self.header = None;
        }
        self.hits.clear();
    }
    pub(super) fn retry_launch(&mut self) {
        if let Some(l) = &self.launch
            && l.failed
            && self.running.is_none()
        {
            self.begin_launch(l.game.clone());
        }
    }
    pub(super) fn stop_launch(&mut self) {
        let Some(launch) = &self.launch else { return };
        if self
            .running
            .as_ref()
            .is_some_and(|r| r.is_open() || r.window().is_some())
        {
            self.pop();
            self.next_track = Instant::now();
            return;
        }
        if !launch.failed && self.running.is_none() {
            return;
        }
        let warning = !launch.failed && launch.store.is_some();
        if warning && let Some(store) = self.pc.playing.take() {
            // "Dejar de esperar" leaves the launcher free to finish its request.
            self.pc.clients.abandon(store);
        }
        self.running = None;
        self.clear_launch();
        self.next_scan = Instant::now();
        self.status.set(if warning {
            "Seguimiento finalizado. El cliente aún puede descargar o abrir el juego."
        } else {
            "Seguimiento finalizado."
        });
    }
    pub(super) fn view_client(&mut self) {
        let Some(l) = &mut self.launch else { return };
        let Some(store) = l.store else { return };
        let result = if store == Store::Steam {
            os::launch("steam://open/downloads", "", "").map(|_| ())
        } else {
            store.open()
        };
        match result {
            Ok(()) => self.minimize(),
            Err(e) => l.message = e,
        }
    }
    pub(super) fn update_control(&mut self, action: Control) {
        if let Some(l) = &mut self.launch {
            l.request(action);
            self.hits.clear();
            if let Some(layer) = self.layers.last_mut() {
                layer.focus = 0;
            }
        }
    }
    pub(super) fn launch_choices(&self) -> Vec<Choice> {
        let mut result = Vec::new();
        if let Some(l) = &self.launch {
            if l.failed {
                result.push(Choice::new("Reintentar", "", Action::RetryLaunch));
            }
            if !l.busy() {
                for &control in &l.sample.controls {
                    result.push(Choice::new(control.label(), "", Action::Update(control)))
                }
            }
            result.push(Choice::new("Y   Detalles", "", Action::LaunchSteps));
            if l.store.is_some() {
                result.push(Choice::new("X   Ver cliente", "", Action::ViewClient));
            }
            if l.failed || self.running.as_ref().is_some_and(|r| !r.is_open()) {
                result.push(Choice::new("Dejar de esperar", "", Action::StopLaunch));
            }
            result.push(Choice::new("B   Volver", "", Action::Back));
        }
        result
    }
    pub(super) fn launch_input(&mut self, input: Input) {
        let Some(layer) = self.layers.last() else {
            return;
        };
        let steps = layer.page == Page::LaunchSteps;
        let n = self.choices().len().max(1);
        let i = layer.focus.min(n - 1);
        match input {
            Input::Favorite if !steps => self.push(Page::LaunchSteps),
            Input::Back if !steps && self.launch.as_ref().is_some_and(|l| l.failed) => {
                self.clear_launch()
            }
            Input::Back | Input::Favorite => self.pop(),
            Input::Details => self.view_client(),
            Input::Accept => self.choose(i),
            Input::Left | Input::Up => self.layers.last_mut().unwrap().focus = (i + n - 1) % n,
            Input::Right | Input::Down => self.layers.last_mut().unwrap().focus = (i + 1) % n,
            _ => {}
        }
    }
    pub(super) fn poll_launch(&mut self) {
        let Some(l) = &mut self.launch else { return };
        let now = Instant::now();
        let was_busy = l.busy();
        let mut changed = l.refresh(now);
        let mut reset = false;
        while let Ok(event) = l.events.try_recv() {
            changed = true;
            match event {
                Event::Started(Ok(started)) => {
                    self.running = Some(Running::from_start(&l.game, started));
                    self.next_track = now;
                }
                Event::Started(Err(error)) => l.fail(error),
                Event::Sample(sample) => {
                    reset |= l.sample.controls != sample.controls;
                    l.update(sample);
                }
                Event::Requested(action, ok) => l.requested(action, ok),
            }
        }
        if changed {
            if reset || l.busy() != was_busy {
                self.hits.clear();
                if let Some(layer) = self
                    .layers
                    .iter_mut()
                    .find(|layer| layer.page == Page::Launch)
                {
                    layer.focus = if l.busy() { 0 } else { l.sample.controls.len() };
                }
            }
            self.repaint();
        }
    }
    pub(super) fn check_launch_window(&mut self) {
        let (Some(l), Some(r)) = (&mut self.launch, &self.running) else {
            return;
        };
        if !r.is_open() {
            return;
        }
        let window = r.window();
        if window.is_none() && !l.sample.phase.updating() {
            if l.sample.phase != Phase::Window {
                l.window();
                self.repaint();
                return;
            }
            if l.window_since
                .is_some_and(|t| t.elapsed() < Duration::from_secs(15))
            {
                return;
            }
        } else if window.is_none() {
            return;
        }
        let name = l.game.name.clone();
        let presentation = self.layers.last().is_some_and(|l| {
            matches!(
                l.page,
                Page::Launch | Page::LaunchSteps | Page::CancelUpdate | Page::StopLaunch
            )
        });
        let already_focused = r.owns_window(unsafe { GetForegroundWindow() });
        self.game_shortcut = r.fullscreen_f11.then(|| PendingGameShortcut {
            kind: GameShortcut::AutoFullscreen,
            window: std::ptr::null_mut(),
            deadline: Instant::now() + Duration::from_secs(120),
            focused_since: None,
        });
        self.clear_launch();
        if presentation || already_focused {
            if !already_focused && let Some(hwnd) = window {
                unsafe {
                    if IsIconic(hwnd) != 0 {
                        ShowWindowAsync(hwnd, SW_RESTORE);
                    }
                    SetForegroundWindow(hwnd);
                }
            }
            self.minimize();
        } else {
            self.status.set(format!(
                "{name} está listo. Pulsa Guía para volver al juego."
            ));
        }
        self.repaint();
    }
}
