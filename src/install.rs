//! Ask the owning store to install a game. Only that store's installation
//! records and local files can complete a request.
mod ui;
use crate::{
    clients,
    db::Game,
    os, steam,
    stores::{self, GameSource, Store, probe::InstallProbe},
    updates::{self, Phase, Sample},
};
use std::{
    path::Path,
    sync::{
        Arc,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    time::{Duration, Instant},
};

#[derive(Debug, PartialEq)]
enum Target {
    Uri(String),
    Galaxy(u64),
    Library,
}
fn target(source: &GameSource) -> Option<Target> {
    let token = |v: &str| {
        !v.is_empty()
            && v.len() <= 200
            && !matches!(v, "." | "..")
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    match source.store? {
        Store::Steam => {
            let id = source.product_id.parse::<u32>().ok()?;
            (id > 0).then(|| Target::Uri(format!("steam://install/{id}")))
        }
        Store::Epic => {
            let fields: Vec<_> = source.product_id.split(':').collect();
            (fields.len() == 3 && fields.iter().all(|s| token(s))).then(|| {
                Target::Uri(format!(
                    "com.epicgames.launcher://apps/{}?action=installer",
                    fields.join("%3A")
                ))
            })
        }
        Store::Gog => {
            let id = source.product_id.parse::<u64>().ok()?;
            (id > 0).then_some(Target::Galaxy(id))
        }
        Store::Riot | Store::Ea => Some(Target::Library),
    }
}
fn request(store: Store, game: &Game) -> Result<(), String> {
    let _com = crate::ShellApartment::open()?;
    match target(&game.source)
        .ok_or("Falta el identificador. Actualiza la biblioteca de este cliente.")?
    {
        Target::Uri(url) => os::launch(&url, "", "").map(|_| ()),
        Target::Galaxy(id) => {
            let exe = store.executable().ok_or("No se encontró GOG Galaxy.")?;
            // Galaxy can queue even unknown IDs. Never rely on a stale Playbox entry.
            if !stores::gog_owns(id) {
                return Err(
                    "Galaxy no confirma que tengas este juego. Sincroniza tu biblioteca de GOG."
                        .into(),
                );
            }
            os::launch(
                &exe.to_string_lossy(),
                &format!("/gameId={id} /command=installGame"),
                "",
            )
            .map(|_| ())
        }
        Target::Library => store.open(),
    }
}

fn installed(probe: &mut InstallProbe, wanted: &Game) -> Option<Game> {
    let mut game = probe.find(wanted)?;
    if !Path::new(&game.folder).is_dir() {
        return None;
    }
    if game.auto_cover.is_empty() {
        game.auto_cover.clone_from(&wanted.auto_cover)
    }
    if game.auto_background.is_empty() {
        game.auto_background = steam::local_background(Path::new(&game.folder))
    }
    Some(game)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Offer {
    pub button: String,
    pub locations: Vec<(String, bool)>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub text: String,
    pub percent: Option<u8>,
    pub offer: Option<Offer>,
    pub attention: bool,
}
impl State {
    pub fn message(s: impl Into<String>) -> Self {
        Self {
            text: s.into(),
            ..Self::default()
        }
    }
    fn progress(sample: &Sample) -> Self {
        let message = match sample.phase {
            Phase::Paused => "Descarga en pausa",
            Phase::Verifying => "Verificando archivos",
            Phase::Installing => "Instalando",
            Phase::Downloading => "Descargando",
            _ => "Preparando la descarga",
        };
        let mut text = message.to_string();
        if let Some(p) = sample.percent {
            text.push_str(&format!(" · {p} %"))
        }
        if let Some((done, total)) = sample.bytes {
            text.push_str(&format!(
                " · {:.1} de {:.1} GB",
                done as f64 / 1e9,
                total as f64 / 1e9
            ));
        }
        Self {
            text,
            percent: sample.percent,
            ..Self::default()
        }
    }
}
pub enum Event {
    Changed(State),
    Completed(Box<Game>),
    Failed(String),
    ClientForeground(u32),
}
#[derive(Clone)]
pub enum Command {
    Confirm(Offer),
    Select(Offer, String),
    Refresh,
}
pub struct Task {
    pub game: Game,
    pub store: Store,
    pub state: State,
    pub events: Receiver<Event>,
    commands: Sender<Command>,
    _active: Arc<()>,
    pub handed_off: bool,
}
impl Task {
    pub fn start(game: Game, store: Store) -> Result<Self, String> {
        let (send, events) = mpsc::channel();
        let (commands, rx) = mpsc::channel();
        let active = Arc::new(());
        let valid = Arc::downgrade(&active);
        let copy = game.clone();
        std::thread::Builder::new()
            .name("playbox-install".into())
            .spawn(move || {
                if let Err(e) = monitor(&copy, store, &send, rx, valid) {
                    let _ = send.send(Event::Failed(e));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            game,
            store,
            state: State::message("Comprobando instalación…"),
            events,
            commands,
            _active: active,
            handed_off: false,
        })
    }
    pub fn send(&mut self, command: Command) {
        if self.commands.send(command).is_ok() {
            self.state = State::message("Consultando al cliente…");
        }
    }
}

fn monitor(
    game: &Game,
    store: Store,
    tx: &Sender<Event>,
    rx: Receiver<Command>,
    valid: std::sync::Weak<()>,
) -> Result<(), String> {
    let start = Instant::now();
    let mut previous = None;
    let mut command = None;
    let mut opened = false;
    let mut navigated = false;
    let mut last_download: Option<Instant> = None;
    let mut last_foreground = None;
    let mut probe = InstallProbe::new();
    while valid.strong_count() != 0 {
        let sample = if store == Store::Steam {
            steam::install_sample(&game.source.product_id)
        } else {
            let mut observed = Sample::new(Phase::Waiting);
            updates::client::inspect(store, &game.name, &mut observed, None, &valid);
            observed.phase.updating().then_some(observed)
        };
        let active = sample.as_ref().is_some_and(|s| s.phase.updating());
        if !active
            && (store != Store::Steam
                || sample.as_ref().is_some_and(|s| s.phase == Phase::Completed))
            && let Some(found) = installed(&mut probe, game)
        {
            let _ = tx.send(Event::Completed(Box::new(found)));
            return Ok(());
        }
        if !opened && !active {
            if valid.strong_count() == 0 {
                return Ok(());
            }
            request(store, game)?;
        }
        opened = true;
        let age = start.elapsed();
        if age < Duration::from_secs(40) && last_download.is_none() && !active {
            let fg = os::window_pid(unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow()
            });
            if let Some(pid) = fg
                && fg != last_foreground
                && clients::pids(store).contains(&pid)
            {
                let _ = tx.send(Event::ClientForeground(pid));
            }
            last_foreground = fg;
        }
        let downloading =
            active || last_download.is_some_and(|t| t.elapsed() < Duration::from_secs(16));
        let mut state = if let Some(progress) = sample.as_ref().filter(|s| s.phase.updating()) {
            last_download = Some(Instant::now());
            State::progress(progress)
        } else if downloading {
            State::message("Comprobando archivos instalados…")
        } else {
            let mut state = State::message("Esperando la respuesta del cliente…");
            if age >= Duration::from_secs(12) {
                state.attention = true;
                state.text = if last_download.is_some() {
                    "Sin datos de progreso. Revisa si el cliente necesita atención."
                } else {
                    "Sin confirmación. Puede faltar iniciar sesión, elegir carpeta o aceptar una licencia."
                }.into();
            }
            if let Some(offer) =
                ui::inspect(store, &game.name, command.as_ref(), &valid, &mut navigated)
            {
                if offer.button.is_empty() {
                    state = State::message("Solicitud enviada. Esperando la descarga…");
                } else {
                    state = State::message(if offer.locations.is_empty() {
                        "Confirma para usar la ubicación predeterminada del cliente."
                    } else {
                        "Elige una ubicación y confirma la instalación."
                    });
                    state.offer = Some(offer);
                }
            }
            state
        };
        if let Some(Command::Select(_, ref path)) = command
            && let Some(offer) = &state.offer
            && !offer
                .locations
                .iter()
                .any(|(label, selected)| label == path && *selected)
        {
            state.text = "El cliente no confirmó el cambio de ubicación.".into();
        }
        let changed = previous.as_ref() != Some(&state);
        if changed || command.is_some() {
            if tx.send(Event::Changed(state.clone())).is_err() {
                break;
            }
            previous = Some(state);
        }
        let interval = if age < Duration::from_secs(12) {
            1
        } else if downloading {
            4
        } else {
            10
        };
        command = match rx.recv_timeout(Duration::from_secs(interval)) {
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => None,
            Ok(c) => Some(c),
        };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uses_install_commands_and_validates_store_identifiers() {
        assert_eq!(
            target(&"42".into()),
            Some(Target::Uri("steam://install/42".into()))
        );
        assert_eq!(
            target(&"epic:ns:catalog:artifact".into()),
            Some(Target::Uri(
                "com.epicgames.launcher://apps/ns%3Acatalog%3Aartifact?action=installer".into()
            ))
        );
        assert_eq!(target(&"gog:17".into()), Some(Target::Galaxy(17)));
        for bad in [
            "0",
            "gog:1 /command=runGame",
            "epic:ns:id:../foo",
            "epic:x:y:z?action=launch",
            "epic:x:y",
            "steam://run/1",
        ] {
            assert!(target(&bad.into()).is_none())
        }
    }
}
