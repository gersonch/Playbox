//! Read the launch chain without starting programs or loading their code.
pub mod approved;
use crate::{
    db::{Db, Game},
    os,
    stores::Store,
};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    ptr,
};
use windows::{
    Win32::{
        System::Com::*,
        UI::Shell::{IShellLinkW, ShellLink},
    },
    core::{Interface, PCWSTR},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{LibraryLoader::*, Registry::*},
};

const LAYERS: &str = r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Normal,
    Required,
    Highest,
    Unknown,
}

fn parse_manifest(data: &[u8]) -> Level {
    let text = if data.starts_with(&[0xff, 0xfe]) || data.starts_with(&[b'<', 0]) {
        String::from_utf16_lossy(
            &data
                .chunks_exact(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect::<Vec<_>>(),
        )
    } else {
        String::from_utf8_lossy(data).into_owned()
    };
    let mut rest = text.as_str();
    while let Some((_, after)) = rest.split_once('<') {
        if after.starts_with("!--") {
            rest = after.split_once("-->").map_or("", |(_, rest)| rest);
            continue;
        }
        let Some((tag, next)) = after.split_once('>') else {
            break;
        };
        rest = next;
        if tag
            .split_whitespace()
            .next()
            .and_then(|v| v.rsplit(':').next())
            != Some("requestedExecutionLevel")
        {
            continue;
        }
        let Some((_, value)) = tag.split_once("level") else {
            continue;
        };
        let Some(v) = value.trim_start().strip_prefix('=').map(str::trim_start) else {
            continue;
        };
        let Some(q @ ('\'' | '"')) = v.chars().next() else {
            continue;
        };
        return match v[1..].split(q).next() {
            Some("asInvoker") => Level::Normal,
            Some("requireAdministrator") => Level::Required,
            Some("highestAvailable") => Level::Highest,
            _ => Level::Unknown,
        };
    }
    Level::Unknown
}

fn manifest(path: &Path) -> Level {
    let name = os::wide(path);
    unsafe {
        let module = LoadLibraryExW(
            name.as_ptr(),
            ptr::null_mut(),
            LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE,
        );
        if module.is_null() {
            return Level::Unknown;
        }
        let resource = FindResourceW(module, 1usize as *const u16, 24usize as *const u16);
        let mut level = Level::Unknown;
        if !resource.is_null() {
            let len = SizeofResource(module, resource) as usize;
            let data = LoadResource(module, resource);
            if !data.is_null() && (1..=1024 * 1024).contains(&len) {
                let bytes = LockResource(data);
                if !bytes.is_null() {
                    level = parse_manifest(std::slice::from_raw_parts(bytes.cast(), len));
                }
            }
        }
        FreeLibrary(module);
        level
    }
}

fn has_flag(value: &str) -> bool {
    value
        .split_whitespace()
        .any(|t| t.eq_ignore_ascii_case("RUNASADMIN"))
}
fn remove_flag(value: &str) -> String {
    let remaining: Vec<_> = value
        .split_whitespace()
        .filter(|v| !v.eq_ignore_ascii_case("RUNASADMIN"))
        .collect();
    if remaining.iter().all(|s| matches!(*s, "~" | "#" | "!")) {
        String::new()
    } else {
        remaining.join(" ")
    }
}

fn layer(root: HKEY, path: &Path) -> Option<String> {
    let mut buffer = [0u16; 4096];
    let mut size = size_of_val(&buffer) as u32;
    match unsafe {
        RegGetValueW(
            root,
            os::wide(LAYERS).as_ptr(),
            os::wide(path).as_ptr(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    } {
        ERROR_SUCCESS => Some(String::from_utf16_lossy(buffer.split(|c| *c == 0).next()?)),
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Some(String::new()),
        _ => None,
    }
}

fn shortcut(path: &Path) -> Option<PathBuf> {
    let mut buffer = vec![0u16; 32768];
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        file.Load(PCWSTR(os::wide(path).as_ptr()), STGM_READ).ok()?;
        link.GetPath(&mut buffer, ptr::null_mut(), 0).ok()?;
    }
    let p = PathBuf::from(String::from_utf16_lossy(buffer.split(|c| *c == 0).next()?));
    p.is_absolute().then_some(p)
}

fn link_admin(path: &Path) -> bool {
    let mut header = [0u8; 24];
    fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut header))
        .is_ok()
        && header[..4] == [0x4c, 0, 0, 0]
        && header[21] & 0x20 != 0
}
fn ext(path: &Path, kind: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(kind))
}

