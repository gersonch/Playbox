//! Limit accessibility queries to the client's own windows. Never invoke
//! download, install, consent or confirmation controls during a scan.
use crate::{db::Game, stores::Store};
use windows::Win32::{
    System::{Com::*, Variant::VARIANT},
    UI::Accessibility::*,
};

#[derive(Default)]
pub(super) struct View {
    pub busy: bool,
    pub games: Vec<Game>,
    pub library: bool,
}

fn activity(name: &str) -> bool {
    let lower = name.to_lowercase();
    [
        "descargando",
        "descarga en curso",
        "pausar descarga",
        "descarga pausada",
        "instalando",
        "sincronizando",
        "guardando en la nube",
        "cargando partidas",
        "actualizando",
        "verificando",
        "en ejecución",
        "jugando",
        "iniciar sesión",
        "downloading",
        "pause download",
        "download paused",
        "uploading",
        "syncing",
        "synchronizing",
        "saving to cloud",
        "installing",
        "verifying",
        "updating",
        "running game",
        "sign in",
        "log in",
    ]
    .iter()
    .any(|s| lower.contains(s))
}

fn download_title(label: &str) -> Option<String> {
    let lower = label.to_lowercase();
    for prefix in ["descargar ", "download ", "instalar ", "install "] {
        if lower.starts_with(prefix) {
            let title = label.get(prefix.len()..)?.trim();
            if !title.is_empty()
                && title.len() <= 240
                && !matches!(
                    title.to_lowercase().as_str(),
                    "ahora"
                        | "now"
                        | "juego"
                        | "game"
                        | "ea app"
                        | "actualización"
                        | "update"
                        | "todo"
                        | "all"
                        | "manager"
                        | "gestor"
                        | "contenido adicional"
                        | "add-ons"
                )
            {
                return Some(title.into());
            }
        }
    }
    None
}

pub(super) fn inspect(store: Store, pids: &[u32], navigate: bool, collect: bool) -> Option<View> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let result = read(store, pids, navigate, collect).ok();
        CoUninitialize();
        result
    }
}

fn read(store: Store, pids: &[u32], navigate: bool, collect: bool) -> windows::core::Result<View> {
    let mut view = View::default();
    unsafe {
        let api: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let desktop = api.GetRootElement()?;
        let all = api.CreateTrueCondition()?;
        for &pid in pids {
            let filter =
                api.CreatePropertyCondition(UIA_ProcessIdPropertyId, &VARIANT::from(pid as i32))?;
            let windows = desktop.FindAll(TreeScope_Children, &filter)?;
            for i in 0..windows.Length()? {
                let window = windows.GetElement(i)?;
                if window.CurrentIsOffscreen()?.as_bool() {
                    continue;
                }
                let nodes = window.FindAll(TreeScope_Descendants, &all)?;
                let mut titles = vec![];
                let mut library = None;
                let mut in_library = false;
                let count = nodes.Length()?;
                for j in 0..count.min(1600) {
                    let node = nodes.GetElement(j)?;
                    let kind = node.CurrentControlType()?;
                    let name = node.CurrentName()?.to_string();
                    let label = name.trim();
                    if (kind == UIA_ProgressBarControlTypeId || activity(label))
                        && !node.CurrentIsOffscreen()?.as_bool()
                    {
                        view.busy = true;
                    }
                    if store != Store::Ea || !collect {
                        continue;
                    }
                    if matches!(
                        label.to_lowercase().as_str(),
                        "biblioteca"
                            | "mi biblioteca"
                            | "library"
                            | "my library"
                            | "colección"
                            | "collection"
                    ) {
                        if kind == UIA_ButtonControlTypeId
                            || kind == UIA_HyperlinkControlTypeId
                            || kind == UIA_TabItemControlTypeId
                        {
                            if !node.CurrentIsOffscreen()?.as_bool() {
                                library = Some(node.clone())
                            }
                        } else {
                            in_library = true;
                        }
                    }
                    if kind == UIA_ButtonControlTypeId {
                        if let Some(title) = download_title(label) {
                            titles.push(title)
                        } else if matches!(
                            label.to_lowercase().as_str(),
                            "descargar" | "download" | "instalar" | "install"
                        ) && let Ok(row) =
                            api.ControlViewWalker()?.GetParentElement(&node)
                            && [
                                UIA_GroupControlTypeId,
                                UIA_ListItemControlTypeId,
                                UIA_DataItemControlTypeId,
                            ]
                            .contains(&row.CurrentControlType()?)
                        {
                            let title = row.CurrentName()?.to_string();
                            if !title.is_empty() && title != label && title.len() <= 240 {
                                titles.push(title)
                            }
                        }
                    }
                }
                if navigate
                    && !in_library
                    && let Some(link) = library
                    && let Ok(action) =
                        link.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                {
                    action.Invoke()?;
                    return Ok(view);
                }
                if in_library {
                    view.library = true;
                    for name in titles {
                        let source = crate::stores::GameSource::new(
                            Store::Ea,
                            format!("library:{}", name.to_lowercase()),
                        );
                        if !view.games.iter().any(|g| g.source == source) {
                            view.games.push(Game {
                                source,
                                name,
                                ..Game::default()
                            })
                        }
                    }
                }
            }
        }
    }
    Ok(view)
}

