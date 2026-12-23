use super::{Device, Session};
use std::{
    collections::HashMap,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Devices::Bluetooth::{
        BluetoothCacheMode, BluetoothDevice, BluetoothDeviceId, BluetoothError, BluetoothLEDevice,
        GenericAttributeProfile::GattCommunicationStatus,
    },
    Win32::{
        Devices::Bluetooth::{
            BLUETOOTH_FIND_RADIO_PARAMS, BluetoothFindFirstRadio, BluetoothFindNextRadio,
            BluetoothFindRadioClose,
        },
        Foundation::{CloseHandle, HANDLE},
        System::{
            IO::DeviceIoControl,
            WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
        },
    },
    core::{HSTRING, Result},
};

enum Request {
    Sent,
    LowEnergy(BluetoothLEDevice),
    WakeClassic,
    Failed,
}

struct Pending {
    id: String,
    connect: bool,
    started: Instant,
    response: Receiver<Request>,
    sent: bool,
    wake_only: bool,
}

// Keep a live LE reference after leaving the menu, without forcing automatic
// reconnection or leaving the discovery watcher running.
#[derive(Default)]
pub struct Links {
    le: HashMap<String, BluetoothLEDevice>,
    pending: Option<Pending>,
}

impl Links {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn progress(&self, id: &str) -> Option<&'static str> {
        self.pending.as_ref().filter(|p| p.id == id).map(|p| {
            if p.connect {
                "Conectando…"
            } else {
                "Desconectando…"
            }
        })
    }

    pub fn start(
        &mut self,
        device: &Device,
        connect: bool,
    ) -> std::result::Result<(), &'static str> {
        if self.busy() {
            return Err("Espera a que termine la operación Bluetooth.");
        }
        if device.connected == connect {
            return Err("El estado del dispositivo ya cambió.");
        }
        let id = HSTRING::from(&device.id);
        let low_energy = BluetoothDeviceId::FromId(&id)
            .and_then(|id| id.IsLowEnergyDevice())
            .map_err(|_| "No se reconoce este dispositivo Bluetooth.")?;
        let (tx, response) = mpsc::channel();
        let device = device.clone();
        let target = device.id.clone();
        // FromIdAsync can ask for device access, so initiate it on the UI thread.
        let opening = if low_energy && connect {
            Some(
                BluetoothLEDevice::FromIdAsync(&id)
                    .map_err(|_| "Acceso Bluetooth no disponible.")?,
            )
        } else {
            None
        };
        let held = self.le.remove(&target);
        thread::Builder::new()
            .name("playbox-bluetooth".into())
            .spawn(move || {
                if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_err() {
                    return;
                }
                let result = if let Some(opening) = opening {
                    opening
                        .join()
                        .and_then(connect_le)
                        .unwrap_or(Request::Failed)
                } else if connect {
                    if device
                        .container
                        .is_some_and(|cid| crate::audio::request_bluetooth(cid, true))
                    {
                        Request::Sent
                    } else {
                        wake_classic(&id).unwrap_or(Request::Failed)
                    }
                } else {
                    let released = held.is_some_and(|handle| handle.Close().is_ok());
                    let audio = device
                        .container
                        .is_some_and(|cid| crate::audio::request_bluetooth(cid, false));
                    if audio || disconnect_radio(&device.address) || released {
                        Request::Sent
                    } else {
                        Request::Failed
                    }
                };
                let _ = tx.send(result);
                unsafe { RoUninitialize() };
            })
            .map_err(|_| "No se pudo iniciar la operación Bluetooth.")?;
        self.pending = Some(Pending {
            id: target,
            connect,
            started: Instant::now(),
            response,
            sent: false,
            wake_only: false,
        });
        Ok(())
    }

    // A driver accepting the request does not mean the device actually connected.
    // Check the independent AssociationEndpoint watcher before reporting success.
    pub fn poll(&mut self, session: Option<&Session>) -> Option<&'static str> {
        let p = self.pending.as_mut()?;
        let state = session
            .filter(|s| !s.searching)
            .and_then(|s| s.devices.iter().find(|d| d.id == p.id))
            .map(|d| d.connected);
        let mut failed = false;
        if !p.sent {
            match p.response.try_recv() {
                Ok(Request::LowEnergy(handle)) => {
                    self.le.insert(p.id.clone(), handle);
                    p.sent = true;
                }
                Ok(Request::Sent) => p.sent = true,
                Ok(Request::WakeClassic) => {
                    p.sent = true;
                    p.wake_only = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) | Ok(Request::Failed) => failed = true,
            }
        }
        let elapsed = p.started.elapsed();
        let message = if p.sent
            && state == Some(p.connect)
            && (!p.wake_only || elapsed >= Duration::from_secs(6))
        {
            if p.connect {
                "Dispositivo conectado."
            } else {
                "Dispositivo desconectado. Sigue vinculado."
            }
        } else if p.sent && session.is_none_or(|s| s.searching) {
            self.pending = None;
            return None;
        } else if failed || elapsed >= Duration::from_secs(18) {
            if p.connect {
                self.le.remove(&p.id);
                "No se confirmó la conexión. Enciende el dispositivo o pulsa su botón de conexión."
            } else {
                "Windows no confirmó la desconexión. El dispositivo puede estar en uso."
            }
        } else {
            return None;
        };
        self.pending = None;
        Some(message)
    }
}

fn connect_le(device: BluetoothLEDevice) -> Result<Request> {
    let services = device
        .GetGattServicesWithCacheModeAsync(BluetoothCacheMode::Uncached)?
        .join()?;
    Ok(if services.Status()? == GattCommunicationStatus::Success {
        Request::LowEnergy(device)
    } else {
        Request::Failed
    })
}

// Classic HID devices may require a physical wake-up. An uncached service
// lookup requests a radio link without toggling services or re-pairing.
fn wake_classic(id: &HSTRING) -> Result<Request> {
    let device = BluetoothDevice::FromIdAsync(id)?.join()?;
    let services = device
        .GetRfcommServicesWithCacheModeAsync(BluetoothCacheMode::Uncached)?
        .join()?;
    Ok(if services.Error()? == BluetoothError::Success {
        Request::WakeClassic
    } else {
        Request::Failed
    })
}

fn address_value(address: &str) -> Option<u64> {
    let hex = address.replace([':', '-'], "");
    if hex.len() != 12 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(&hex, 16)
        .ok()
        .filter(|n| *n != 0 && *n != 0xffff_ffff_ffff)
}

fn disconnect_radio(address: &str) -> bool {
    let Some(address) = address_value(address) else {
        return false;
    };
    // bthioctl.h: BTH_CTL(0x03), with a single 64-bit BTH_ADDR as input.
    const IOCTL_BTH_DISCONNECT_DEVICE: u32 = (0x41 << 16) | (3 << 2);
    let params = BLUETOOTH_FIND_RADIO_PARAMS {
        dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32,
    };
    let mut radio = HANDLE::default();
    unsafe {
        let Ok(find) = BluetoothFindFirstRadio(&params, &mut radio) else {
            return false;
        };
        let sent = loop {
            let mut returned = 0;
            let sent = DeviceIoControl(
                radio,
                IOCTL_BTH_DISCONNECT_DEVICE,
                Some(std::ptr::from_ref(&address).cast()),
                size_of::<u64>() as u32,
                None,
                0,
                Some(&mut returned),
                None,
            )
            .is_ok();
            let _ = CloseHandle(radio);
            if sent || BluetoothFindNextRadio(find, &mut radio).is_err() {
                break sent;
            }
        };
        let _ = BluetoothFindRadioClose(find);
        sent
    }
}
