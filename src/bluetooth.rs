use std::{
    collections::HashMap,
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant},
};
use windows::{
    Devices::{
        Bluetooth::{BluetoothAdapter, BluetoothDevice, BluetoothLEDevice},
        Enumeration::{
            DeviceInformation, DeviceInformationKind, DeviceInformationUpdate,
            DevicePairingResultStatus as PairStatus, DeviceWatcher, DeviceWatcherStatus,
        },
        Radios::RadioState,
    },
    Foundation::{IPropertyValue, TypedEventHandler},
    Win32::System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize},
    core::{GUID, HSTRING, Interface, Result},
};
use windows_collections::IIterable;

mod links;
pub use links::Links;

pub struct Runtime;

impl Runtime {
    pub fn open() -> Option<Self> {
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }
            .ok()
            .map(|_| Self)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

const CONNECTED: &str = "System.Devices.Aep.IsConnected";
const ADDRESS: &str = "System.Devices.Aep.DeviceAddress";
const CONTAINER: &str = "System.Devices.Aep.ContainerId";

enum Event {
    Added(DeviceInformation),
    Updated(DeviceInformationUpdate),
    Removed(HSTRING),
    Ready,
    Failed,
    RadioOff,
    Paired(Option<PairStatus>),
}

fn watch(paired: bool, tx: Sender<Event>) -> Result<DeviceWatcher> {
    let classic = BluetoothDevice::GetDeviceSelectorFromPairingState(paired)?;
    let le = BluetoothLEDevice::GetDeviceSelectorFromPairingState(paired)?;
    let query = HSTRING::from(format!("({classic}) OR ({le})"));
    let properties =
        IIterable::<HSTRING>::from(vec![CONNECTED.into(), ADDRESS.into(), CONTAINER.into()]);
    let watcher = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
        &query,
        &properties,
        DeviceInformationKind::AssociationEndpoint,
    )?;
    let added = tx.clone();
    watcher.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(
        move |_, info| {
            let _ = added.send(Event::Added(info.ok()?.clone()));
            Ok(())
        },
    ))?;
    let updated = tx.clone();
    watcher.Updated(
        &TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, update| {
            let _ = updated.send(Event::Updated(update.ok()?.clone()));
            Ok(())
        }),
    )?;
    let removed = tx.clone();
    watcher.Removed(
        &TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, update| {
            let _ = removed.send(Event::Removed(update.ok()?.Id()?));
            Ok(())
        }),
    )?;
    let ready = tx.clone();
    watcher.EnumerationCompleted(&TypedEventHandler::new(move |_, _| {
        let _ = ready.send(Event::Ready);
        Ok(())
    }))?;
    watcher.Stopped(&TypedEventHandler::<DeviceWatcher, _>::new(
        move |sender, _| {
            if sender.ok()?.Status()? == DeviceWatcherStatus::Aborted {
                let _ = tx.send(Event::Failed);
            }
            Ok(())
        },
    ))?;
    watcher.Start()?;
    Ok(watcher)
}

fn check_radio(tx: Sender<Event>) -> Result<()> {
    BluetoothAdapter::GetDefaultAsync()?.when(move |adapter| {
        if let Ok(radio) = adapter.and_then(|adapter| adapter.GetRadioAsync()) {
            let _ = radio.when(move |radio| {
                if radio
                    .and_then(|radio| radio.State())
                    .is_ok_and(|state| state == RadioState::Off)
                {
                    let _ = tx.send(Event::RadioOff);
                }
            });
        }
    })
}

#[derive(Clone, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub connected: bool,
    address: String,
    container: Option<GUID>,
}

impl Device {
    fn read(id: &str, info: &DeviceInformation, searching: bool) -> Option<Self> {
        if info.Pairing().and_then(|pair| pair.IsPaired()).ok()? == searching {
            return None;
        }
        let property = |key: &str| {
            info.Properties()?
                .Lookup(&key.into())?
                .cast::<IPropertyValue>()
        };
        let address = property(ADDRESS)
            .and_then(|p| p.GetString())
            .unwrap_or_default()
            .to_string();
        let connected = property(CONNECTED)
            .and_then(|p| p.GetBoolean())
            .unwrap_or(false);
        let mut name = info.Name().unwrap_or_default().to_string();
        if name.trim().is_empty() {
            // LE advertisements often arrive before the name does.
            if searching {
                return None;
            }
            name = format!("Dispositivo Bluetooth {address}");
        }
        Some(Self {
            id: id.into(),
            name,
            connected,
            address,
            container: property(CONTAINER)
                .and_then(|p| p.GetGuid())
                .ok()
                .filter(|id| *id != GUID::zeroed()),
        })
    }
}

pub struct Session {
    pub searching: bool,
    pub devices: Vec<Device>,
    pub pairing: bool,
    pub confirm_disconnect: Option<Device>,
    watcher: Option<DeviceWatcher>,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    endpoints: HashMap<String, DeviceInformation>,
    deadline: Instant,
    ready: bool,
    error: Option<&'static str>,
}

