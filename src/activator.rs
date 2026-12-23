//! The waiting process becomes the UI on Guide release. A manual launch
//! cancels the wait instead, so only the UI polls a controller while playing.
use crate::os::{self, Handle, Pad};
use std::{env, os::windows::process::CommandExt, process::Command, ptr};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::*,
};

fn event_name(instance: &str) -> Vec<u16> {
    os::wide(format!("{instance}-ControllerStop"))
}

pub fn stop(instance: &str) {
    let event = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, event_name(instance).as_ptr()) };
    if !event.is_null() {
        let event = Handle(event);
        unsafe { SetEvent(event.0) };
    }
}

pub fn wait(instance: &str) -> Result<Option<Pad>, String> {
    // The named event doubles as a singleton for this user's waiting process.
    let event = unsafe { CreateEventW(ptr::null(), 1, 0, event_name(instance).as_ptr()) };
    if event.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let event = Handle(event);
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return Ok(None);
    }
    // Check *after* publishing the event. A concurrently starting UI either
    // has its mutex already or can now signal us to leave.
    let ui = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, os::wide(instance).as_ptr()) };
    if !ui.is_null() {
        drop(Handle(ui));
        return Ok(None);
    }
    let mut pad = Pad::new();
    loop {
        if pad.guide_released() {
            return Ok(Some(pad));
        }
        let interval = if pad.connected { 32 } else { 500 };
        match unsafe { WaitForSingleObject(event.0, interval) } {
            WAIT_OBJECT_0 => return Ok(None),
            WAIT_TIMEOUT => {}
            _ => return Err(std::io::Error::last_os_error().to_string()),
        }
    }
}

pub fn restart() -> Result<(), String> {
    // Start with a fresh address space so the art cache, SQLite and UI
    // resources are all returned to Windows when the user closes Playbox.
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    Command::new(exe)
        .arg("--listen")
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("No se pudo iniciar el activador del mando. {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listener_exits_when_ui_is_already_open() {
        let instance = format!("Local\\PlayboxTest-{}", std::process::id());
        let _ui = os::single_instance(&instance).unwrap().unwrap();
        assert!(wait(&instance).unwrap().is_none());
    }
}
