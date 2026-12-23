//! Use only a task already approved in Windows. Playbox never registers,
//! edits or elevates a task, and never supplies launch arguments to one.
use super::{Level, ext, manifest};
use crate::{db::Game, os};
use std::{
    path::{Path, PathBuf},
    ptr,
};
use windows::{
    Win32::System::{Com::*, TaskScheduler::*, Variant::VARIANT},
    core::{BSTR, Interface},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::ConvertStringSidToSidW, *},
    Storage::FileSystem::*,
    System::Threading::*,
    UI::Shell::{CSIDL_PROGRAM_FILES, CSIDL_PROGRAM_FILESX86, SHGetFolderPathW},
};

pub fn name(id: i64) -> String {
    format!("Playbox-{id}")
}
pub fn key(id: i64) -> String {
    format!("approved_task:{id}")
}

fn program_files(id: u32) -> Option<PathBuf> {
    let mut buf = [0u16; 260];
    if unsafe {
        SHGetFolderPathW(
            ptr::null_mut(),
            id as i32,
            ptr::null_mut(),
            0,
            buf.as_mut_ptr(),
        )
    } != 0
    {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(
        buf.split(|c| *c == 0).next()?,
    )))
}

// Probe effective access with OPEN_EXISTING. No writes or ACL changes.
// Unexpected errors (including sharing violations) fail closed.
fn protected(p: &Path, dir: bool) -> bool {
    let path = os::wide(p);
    unsafe {
        let attr = GetFileAttributesW(path.as_ptr());
        if attr == INVALID_FILE_ATTRIBUTES || attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
        for access in [
            FILE_WRITE_DATA,
            FILE_APPEND_DATA,
            WRITE_DAC,
            WRITE_OWNER,
            DELETE,
            FILE_DELETE_CHILD,
        ] {
            if !dir && access == FILE_DELETE_CHILD {
                continue;
            }
            let h = CreateFileW(
                path.as_ptr(),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                ptr::null_mut(),
            );
            if h != INVALID_HANDLE_VALUE {
                CloseHandle(h);
                return false;
            }
            if GetLastError() != ERROR_ACCESS_DENIED {
                return false;
            }
        }
    }
    true
}
fn same(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .replace('/', "\\")
        .eq_ignore_ascii_case(&b.to_string_lossy().replace('/', "\\"))
}

pub fn eligible(g: &Game) -> Result<(), &'static str> {
    let exe = Path::new(&g.launch);
    if !g.source.is_local() {
        return Err("La tienda gestiona el inicio del juego.");
    }
    if !exe.is_absolute()
        || !ext(exe, "exe")
        || !g.args.is_empty()
        || (!g.process.is_empty() && !same(exe, Path::new(&g.process)))
    {
        return Err("Se necesita un ejecutable directo sin argumentos.");
    }
    let dir = exe.parent().ok_or("Ruta no válida.")?;
    if !g.folder.is_empty() && !same(dir, Path::new(&g.folder)) {
        return Err("La carpeta debe coincidir con la del ejecutable.");
    }
    if !exe.is_file() || manifest(exe) != Level::Required {
        return Err("El ejecutable no exige elevación explícita.");
    }
    let root = [CSIDL_PROGRAM_FILES, CSIDL_PROGRAM_FILESX86]
        .into_iter()
        .filter_map(program_files)
        .find(|root| dir.ancestors().any(|p| same(root, p)))
        .ok_or("Se requiere una instalación protegida en Archivos de programa.")?;
    if exe
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
        || !protected(exe, false)
    {
        return Err("No se pudo verificar la protección del archivo.");
    }
    for parent in dir.ancestors() {
        if !protected(parent, true) {
            return Err("La carpeta permite cambios o no se pudo comprobar.");
        }
        if same(parent, &root) {
            break;
        }
    }
    Ok(())
}