pub enum Change {
    None,
    Refresh,
    Paired,
    Message(&'static str),
}

impl Session {
    pub fn open(searching: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        let watcher = watch(!searching, tx.clone()).ok();
        let error = watcher
            .is_none()
            .then_some("Bluetooth no disponible. Revisa la configuración de Windows.");
        if searching {
            let _ = check_radio(tx.clone());
        }
        Self {
            searching,
            devices: Vec::new(),
            pairing: false,
            confirm_disconnect: None,
            watcher,
            tx,
            rx,
            endpoints: HashMap::new(),
            deadline: Instant::now() + Duration::from_secs(30),
            ready: false,
            error,
        }
    }

    pub fn context(&self) -> &'static str {
        if self.pairing {
            "Vinculando… Confirma en Windows si te lo pide."
        } else if let Some(error) = self.error {
            error
        } else if self.searching {
            if self.watcher.is_some() {
                "Buscando… Pon el dispositivo en modo de vinculación."
            } else if self.devices.is_empty() {
                "No se encontraron dispositivos. Comprueba que Bluetooth esté activado."
            } else {
                "Búsqueda finalizada. Elige un dispositivo para vincularlo."
            }
        } else if !self.devices.is_empty() {
            "Dispositivos vinculados"
        } else if self.ready {
            "No hay dispositivos vinculados."
        } else {
            "Consultando dispositivos vinculados…"
        }
    }

    pub fn pair(&mut self, id: &str) -> Result<()> {
        if self.pairing || !self.searching {
            return Ok(());
        }
        let device = self
            .endpoints
            .get(id)
            .ok_or_else(windows::core::Error::empty)?;
        let tx = self.tx.clone();
        device.Pairing()?.PairAsync()?.when(move |result| {
            let _ = tx.send(Event::Paired(result.and_then(|pair| pair.Status()).ok()));
        })?;
        self.pairing = true;
        Ok(())
    }

    pub fn scanning(&self) -> bool {
        self.searching && self.watcher.is_some()
    }

    pub fn stop(&mut self) {
        if let Some(watcher) = self.watcher.take() {
            let _ = watcher.Stop();
        }
    }

    pub fn poll(&mut self) -> Change {
        let mut changed = false;
        let mut dirty = false;
        let mut result = Change::None;
        if self.searching && self.watcher.is_some() && Instant::now() >= self.deadline {
            self.stop();
            changed = true;
        }
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Added(info) => {
                    if let Ok(id) = info.Id() {
                        self.endpoints.insert(id.to_string(), info);
                        dirty = true;
                    }
                }
                Event::Updated(update) => {
                    if let Ok(id) = update.Id()
                        && let Some(info) = self.endpoints.get(&id.to_string())
                        && info.Update(&update).is_ok()
                    {
                        dirty = true;
                    }
                }
                Event::Removed(id) => {
                    dirty |= self.endpoints.remove(&id.to_string()).is_some();
                }
                Event::Ready => {
                    self.ready = true;
                    changed = true;
                }
                Event::RadioOff | Event::Failed => {
                    self.stop();
                    self.error = Some(if matches!(event, Event::RadioOff) {
                        "Bluetooth está desactivado. Actívalo en Windows y vuelve a buscar."
                    } else {
                        "Búsqueda interrumpida. Revisa Bluetooth en Windows."
                    });
                    changed = true;
                }
                Event::Paired(status) => {
                    self.pairing = false;
                    result = match status {
                        Some(PairStatus::Paired | PairStatus::AlreadyPaired) => Change::Paired,
                        Some(PairStatus::PairingCanceled) => {
                            Change::Message("Vinculación cancelada.")
                        }
                        Some(PairStatus::AuthenticationTimeout) => {
                            Change::Message("Se agotó el tiempo. Inténtalo de nuevo.")
                        }
                        _ => Change::Message(
                            "No se pudo vincular. Activa el modo de vinculación y vuelve a buscar.",
                        ),
                    };
                }
            }
        }
        if dirty {
            let mut rows: Vec<_> = self
                .endpoints
                .iter()
                .filter_map(|(id, info)| Device::read(id, info, self.searching))
                .collect();
            // A dual-mode device can advertise the same address over both transports.
            rows.sort_by(|a, b| {
                a.address
                    .cmp(&b.address)
                    .then(b.connected.cmp(&a.connected))
                    .then(a.id.cmp(&b.id))
            });
            rows.dedup_by(|a, b| !a.address.is_empty() && a.address == b.address);
            rows.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
            for group in rows.chunk_by_mut(|a, b| a.name == b.name) {
                if group.len() > 1 {
                    for (i, device) in group.iter_mut().enumerate() {
                        let suffix: String = device
                            .address
                            .chars()
                            .filter(char::is_ascii_hexdigit)
                            .collect();
                        let label = if suffix.len() >= 4 {
                            suffix[suffix.len() - 4..].to_owned()
                        } else {
                            (i + 1).to_string()
                        };
                        device.name.push_str(&format!(" · {label}"));
                    }
                }
            }
            if rows != self.devices {
                self.devices = rows;
                changed = true;
            }
        }
        if changed && matches!(result, Change::None) {
            Change::Refresh
        } else {
            result
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}