pub struct Entry {
    pub path: PathBuf,
    level: Level,
    user: Option<String>,
    machine: Option<String>,
    link: bool,
    pub restore: Option<String>,
}

impl Entry {
    fn inspect(path: PathBuf, db: &Db) -> Self {
        let user = layer(HKEY_CURRENT_USER, &path);
        let machine = layer(HKEY_LOCAL_MACHINE, &path);
        let previous = db.setting(&backup_key(&path));
        let restore = (has_flag(&previous) && user.as_ref() == Some(&remove_flag(&previous)))
            .then_some(previous);
        let link = ext(&path, "lnk");
        let level = if link && link_admin(&path) {
            Level::Required
        } else if link {
            Level::Unknown
        } else {
            manifest(&path)
        };
        Self {
            path,
            level,
            user,
            machine,
            link,
            restore,
        }
    }
    pub fn label(&self) -> &'static str {
        if self.machine.as_deref().is_some_and(has_flag) {
            return "Administrador · Todo el equipo";
        }
        if self.user.as_deref().is_some_and(has_flag) {
            return "Administrador · Tu cuenta";
        }
        match self.level {
            Level::Required if self.link => "Administrador · Acceso directo",
            Level::Required => "Requiere administrador",
            Level::Highest => "Máximo disponible",
            _ if self.user.is_none() || self.machine.is_none() => "Compatibilidad sin comprobar",
            _ if self.link => "Acceso directo",
            Level::Normal => "Sin elevación explícita",
            Level::Unknown => "Sin nivel verificable",
        }
    }
    pub fn can_remove(&self) -> bool {
        self.user.as_deref().is_some_and(has_flag)
            && self.level == Level::Normal
            && self.machine.as_deref().is_some_and(|s| !has_flag(s))
    }
    pub fn change(&self, db: &Db) -> Result<(), String> {
        let error = "La configuración cambió. Vuelve a revisar los permisos.";
        let now = layer(HKEY_CURRENT_USER, &self.path).ok_or(error)?;
        if self.user.as_ref() != Some(&now) {
            return Err(error.into());
        }
        let new = if let Some(old) = &self.restore {
            if remove_flag(old) != now || !has_flag(old) {
                return Err(error.into());
            }
            old.clone()
        } else {
            if !self.can_remove() || manifest(&self.path) != Level::Normal {
                return Err(error.into());
            }
            db.set(&backup_key(&self.path), &now)?;
            remove_flag(&now)
        };
        let mut key = ptr::null_mut();
        let name = os::wide(&self.path);
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                os::wide(LAYERS).as_ptr(),
                0,
                ptr::null(),
                0,
                KEY_SET_VALUE,
                ptr::null(),
                &mut key,
                ptr::null_mut(),
            )
        };
        if status != 0 {
            return Err(std::io::Error::from_raw_os_error(status as i32).to_string());
        }
        let status = unsafe {
            let result = if new.is_empty() {
                RegDeleteValueW(key, name.as_ptr())
            } else {
                let data = os::wide(&new);
                RegSetValueExW(
                    key,
                    name.as_ptr(),
                    0,
                    REG_SZ,
                    data.as_ptr().cast(),
                    (data.len() * 2) as u32,
                )
            };
            RegCloseKey(key);
            result
        };
        if status != 0 || layer(HKEY_CURRENT_USER, &self.path).as_ref() != Some(&new) {
            return Err("No se pudo confirmar el cambio en Windows.".into());
        }
        if self.restore.is_some() {
            db.set(&backup_key(&self.path), "")?;
        }
        Ok(())
    }
}
fn backup_key(path: &Path) -> String {
    format!("compat_backup:{}", path.to_string_lossy().to_lowercase())
}

