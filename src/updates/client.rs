//! Read only the named game's download row. Commands are re-resolved on
//! every request. Never click coordinates, global controls or client dialogs.
use super::{Control, Phase, Sample};
use crate::{os, stores::Store};
use std::sync::Weak;
use windows::Win32::{
    System::{Com::*, Variant::VARIANT},
    UI::Accessibility::*,
};

pub(crate) fn executables(store: Store) -> &'static [&'static str] {
    match store {
        Store::Steam => &["steam.exe", "steamwebhelper.exe"],
        Store::Riot => &["RiotClientUx.exe", "RiotClientServices.exe"],
        Store::Epic => &["EpicGamesLauncher.exe"],
        Store::Ea => &["EADesktop.exe"],
        Store::Gog => &["GalaxyClient.exe"],
    }
}
fn button(name: &str) -> Option<Control> {
    match name.trim().to_lowercase().as_str() {
        "pause"
        | "pausar"
        | "pause download"
        | "pausar descarga"
        | "pause update"
        | "pausar actualización" => Some(Control::Pause),
        "resume"
        | "reanudar"
        | "resume download"
        | "reanudar descarga"
        | "resume update"
        | "reanudar actualización" => Some(Control::Resume),
        "cancel download" | "cancelar descarga" | "cancelar actualización" | "cancel update" => {
            Some(Control::Cancel)
        }
        _ => None,
    }
}
fn phase(name: &str) -> Option<Phase> {
    match name
        .trim()
        .trim_end_matches(['.', '…'])
        .to_lowercase()
        .as_str()
    {
        "downloading" | "descargando" | "downloading update" | "descargando actualización" => {
            Some(Phase::Downloading)
        }
        "updating" | "actualizando" => Some(Phase::Updating),
        "paused" | "en pausa" | "pausada" | "descarga pausada" | "download paused" => {
            Some(Phase::Paused)
        }
        "instalando" | "installing" => Some(Phase::Installing),
        "verificando" | "verifying" => Some(Phase::Verifying),
        "actualización cancelada"
        | "update cancelled"
        | "download cancelled"
        | "descarga cancelada" => Some(Phase::Cancelled),
        _ => None,
    }
}

pub(crate) fn inspect(
    store: Store,
    title: &str,
    sample: &mut Sample,
    request: Option<Control>,
    alive: &Weak<()>,
) -> bool {
    let processes: Vec<_> = os::process_list()
        .into_iter()
        .filter(|(_, name)| {
            executables(store)
                .iter()
                .any(|exe| exe.eq_ignore_ascii_case(name))
        })
        .map(|(pid, _)| pid)
        .collect();
    if processes.is_empty() || title.trim().is_empty() {
        return false;
    }
    unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            return false;
        }
        let ok = inspect_row(&processes, title, sample, request, alive).unwrap_or(false);
        CoUninitialize();
        ok
    }
}