// Some clients hide on WM_CLOSE. Only use a named notification-area icon
// while Playbox is foreground, and verify the resulting menu's process.
pub(super) fn tray_exit(store: Store, owner: u32) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    unsafe {
        if crate::os::window_pid(GetForegroundWindow()) != Some(std::process::id())
            || CoInitializeEx(None, COINIT_MULTITHREADED).is_err()
        {
            return false;
        }
        let ok = tray_command(store, owner).unwrap_or(false);
        CoUninitialize();
        ok
    }
}

fn tray_command(store: Store, owner: u32) -> windows::core::Result<bool> {
    use windows::core::Interface;
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, GetForegroundWindow};
    let labels: &[&str] = match store {
        Store::Epic => &["Epic Games Launcher"],
        Store::Gog => &["GOG GALAXY", "GOG Galaxy 2.0"],
        Store::Riot => &["Riot Client", "Cliente de Riot"],
        Store::Ea => &["EA app", "EA Desktop"],
        Store::Steam => return Ok(false),
    };
    unsafe {
        let taskbar = FindWindowW(windows_sys::w!("Shell_TrayWnd"), std::ptr::null());
        if taskbar.is_null() {
            return Ok(false);
        }
        let api: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let root = api.ElementFromHandle(windows::Win32::Foundation::HWND(taskbar))?;
        let icons = root.FindAll(TreeScope_Descendants, &api.CreateTrueCondition()?)?;
        let mut icon = None;
        for i in 0..icons.Length()?.min(400) {
            let item = icons.GetElement(i)?;
            if !item
                .CurrentClassName()?
                .to_string()
                .ends_with("NotifyIconView")
                || item.CurrentIsOffscreen()?.as_bool()
            {
                continue;
            }
            let label = item.CurrentName()?.to_string();
            if labels
                .iter()
                .any(|key| key.eq_ignore_ascii_case(label.trim()))
            {
                if icon.is_some() {
                    return Ok(false);
                }
                icon = Some(item);
            }
        }
        let Some(icon) = icon else { return Ok(false) };
        if crate::os::window_pid(GetForegroundWindow()) != Some(std::process::id()) {
            return Ok(false);
        }
        icon.cast::<IUIAutomationElement3>()?.ShowContextMenu()?;
        std::thread::sleep(std::time::Duration::from_millis(260));
        let filter =
            api.CreatePropertyCondition(UIA_ProcessIdPropertyId, &VARIANT::from(owner as i32))?;
        let windows = api.GetRootElement()?.FindAll(TreeScope_Children, &filter)?;
        let mut command = None;
        for i in 0..windows.Length()? {
            let menu = windows.GetElement(i)?;
            if menu.CurrentControlType()? != UIA_MenuControlTypeId
                || menu.CurrentIsOffscreen()?.as_bool()
            {
                continue;
            }
            let items = menu.FindAll(TreeScope_Descendants, &api.CreateTrueCondition()?)?;
            for j in 0..items.Length()?.min(50) {
                let item = items.GetElement(j)?;
                if item.CurrentControlType()? != UIA_MenuItemControlTypeId
                    || item.CurrentProcessId()? as u32 != owner
                    || item.CurrentIsOffscreen()?.as_bool()
                    || !item.CurrentIsEnabled()?.as_bool()
                {
                    continue;
                }
                let name = item.CurrentName()?.to_string();
                if matches!(
                    name.trim().to_lowercase().as_str(),
                    "exit"
                        | "quit"
                        | "salir"
                        | "salir de riot client"
                        | "exit riot client"
                        | "salir de ea app"
                        | "exit ea app"
                ) {
                    if command.is_some() {
                        return Ok(false);
                    }
                    command = Some(item);
                }
            }
        }
        if let Some(item) = command {
            item.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?
                .Invoke()?;
            return Ok(true);
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn excludes_generic_controls() {
        assert_eq!(
            download_title("Descargar Juego A").as_deref(),
            Some("Juego A")
        );
        assert_eq!(download_title("Install now"), None);
        assert!(activity("Sincronizando guardados…"));
        assert!(activity("Downloading 46%"));
        assert!(!activity("Biblioteca"));
    }
}
