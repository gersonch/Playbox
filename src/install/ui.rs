//! A client action is offered only for a single, visible game-specific control.
//! Resolve it again on A. Never send keys, click coordinates or accept agreements.
use super::{Command, Offer};
use crate::{clients, os, stores::Store};
use std::sync::Weak;
use windows::Win32::{
    System::{Com::*, Variant::VARIANT},
    UI::Accessibility::*,
};

fn install_label(label: &str, name: &str) -> Option<bool> {
    let lower = label.trim().to_lowercase();
    for action in [
        "install",
        "instalar",
        "descargar",
        "download",
        "iniciar descarga",
        "start download",
    ] {
        if lower == action {
            return Some(false);
        }
        if lower == format!("{action} {}", name.trim().to_lowercase()) {
            return Some(true);
        }
    }
    None
}
fn identifies(label: &str, game: &str) -> bool {
    let name = game.trim().to_lowercase();
    let label = label.trim().to_lowercase();
    !name.is_empty()
        && (label == name
            || [
                "install",
                "instalar",
                "download",
                "descargar",
                "instalación de",
                "installing",
            ]
            .iter()
            .any(|prefix| {
                label.strip_prefix(prefix).is_some_and(|s| {
                    s.starts_with([' ', ':', '-', '–'])
                        && s.trim_start_matches([' ', ':', '-', '–']) == name
                })
            }))
}
fn consent(label: &str) -> bool {
    let l = label.to_lowercase();
    [
        "i accept",
        "i agree",
        "license agreement",
        "terms of use",
        "terms of service",
        "acepto",
        "acuerdo de licencia",
        "contrato de licencia",
        "términos de uso",
        "condiciones de uso",
        "eula",
    ]
    .iter()
    .any(|v| l.contains(v))
}
fn location(label: &str) -> bool {
    label.as_bytes().windows(3).any(|v| {
        v[0].is_ascii_alphabetic() && v[1] == b':' && matches!(v[2], b'\\' | b'/' | b')' | b' ')
    }) || (label.len() == 2 && label.as_bytes()[0].is_ascii_alphabetic() && label.ends_with(':'))
}

type Invoke = IUIAutomationInvokePattern;
type Select = IUIAutomationSelectionItemPattern;
struct Candidate {
    offer: Offer,
    button: Invoke,
    paths: Vec<Select>,
}
pub(super) fn inspect(
    store: Store,
    title: &str,
    command: Option<&Command>,
    alive: &Weak<()>,
    navigated: &mut bool,
) -> Option<Offer> {
    let path = store.executable()?.canonicalize().ok()?;
    let folder = path.parent()?;
    let pids: Vec<_> = clients::pids(store)
        .into_iter()
        .filter(|&pid| {
            os::process_path(pid)
                .and_then(|p| p.canonicalize().ok())
                .is_some_and(|p| p.starts_with(folder))
        })
        .collect();
    if pids.is_empty() || title.trim().is_empty() {
        return None;
    }
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let result = read(&pids, store, title, command, alive, navigated)
            .ok()
            .flatten();
        CoUninitialize();
        result
    }
}

fn candidate(
    api: &IUIAutomation,
    button: &IUIAutomationElement,
    game: &str,
    direct: bool,
) -> windows::core::Result<Option<Candidate>> {
    unsafe {
        let walker = api.ControlViewWalker()?;
        let mut scope = button.clone();
        let mut found = direct;
        for _ in 0..7 {
            scope = walker.GetParentElement(&scope)?;
            let kind = scope.CurrentControlType()?;
            let top = kind == UIA_WindowControlTypeId;
            if scope.CurrentProcessId()? != button.CurrentProcessId()? {
                break;
            }
            let children = scope.FindAll(TreeScope_Descendants, &api.CreateTrueCondition()?)?;
            let count = children.Length()?;
            if count > 100 {
                break;
            }
            found |= identifies(&scope.CurrentName()?.to_string(), game);
            let mut actions = 0;
            let mut locations = Vec::new();
            let mut paths = Vec::new();
            for i in 0..count {
                let node = children.GetElement(i)?;
                let label = node.CurrentName()?.to_string();
                let role = node.CurrentControlType()?;
                if node.CurrentIsOffscreen()?.as_bool() {
                    continue;
                }
                if consent(&label) {
                    return Ok(None);
                }
                found |= identifies(&label, game);
                if role == UIA_ButtonControlTypeId && install_label(&label, game).is_some() {
                    actions += 1;
                }
                if [UIA_RadioButtonControlTypeId, UIA_ListItemControlTypeId].contains(&role)
                    && node.CurrentIsEnabled()?.as_bool()
                    && location(&label)
                    && let Ok(select) =
                        node.GetCurrentPatternAs::<Select>(UIA_SelectionItemPatternId)
                {
                    locations.push((label, select.CurrentIsSelected()?.as_bool()));
                    paths.push(select);
                }
            }
            if actions > 1 {
                return Ok(None);
            }
            if found
                && actions == 1
                && (top
                    || kind == UIA_GroupControlTypeId
                    || kind == UIA_ListItemControlTypeId
                    || kind == UIA_DataItemControlTypeId
                    || !locations.is_empty())
            {
                return Ok(Some(Candidate {
                    offer: Offer {
                        button: button.CurrentName()?.to_string(),
                        locations,
                    },
                    button: button.GetCurrentPatternAs::<Invoke>(UIA_InvokePatternId)?,
                    paths,
                }));
            }
            if top {
                break;
            }
        }
    }
    Ok(None)
}