fn primary(g: &Game) -> Option<PathBuf> {
    let path = Path::new(&g.launch);
    if path.is_absolute() {
        return Some(path.to_owned());
    }
    let scheme = match g.source.store? {
        Store::Steam => "steam",
        Store::Epic => "com.epicgames.launcher",
        _ => return None,
    };
    let cmd = os::registry_value(
        HKEY_CLASSES_ROOT,
        &format!(r"{scheme}\shell\open\command"),
        "",
    )?;
    let cmd = cmd.trim_start();
    let path = if let Some(rest) = cmd.strip_prefix('"') {
        rest.split_once('"')?.0
    } else {
        cmd.split_whitespace().next()?
    };
    Some(PathBuf::from(path))
}

pub fn may_prompt(g: &Game) -> bool {
    let Some(p) = primary(g) else { return false };
    if !p.is_absolute() {
        return false;
    }
    let p = if ext(&p, "lnk") {
        if link_admin(&p) {
            return true;
        }
        let Some(target) = shortcut(&p) else {
            return false;
        };
        target
    } else {
        p
    };
    ext(&p, "exe")
        && (layer(HKEY_CURRENT_USER, &p).is_some_and(|v| has_flag(&v))
            || layer(HKEY_LOCAL_MACHINE, &p).is_some_and(|v| has_flag(&v))
            || matches!(manifest(&p), Level::Required | Level::Highest))
}

pub fn inspect(g: &Game, db: &Db) -> Vec<Entry> {
    let mut paths = Vec::new();
    if let Some(p) = primary(g) {
        if ext(&p, "lnk")
            && let Some(target) = shortcut(&p)
        {
            paths.push(target)
        }
        paths.push(p);
    }
    if !g.process.is_empty() {
        paths.push(PathBuf::from(&g.process));
    }
    if !g.folder.is_empty()
        && Path::new(&g.folder).is_absolute()
        && let Ok(entries) = fs::read_dir(&g.folder)
    {
        let mut files: Vec<_> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| ext(p, "exe"))
            .take(16)
            .collect();
        files.sort();
        paths.extend(files);
    }
    let mut seen = std::collections::HashSet::new();
    paths
        .into_iter()
        .filter(|p| p.is_absolute() && (ext(p, "lnk") || ext(p, "exe")) && p.is_file())
        .map(|p| PathBuf::from(p.to_string_lossy().replace('/', "\\")))
        .filter(|p| seen.insert(p.to_string_lossy().to_lowercase()))
        .map(|p| Entry::inspect(p, db))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_other_compatibility_settings() {
        assert_eq!(
            remove_flag("~ DISABLEDXMAXIMIZEDWINDOWEDMODE RUNASADMIN"),
            "~ DISABLEDXMAXIMIZEDWINDOWEDMODE"
        );
        assert_eq!(remove_flag("~ RunAsAdmin"), "");
        assert!(!has_flag("NOTRUNASADMIN"));
    }

    #[test]
    fn modification_is_only_offered_for_user_forced_normal_apps() {
        let mut e = Entry {
            path: PathBuf::new(),
            level: Level::Normal,
            user: Some("~ RUNASADMIN".into()),
            machine: Some(String::new()),
            link: false,
            restore: None,
        };
        assert!(e.can_remove());
        for level in [Level::Required, Level::Highest, Level::Unknown] {
            e.level = level;
            assert!(!e.can_remove());
        }
        e.level = Level::Normal;
        e.machine = Some("~ RUNASADMIN".into());
        assert!(!e.can_remove());
        e.machine = None;
        assert!(!e.can_remove());
    }
    #[test]
    fn reads_manifest_and_ignores_comments() {
        assert_eq!(parse_manifest(br#"<!-- <requestedExecutionLevel level="asInvoker"/> --><v3:requestedExecutionLevel level = 'requireAdministrator' />"#),Level::Required);
        assert_eq!(
            parse_manifest(br#"<requestedExecutionLevel level="asInvoker" uiAccess="false"/>"#),
            Level::Normal
        );
        assert_eq!(parse_manifest(b"missing"), Level::Unknown);
    }
}
