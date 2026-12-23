//! One worker exists only between Play and the appearance of the game.
//! Native clients retain ownership of downloads and pending launch requests.
pub(crate) mod client;
pub(crate) mod sources;

use crate::{
    db::Game,
    running::{Running, Started},
    stores::Store,
};
use std::{
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Starting,
    Permission,
    Waiting,
    Required,
    Updating,
    Downloading,
    Paused,
    Installing,
    Verifying,
    Completed,
    Cancelled,
    Attention,
    Window,
}
impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Starting => "Preparando el juego…",
            Self::Permission => "Windows puede pedir permiso de administrador",
            Self::Waiting => "Esperando al cliente…",
            Self::Required => "Actualización pendiente",
            Self::Updating => "Actualizando el juego…",
            Self::Downloading => "Descargando actualización",
            Self::Paused => "Descarga pausada",
            Self::Installing => "Instalando actualización…",
            Self::Verifying => "Verificando archivos…",
            Self::Completed => "Actualización lista · Esperando al juego…",
            Self::Cancelled => "Actualización cancelada",
            Self::Attention => "El inicio está tardando más de lo habitual",
            Self::Window => "Esperando la ventana del juego…",
        }
    }
    pub fn updating(self) -> bool {
        matches!(
            self,
            Self::Required
                | Self::Updating
                | Self::Downloading
                | Self::Paused
                | Self::Installing
                | Self::Verifying
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Pause,
    Resume,
    Cancel,
}
impl Control {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pause => "Pausar",
            Self::Resume => "Reanudar",
            Self::Cancel => "Cancelar actualización",
        }
    }
    fn confirmed(self, phase: Phase) -> bool {
        matches!(
            (self, phase),
            (Self::Pause, Phase::Paused)
                | (Self::Resume, Phase::Downloading | Phase::Updating)
                | (Self::Cancel, Phase::Cancelled)
        )
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Sample {
    pub phase: Phase,
    pub bytes: Option<(u64, u64)>,
    pub percent: Option<u8>,
    pub controls: Vec<Control>,
}
impl Sample {
    pub(crate) fn new(phase: Phase) -> Self {
        Self {
            phase,
            bytes: None,
            percent: None,
            controls: Vec::new(),
        }
    }
    fn progress(&mut self, done: u64, total: u64) {
        if total > 0 && done <= total {
            self.percent = Some((u128::from(done) * 100 / u128::from(total)) as u8);
            self.bytes = Some((done, total));
        }
    }
}

pub enum Event {
    Started(Result<Started, String>),
    Sample(Sample),
    Requested(Control, bool),
}

pub(crate) type Request = (Control, std::sync::Weak<()>);
pub struct Launch {
    pub game: Game,
    pub store: Option<Store>,
    pub sample: Sample,
    pub history: Vec<Phase>,
    pub message: String,
    pub since: Instant,
    pub window_since: Option<Instant>,
    pub failed: bool,
    last_change: Instant,
    rate: Option<(Instant, u64, u64)>,
    speed: Option<(Instant, f64)>,
    request: Option<(Control, Instant)>,
    tx: Sender<Request>,
    pub events: Receiver<Event>,
    lifetime: std::sync::Arc<()>,
}

impl Launch {
    pub fn start(game: Game, approved: bool) -> Self {
        let (mut launch, events, commands) = Self::channels(game.clone());
        let store = launch.store;
        let result = std::thread::Builder::new()
            .name("playbox-launch".into())
            .spawn(move || {
                let mut source = sources::Source::new(&game, store);
                let result = crate::ShellApartment::open().and_then(|_com| {
                    if !approved && crate::permissions::may_prompt(&game) {
                        let _ = events.send(Event::Sample(Sample::new(Phase::Permission)));
                    }
                    Running::start(&game, approved)
                });
                let success = result.is_ok();
                if events.send(Event::Started(result)).is_err() || !success {
                    return;
                }
                let Some(store) = store else { return };
                let mut previous = None;
                let mut command: Option<Request> = None;
                loop {
                    let mut sample = source.sample();
                    let (action, alive) = command
                        .take()
                        .map(|(a, token)| (Some(a), token))
                        .unwrap_or_default();
                    let sent = client::inspect(store, &game.name, &mut sample, action, &alive);
                    if let Some(action) = action
                        && alive.strong_count() != 0
                        && events.send(Event::Requested(action, sent)).is_err()
                    {
                        break;
                    }
                    if previous.as_ref() != Some(&sample) {
                        previous = Some(sample.clone());
                        if events.send(Event::Sample(sample)).is_err() {
                            break;
                        }
                    }
                    match commands.recv_timeout(Duration::from_secs(2)) {
                        Ok(action) => command = Some(action),
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            });
        if let Err(e) = result {
            launch.fail(e.to_string());
        }
        launch
    }

    pub(crate) fn channels(game: Game) -> (Self, Sender<Event>, Receiver<Request>) {
        let (events_tx, events) = mpsc::channel();
        let (tx, rx) = mpsc::channel();
        let now = Instant::now();
        (
            Self {
                store: game.source.store,
                game,
                sample: Sample::new(Phase::Starting),
                history: vec![Phase::Starting],
                since: now,
                last_change: now,
                window_since: None,
                failed: false,
                rate: None,
                speed: None,
                request: None,
                message: String::new(),
                events,
                tx,
                lifetime: Default::default(),
            },
            events_tx,
            rx,
        )
    }
    pub fn fail(&mut self, error: String) {
        self.failed = true;
        self.message = error;
        self.sample.controls.clear();
        self.request = None;
    }
    pub fn label(&self) -> &'static str {
        if self.failed {
            "No se pudo iniciar el juego"
        } else {
            self.sample.phase.label()
        }
    }
    pub fn busy(&self) -> bool {
        self.request.is_some()
    }
    pub fn indeterminate(&self) -> bool {
        !self.failed
            && self.sample.percent.is_none()
            && !matches!(
                self.sample.phase,
                Phase::Paused | Phase::Attention | Phase::Cancelled | Phase::Required
            )
    }
    pub fn request(&mut self, action: Control) {
        if self.busy() || !self.sample.controls.contains(&action) {
            return;
        }
        self.lifetime = Default::default();
        if self
            .tx
            .send((action, std::sync::Arc::downgrade(&self.lifetime)))
            .is_ok()
        {
            self.request = Some((action, Instant::now()));
            self.message = "Esperando confirmación del cliente…".into();
        } else {
            self.message = "Abre el cliente para gestionar esta actualización.".into();
        }
    }
    pub fn requested(&mut self, action: Control, ok: bool) {
        if !ok && self.request.is_some_and(|(a, _)| a == action) {
            self.request = None;
            self.message = "El control ya no está disponible. Comprueba el cliente.".into();
        }
    }
    pub fn refresh(&mut self, now: Instant) -> bool {
        if self.failed {
            return false;
        }
        if self
            .speed
            .is_some_and(|(time, _)| now.duration_since(time) >= Duration::from_secs(10))
        {
            self.speed = None;
            return true;
        }
        if self
            .request
            .is_some_and(|(_, sent)| now.duration_since(sent) > Duration::from_secs(12))
        {
            self.request = None;
            self.lifetime = Default::default();
            self.message = "Sin confirmación. Revisa el estado en el cliente.".into();
            return true;
        }
        if matches!(
            self.sample.phase,
            Phase::Starting | Phase::Permission | Phase::Waiting | Phase::Completed
        ) && now.duration_since(self.last_change) > Duration::from_secs(45)
        {
            self.update(Sample::new(Phase::Attention));
            return true;
        }
        false
    }
    pub fn window(&mut self) {
        self.window_since.get_or_insert_with(Instant::now);
        self.update(Sample::new(Phase::Window));
    }
    pub fn update(&mut self, sample: Sample) {
        if self.failed || (self.window_since.is_some() && sample.phase != Phase::Window) {
            return;
        }
        let now = Instant::now();
        if sample.phase != self.sample.phase {
            self.last_change = now;
            self.history.retain(|p| *p != sample.phase);
            self.history.push(sample.phase);
            self.rate = None;
            self.speed = None;
        }
        if self
            .request
            .is_some_and(|(action, _)| action.confirmed(sample.phase))
        {
            self.request = None;
            self.lifetime = Default::default();
            self.message.clear();
        }
        if sample.phase == Phase::Downloading
            && let Some((done, total)) = sample.bytes
        {
            if let Some((prev, bytes, size)) = self.rate
                && size == total
                && done > bytes
            {
                let elapsed = now.duration_since(prev).as_secs_f64();
                if elapsed >= 1.0 {
                    self.speed = Some((now, (done - bytes) as f64 / elapsed));
                }
            }
            if self
                .rate
                .is_none_or(|(_, bytes, size)| bytes != done || size != total)
            {
                self.rate = Some((now, done, total));
            }
        }
        self.sample = sample;
    }
    pub fn detail(&self) -> String {
        if !self.message.is_empty() {
            return self.message.clone();
        }
        if let Some((done, total)) = self.sample.bytes {
            let unit = if total >= 1_000_000_000 { 1e9 } else { 1e6 };
            let name = if unit == 1e9 { "GB" } else { "MB" };
            let mut s = format!(
                "{:.2} de {:.2} {name}",
                done as f64 / unit,
                total as f64 / unit
            );
            if let Some((time, speed)) = self.speed
                && time.elapsed().as_secs() < 10
                && done < total
            {
                let seconds = ((total - done) as f64 / speed).ceil() as u64;
                s.push_str(&format!(
                    "    ·    {:.1} MB/s    ·    aprox. {} min",
                    speed / 1e6,
                    seconds.div_ceil(60)
                ));
            }
            return s;
        }
        match self.sample.phase {
            Phase::Permission => "Confirma en Windows si reconoces el programa y su editor.",
            Phase::Attention if self.store.is_some() => {
                "Abre el cliente para comprobar si necesita tu atención."
            }
            Phase::Attention => "Comprueba el ejecutable en los detalles del juego.",
            Phase::Cancelled => "Puedes dejar de esperar y volver al carrusel.",
            _ => "Puedes volver al carrusel mientras se prepara el juego.",
        }
        .into()
    }
}