fn read(
    pids: &[u32],
    store: Store,
    title: &str,
    command: Option<&Command>,
    alive: &Weak<()>,
    navigated: &mut bool,
) -> windows::core::Result<Option<Offer>> {
    unsafe {
        let api: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let desktop = api.GetRootElement()?;
        let mut candidate_found = None;
        let mut navigation = Vec::new();
        let buttons = api.CreatePropertyCondition(
            UIA_ControlTypePropertyId,
            &VARIANT::from(UIA_ButtonControlTypeId.0),
        )?;
        for &pid in pids {
            let filter =
                api.CreatePropertyCondition(UIA_ProcessIdPropertyId, &VARIANT::from(pid as i32))?;
            let windows = desktop.FindAll(TreeScope_Children, &filter)?;
            for w in 0..windows.Length()? {
                let window = windows.GetElement(w)?;
                if window.CurrentIsOffscreen()?.as_bool() {
                    continue;
                }
                let nodes = window.FindAll(TreeScope_Descendants, &buttons)?;
                for i in 0..nodes.Length()?.min(500) {
                    let node = nodes.GetElement(i)?;
                    let label = node.CurrentName()?.to_string();
                    if !node.CurrentIsEnabled()?.as_bool() || node.CurrentIsOffscreen()?.as_bool() {
                        continue;
                    }
                    if let Some(direct) = install_label(&label, title)
                        && let Some(hit) = candidate(&api, &node, title, direct)?
                    {
                        if candidate_found.is_some() {
                            return Ok(None);
                        }
                        candidate_found = Some(hit);
                    }
                    let nav = match store {
                        Store::Ea => matches!(
                            label.to_lowercase().as_str(),
                            "library" | "my library" | "biblioteca" | "mi biblioteca"
                        ),
                        Store::Riot => label.to_lowercase() == title.to_lowercase(),
                        _ => false,
                    };
                    if nav && let Ok(link) = node.GetCurrentPatternAs::<Invoke>(UIA_InvokePatternId)
                    {
                        navigation.push(link)
                    }
                }
            }
        }
        if alive.strong_count() == 0 {
            return Ok(None);
        }
        let Some(entry) = candidate_found else {
            if !*navigated && navigation.len() == 1 && command.is_none() {
                navigation[0].Invoke()?;
                *navigated = true;
            }
            return Ok(None);
        };
        match command {
            Some(Command::Confirm(expected)) if *expected == entry.offer => {
                entry.button.Invoke()?;
                return Ok(Some(Offer::default()));
            }
            Some(Command::Select(expected, path)) if *expected == entry.offer => {
                let matches: Vec<_> = entry
                    .offer
                    .locations
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| v.0 == *path)
                    .collect();
                if let [(index, _)] = matches.as_slice() {
                    entry.paths[*index].Select()?;
                    let mut result = entry.offer;
                    for (loc, p) in result.locations.iter_mut().zip(entry.paths) {
                        loc.1 = p.CurrentIsSelected()?.as_bool();
                    }
                    return Ok(Some(result));
                }
            }
            _ => {}
        }
        Ok(Some(entry.offer))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Requires an interactive desktop and the local tests/InstallerQA.cs fixture"]
    fn simulated_picker_only() {
        let mut child = std::process::Command::new(
            std::env::current_dir()
                .unwrap()
                .join("target/InstallerQA.exe"),
        )
        .spawn()
        .unwrap();
        let active = std::sync::Arc::new(());
        let weak = std::sync::Arc::downgrade(&active);
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
        let probe = |command: Option<&Command>| {
            for _ in 0..20 {
                std::thread::sleep(std::time::Duration::from_millis(350));
                if let Ok(Some(result)) = read(
                    &[child.id()],
                    Store::Gog,
                    "Demo Playbox",
                    command,
                    &weak,
                    &mut false,
                ) {
                    return result;
                }
            }
            panic!("no control")
        };
        let offer = probe(None);
        assert_eq!(offer.locations.len(), 2);
        let updated = probe(Some(&Command::Select(
            offer.clone(),
            offer.locations[1].0.clone(),
        )));
        assert!(updated.locations[1].1);
        assert_eq!(probe(Some(&Command::Confirm(offer))), updated);
        assert!(probe(Some(&Command::Confirm(updated))).button.is_empty());
        assert_eq!(child.wait().unwrap().code(), Some(42));
        unsafe { CoUninitialize() };
    }
    #[test]
    fn only_explicit_install_controls_for_the_chosen_game() {
        assert!(identifies("Instalar - Demo", "Demo"));
        assert!(!identifies("Instalar - Demo 2", "Demo"));
        assert!(consent("I agree to the terms of use"));
        assert!(consent("Acepto el contrato de licencia"));
        assert_eq!(install_label("Descargar Demo", "Demo"), Some(true));
        assert_eq!(install_label("Instalar", "Demo"), Some(false));
        for s in [
            "Aceptar",
            "Siguiente",
            "Comprar",
            "Install all",
            "Descargar Demo 2",
        ] {
            assert_eq!(install_label(s, "Demo"), None)
        }
        assert!(location("Biblioteca (D:)"));
        assert!(!location("Crear acceso directo"));
    }
}