fn current_user(account: &BSTR) -> bool {
    let name = os::wide(account.to_string());
    unsafe {
        let mut token = ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let token = os::Handle(token);
        let mut buffer = [0usize; 128];
        let mut needed = 0;
        if GetTokenInformation(
            token.0,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            &mut needed,
        ) == 0
        {
            return false;
        }
        let me = (*(buffer.as_ptr().cast::<TOKEN_USER>())).User.Sid;
        let mut sid = ptr::null_mut();
        if ConvertStringSidToSidW(name.as_ptr(), &mut sid) != 0 {
            let equal = EqualSid(me, sid) != 0;
            LocalFree(sid);
            return equal;
        }
        let mut bytes = [0usize; 32];
        let mut size = size_of_val(&bytes) as u32;
        let mut domain = [0u16; 256];
        let mut length = domain.len() as u32;
        let mut kind = 0;
        LookupAccountNameW(
            ptr::null(),
            name.as_ptr(),
            bytes.as_mut_ptr().cast(),
            &mut size,
            domain.as_mut_ptr(),
            &mut length,
            &mut kind,
        ) != 0
            && kind == SidTypeUser
            && EqualSid(me, bytes.as_mut_ptr().cast()) != 0
    }
}

fn checked(g: &Game) -> windows::core::Result<Option<IRegisteredTask>> {
    unsafe {
        let svc: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let empty = VARIANT::default();
        svc.Connect(&empty, &empty, &empty, &empty)?;
        let folder = svc.GetFolder(&BSTR::from("\\"))?;
        let task = folder.GetTask(&BSTR::from(name(g.id)))?;
        let def = task.Definition()?;
        let principal = def.Principal()?;
        let mut account = BSTR::default();
        let mut login = TASK_LOGON_TYPE::default();
        let mut level = TASK_RUNLEVEL_TYPE::default();
        principal.UserId(&mut account)?;
        principal.LogonType(&mut login)?;
        principal.RunLevel(&mut level)?;
        if login != TASK_LOGON_INTERACTIVE_TOKEN
            || level != TASK_RUNLEVEL_HIGHEST
            || !current_user(&account)
            || task.State()? != TASK_STATE_READY
        {
            return Ok(None);
        }
        let actions = def.Actions()?;
        let mut count = 0;
        actions.Count(&mut count)?;
        if count != 1 {
            return Ok(None);
        }
        def.Triggers()?.Count(&mut count)?;
        if count != 0 {
            return Ok(None);
        }
        let action: IExecAction = actions.get_Item(1)?.cast()?;
        let (mut file, mut args, mut work) = (BSTR::default(), BSTR::default(), BSTR::default());
        action.Path(&mut file)?;
        action.Arguments(&mut args)?;
        action.WorkingDirectory(&mut work)?;
        let path = PathBuf::from(file.to_string());
        if !args.is_empty()
            || !same(&path, Path::new(&g.launch))
            || !path
                .parent()
                .is_some_and(|dir| same(dir, Path::new(&work.to_string())))
        {
            return Ok(None);
        }
        Ok(Some(task))
    }
}

pub fn verify(g: &Game, run: bool) -> Result<(), String> {
    eligible(g)?;
    let task = checked(g).ok().flatten().ok_or_else(|| {
        format!(
            "No se encontró una tarea {} válida y accesible para tu cuenta.",
            name(g.id)
        )
    })?;
    if run {
        unsafe { task.Run(&VARIANT::default()) }
            .map_err(|_| "Windows no autorizó esta tarea. Revisa Permisos de ejecución.")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn excludes_clients_arguments_and_shortcuts() {
        for (file, source, args) in [
            (r"C:\Game.exe", "riot:game", ""),
            (r"C:\Local.lnk", "", ""),
            (r"C:\Local.exe", "", "--anything"),
            ("relative.exe", "", ""),
        ] {
            let game = Game {
                launch: file.into(),
                source: source.into(),
                args: args.into(),
                ..Default::default()
            };
            assert!(eligible(&game).is_err());
        }
    }
}
