//! Windows playback endpoints. The UI thread owns the COM apartment.
use windows::{
    Win32::{
        Devices::FunctionDiscovery::{PKEY_Device_ContainerId, PKEY_Device_FriendlyName},
        Media::Audio::{
            DEVICE_STATE, DEVICE_STATE_ACTIVE, DEVICE_STATEMASK_ALL, ERole, IDeviceTopology,
            IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eAll, eConsole, eMultimedia,
            eRender,
        },
        Media::KernelStreaming::{
            IKsControl, KSIDENTIFIER, KSIDENTIFIER_0, KSIDENTIFIER_0_0,
            KSPROPERTY_ONESHOT_DISCONNECT, KSPROPERTY_ONESHOT_RECONNECT, KSPROPERTY_TYPE_GET,
            KSPROPSETID_BtAudio,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, STGM_READ,
            StructuredStorage::PropVariantToGUID,
        },
    },
    core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, PCWSTR, Result},
};

#[derive(PartialEq, Eq)]
pub struct Output {
    pub id: String,
    pub name: String,
    pub current: bool,
}

fn device_id(device: &IMMDevice) -> Result<String> {
    let id = unsafe { device.GetId()? };
    let value = String::from_utf16_lossy(unsafe { id.as_wide() });
    unsafe { CoTaskMemFree(Some(id.0.cast())) };
    Ok(value)
}

fn default_id(devices: &IMMDeviceEnumerator, role: ERole) -> Result<String> {
    device_id(&unsafe { devices.GetDefaultAudioEndpoint(eRender, role)? })
}

fn enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER) }
}

fn container_id(device: &IMMDevice) -> Result<GUID> {
    unsafe {
        let value = device
            .OpenPropertyStore(STGM_READ)?
            .GetValue(&PKEY_Device_ContainerId)?;
        PropVariantToGUID(&value)
    }
}

fn audio_filter(devices: &IMMDeviceEnumerator, endpoint: &IMMDevice) -> Result<IMMDevice> {
    unsafe {
        let topology: IDeviceTopology = endpoint.Activate(CLSCTX_INPROC_SERVER, None)?;
        let id = topology.GetConnector(0)?.GetDeviceIdConnectedTo()?;
        let filter = devices.GetDevice(PCWSTR(id.0));
        CoTaskMemFree(Some(id.0.cast()));
        filter
    }
}

// Include unplugged endpoints. One headset can have separate stereo and
// hands-free filters, and multiple endpoints may share the same filter.
pub(crate) fn bluetooth_filters(container: GUID) -> Result<Vec<IKsControl>> {
    let devices = enumerator()?;
    let list = unsafe { devices.EnumAudioEndpoints(eAll, DEVICE_STATE(DEVICE_STATEMASK_ALL))? };
    let mut seen = std::collections::HashSet::new();
    let mut filters = Vec::new();
    for i in 0..unsafe { list.GetCount()? } {
        let Ok(endpoint) = (unsafe { list.Item(i) }) else {
            continue;
        };
        let Ok(filter) = audio_filter(&devices, &endpoint) else {
            continue;
        };
        let Ok(id) = device_id(&filter) else { continue };
        if !id.to_ascii_uppercase().contains("BTH") || !seen.insert(id) {
            continue;
        }
        if container_id(&filter)
            .ok()
            .or_else(|| container_id(&endpoint).ok())
            == Some(container)
            && let Ok(control) =
                unsafe { filter.Activate::<IKsControl>(CLSCTX_INPROC_SERVER, None) }
        {
            filters.push(control);
        }
    }
    Ok(filters)
}

pub fn request_bluetooth(container: GUID, connect: bool) -> bool {
    let Ok(filters) = bluetooth_filters(container) else {
        return false;
    };
    let property = if connect {
        KSPROPERTY_ONESHOT_RECONNECT
    } else {
        KSPROPERTY_ONESHOT_DISCONNECT
    };
    let request = KSIDENTIFIER {
        Anonymous: KSIDENTIFIER_0 {
            Anonymous: KSIDENTIFIER_0_0 {
                Set: KSPROPSETID_BtAudio,
                Id: property.0 as u32,
                Flags: KSPROPERTY_TYPE_GET,
            },
        },
    };
    let mut accepted = false;
    for filter in filters {
        let mut returned = 0;
        accepted |= unsafe {
            filter.KsProperty(
                &request,
                size_of::<KSIDENTIFIER>() as u32,
                std::ptr::null_mut(),
                0,
                &mut returned,
            )
        }
        .is_ok();
    }
    accepted
}

pub fn outputs() -> Result<Vec<Output>> {
    let devices = enumerator()?;
    let current = default_id(&devices, eConsole).ok();
    let list = unsafe { devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)? };
    let mut outputs = Vec::new();
    for i in 0..unsafe { list.GetCount()? } {
        // A USB or Bluetooth device can disappear during enumeration.
        let Ok(device) = (unsafe { list.Item(i) }) else {
            continue;
        };
        let Ok(id) = device_id(&device) else { continue };
        let name = unsafe {
            device
                .OpenPropertyStore(STGM_READ)
                .and_then(|store| store.GetValue(&PKEY_Device_FriendlyName))
        }
        .ok()
        .map(|value| value.to_string())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| format!("Salida {}", i + 1));
        outputs.push(Output {
            current: current.as_ref() == Some(&id),
            id,
            name,
        });
    }
    outputs.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    Ok(outputs)
}

// MMDevice exposes the current endpoint but has no setter. Keep the undocumented
// IPolicyConfig ABI here, bound to this specific IID. The ten methods between
// IUnknown and SetDefaultEndpoint cover formats, timing, sharing and properties.
const POLICY_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

#[repr(transparent)]
#[derive(Clone)]
struct PolicyConfig(IUnknown);

unsafe impl Interface for PolicyConfig {
    type Vtable = PolicyVtable;
    const IID: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
}

#[repr(C)]
struct PolicyVtable {
    base: IUnknown_Vtbl,
    unused: [usize; 10],
    set_default_endpoint:
        unsafe extern "system" fn(*mut std::ffi::c_void, PCWSTR, ERole) -> HRESULT,
}

pub fn select(id: &str) -> std::result::Result<(), &'static str> {
    const FAILED: &str = "No se pudo cambiar la salida. Abre Sonido de Windows.";
    let available = outputs().map_err(|_| FAILED)?;
    if !available.iter().any(|output| output.id == id) {
        return Err("La salida ya no está disponible. Elige otra.");
    }
    let devices = enumerator().map_err(|_| FAILED)?;
    let policy: PolicyConfig =
        unsafe { CoCreateInstance(&POLICY_CLIENT, None, CLSCTX_INPROC_SERVER) }
            .map_err(|_| FAILED)?;
    let wide = crate::os::wide(id);
    // Leave the user's separate communications device alone.
    for role in [eConsole, eMultimedia] {
        if default_id(&devices, role).is_ok_and(|current| current == id) {
            continue;
        }
        unsafe {
            (policy.vtable().set_default_endpoint)(policy.as_raw(), PCWSTR(wide.as_ptr()), role)
                .ok()
        }
        .map_err(|_| FAILED)?;
    }
    Ok(())
}