#[allow(non_upper_case_globals)] // Win32 UIA constants keep the SDK spelling.
fn inspect_row(
    processes: &[u32],
    title: &str,
    sample: &mut Sample,
    request: Option<Control>,
    alive: &Weak<()>,
) -> windows::core::Result<bool> {
    unsafe {
        let api: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let desktop = api.GetRootElement()?;
        let title_condition =
            api.CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(title))?;
        // Client windows may be owned by another window. Match top-level
        // elements by process and require one unambiguous game title.
        let mut found = None;
        for &pid in processes {
            let filter =
                api.CreatePropertyCondition(UIA_ProcessIdPropertyId, &VARIANT::from(pid as i32))?;
            let windows = desktop.FindAll(TreeScope_Children, &filter)?;
            for i in 0..windows.Length()? {
                let root = windows.GetElement(i)?;
                if root.CurrentIsOffscreen()?.as_bool() {
                    continue;
                }
                let titles = root.FindAll(TreeScope_Descendants, &title_condition)?;
                match titles.Length()? {
                    0 => {}
                    1 if found.is_none() => found = Some(titles.GetElement(0)?),
                    _ => return Ok(false),
                }
            }
        }
        let Some(mut row) = found else {
            return Ok(false);
        };
        let walker = api.ControlViewWalker()?;
        for _ in 0..4 {
            let kind = row.CurrentControlType()?;
            if matches!(
                kind,
                UIA_ListItemControlTypeId | UIA_DataItemControlTypeId | UIA_GroupControlTypeId
            ) {
                break;
            }
            row = walker.GetParentElement(&row)?;
        }
        let kind = row.CurrentControlType()?;
        if !matches!(
            kind,
            UIA_ListItemControlTypeId | UIA_DataItemControlTypeId | UIA_GroupControlTypeId
        ) || row.CurrentIsOffscreen()?.as_bool()
        {
            return Ok(false);
        }
        if kind == UIA_GroupControlTypeId && row.CurrentName()?.to_string() != title {
            return Ok(false);
        }
        let children = row.FindAll(TreeScope_Descendants, &api.CreateTrueCondition()?)?;
        let count = children.Length()?;
        if !(1..=40).contains(&count) {
            return Ok(false);
        }
        let mut observed = None;
        let mut percent = None;
        let mut actions = Vec::new();
        for i in 0..count {
            let child = children.GetElement(i)?;
            let kind = child.CurrentControlType()?;
            if matches!(kind, UIA_ListItemControlTypeId | UIA_DataItemControlTypeId) {
                return Ok(false);
            }
            let name = child.CurrentName()?.to_string();
            if kind == UIA_ButtonControlTypeId {
                if let Some(action) = button(&name)
                    && child.CurrentIsEnabled()?.as_bool()
                    && !child.CurrentIsOffscreen()?.as_bool()
                    && let Ok(pattern) =
                        child.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                {
                    if actions.iter().any(|(a, _)| *a == action) {
                        return Ok(false);
                    }
                    actions.push((action, pattern));
                }
            } else if kind == UIA_ProgressBarControlTypeId {
                if let Ok(range) = child
                    .GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId)
                {
                    let (min, max, value) = (
                        range.CurrentMinimum()?,
                        range.CurrentMaximum()?,
                        range.CurrentValue()?,
                    );
                    if max > min && (min..=max).contains(&value) {
                        percent = Some(((value - min) * 100.0 / (max - min)) as u8);
                    }
                }
            } else if let Some(p) = phase(&name) {
                if observed.is_some_and(|old| old != p) {
                    return Ok(false);
                }
                observed = Some(p);
            } else if let Some(p) = name
                .trim()
                .strip_suffix('%')
                .and_then(|s| s.trim().parse::<u8>().ok())
                .filter(|v| *v <= 100)
            {
                percent = Some(p);
            }
        }
        if let Some(p) = observed
            && p != sample.phase
        {
            *sample = Sample::new(p)
        }
        if !matches!(
            sample.phase,
            Phase::Paused | Phase::Downloading | Phase::Updating
        ) {
            return Ok(false);
        }
        if sample.percent.is_none() {
            sample.percent = percent
        }
        for (action, control) in actions {
            if (action == Control::Resume && sample.phase != Phase::Paused)
                || (action == Control::Pause && sample.phase == Phase::Paused)
            {
                continue;
            }
            sample.controls.push(action);
            if request == Some(action) && alive.strong_count() != 0 {
                control.Invoke()?;
                return Ok(true);
            }
        }
        Ok(false)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_global_or_ambiguous_commands() {
        for name in [
            "Cancelar",
            "Cancel",
            "Pause all",
            "Pausar todas",
            "Uninstall",
            "Cancel installation",
        ] {
            assert_eq!(button(name), None)
        }
        assert_eq!(button("Cancelar actualización"), Some(Control::Cancel));
        assert_eq!(button("Resume Download"), Some(Control::Resume));
    }
}
