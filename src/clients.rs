mod ui;

use crate::{
    db::Game,
    os,
    running::GameProcess,
    steam,
    stores::{self, Discovery, Store},
    updates::client::executables,
};
use std::{
    collections::HashMap,
    os::windows::process::CommandExt,
    process::Command,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    System::Threading::{GetProcessIoCounters, IO_COUNTERS, WaitForSingleObject},
    UI::WindowsAndMessaging::{GetForegroundWindow, PostMessageW, WM_CLOSE},
};

pub fn pids(store: Store) -> Vec<u32> {
    os::process_list()
        .into_iter()
        .filter(|(_, name)| {
            executables(store)
                .iter()
                .any(|e| name.eq_ignore_ascii_case(e))
        })
        .map(|(pid, _)| pid)
        .collect()
}

fn descendant(tree: &[(u32, u32, String)], mut pid: u32, parent: u32) -> bool {
    for _ in 0..8 {
        let Some((_, next, _)) = tree.iter().find(|(p, _, _)| *p == pid) else {
            return false;
        };
        if *next == parent {
            return true;
        }
        pid = *next;
    }
    false
}

struct Owned {
    pid: u32,
    handle: os::Handle,
}
impl Owned {
    fn capture(store: Store) -> Option<Self> {
        let exe = store.executable()?.canonicalize().ok()?;
        let name = exe.file_name()?.to_str()?;
        let deadline = Instant::now() + Duration::from_secs(18);
        // Never infer ownership just from a name or an elapsed timeout.
        loop {
            let tree = os::process_tree();
            for (pid, _, image) in &tree {
                if name.eq_ignore_ascii_case(image) && descendant(&tree, *pid, std::process::id()) {
                    let handle = os::watch_process(*pid)?;
                    if os::process_image(&handle)?.canonicalize().ok()? == exe {
                        return Some(Self { pid: *pid, handle });
                    }
                }
            }
            if Instant::now() >= deadline {
                return None;
            }
            thread::sleep(Duration::from_millis(350));
        }
    }
    fn alive(&self) -> bool {
        unsafe { WaitForSingleObject(self.handle.0, 0) == 258 }
    }
    fn writes(&self) -> Option<u64> {
        let mut io = IO_COUNTERS::default();
        (unsafe { GetProcessIoCounters(self.handle.0, &mut io) } != 0)
            .then_some(io.WriteTransferCount)
    }
    fn busy(&self, store: Store, games: &[Game]) -> bool {
        let processes = os::process_list();
        if processes.is_empty() {
            return true;
        }
        let clients: Vec<u32> = processes
            .iter()
            .filter(|(_, name)| {
                executables(store)
                    .iter()
                    .any(|e| e.eq_ignore_ascii_case(name))
            })
            .map(|(p, _)| *p)
            .collect();
        let foreground = os::window_pid(unsafe { GetForegroundWindow() });
        if foreground.is_some_and(|p| clients.contains(&p)) {
            return true;
        }
        if store == Store::Steam && os::steam_path().is_none_or(|root| steam::busy(&root)) {
            return true;
        }
        let targets: Vec<_> = games
            .iter()
            .filter(|g| g.source.store == Some(store))
            .filter_map(GameProcess::for_game)
            .collect();
        if !targets.is_empty()
            && processes.iter().any(|(pid, _)| {
                os::process_path(*pid)
                    .is_some_and(|p| targets.iter().any(|target| target.accepts_path(&p)))
            })
        {
            return true;
        }
        ui::inspect(store, &clients, false, false).is_none_or(|view| view.busy)
    }
    fn close(&self, store: Store) -> bool {
        if !self.alive() {
            return true;
        }
        if store == Store::Steam {
            if let Some(path) = os::steam_path().map(|r| r.join("steam.exe"))
                && os::process_image(&self.handle)
                    .and_then(|p| p.canonicalize().ok())
                    .is_some_and(|p| Some(p) == path.canonicalize().ok())
            {
                let _ = Command::new(path)
                    .arg("-shutdown")
                    .creation_flags(0x08000000)
                    .spawn();
            }
        } else if !ui::tray_exit(store, self.pid) && self.alive() {
            let tree = os::process_tree();
            let main = |p| {
                p == self.pid
                    || (store == Store::Riot
                        && descendant(&tree, p, self.pid)
                        && tree.iter().any(|(id, _, name)| {
                            *id == p && name.eq_ignore_ascii_case("RiotClientUx.exe")
                        }))
            };
            if let Some(hwnd) = os::find_game_window(main)
                && os::window_pid(hwnd).is_some_and(main)
                && self.alive()
            {
                unsafe {
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                }
            }
        }
        unsafe { WaitForSingleObject(self.handle.0, 3500) == 0 }
    }
}

enum Request {
    Hold,
    Release(Duration, Vec<Game>),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Closed,
    Busy,
    Tray,
    Unverified,
}

struct Lease {
    tx: Sender<Request>,
    rx: Receiver<Outcome>,
    held: bool,
}
#[derive(Default)]
pub struct Manager {
    leases: HashMap<Store, Lease>,
}

impl Manager {
    pub fn acquire(&mut self, store: Store) -> bool {
        if let Some(lease) = self.leases.get_mut(&store)
            && lease.tx.send(Request::Hold).is_ok()
        {
            lease.held = true;
            return true;
        }
        self.leases.remove(&store);
        let list = os::process_list();
        if list.is_empty()
            || list.iter().any(|(_, name)| {
                executables(store)
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(name))
            })
        {
            return false;
        }
        let (tx, requests) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        thread::spawn(move || {
            if let Some(owner) = Owned::capture(store) {
                manage(store, owner, requests, events)
            } else {
                let _ = events.send(Outcome::Unverified);
            }
        });
        self.leases.insert(store, Lease { tx, rx, held: true });
        true
    }
    pub fn release(&mut self, store: Store, seconds: u64, games: &[Game]) -> bool {
        let Some(lease) = self.leases.get_mut(&store) else {
            return false;
        };
        lease.held = false;
        lease
            .tx
            .send(Request::Release(
                Duration::from_secs(seconds),
                games.to_vec(),
            ))
            .is_ok()
    }
    pub fn abandon(&mut self, store: Store) {
        self.leases.remove(&store);
    }
    pub fn poll(&mut self) -> Vec<(Store, Outcome)> {
        let mut events = vec![];
        self.leases.retain(|s, l| match l.rx.try_recv() {
            Ok(event) => {
                if !l.held {
                    events.push((*s, event))
                }
                event == Outcome::Busy
            }
            Err(mpsc::TryRecvError::Disconnected) => false,
            _ => true,
        });
        events
    }
}

fn manage(store: Store, owner: Owned, rx: Receiver<Request>, events: Sender<Outcome>) {
    let mut next = rx.recv().ok();
    while let Some(cmd) = next.take() {
        match cmd {
            Request::Hold => next = rx.recv().ok(),
            Request::Release(mut wait, games) => {
                let mut notified = false;
                loop {
                    match rx.recv_timeout(wait) {
                        Ok(cmd) => {
                            next = Some(cmd);
                            break;
                        }
                        Err(RecvTimeoutError::Disconnected) => return,
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                    if !owner.alive() {
                        let _ = events.send(Outcome::Closed);
                        return;
                    }
                    let bytes = owner.writes();
                    let busy = owner.busy(store, &games);
                    if !busy {
                        thread::sleep(Duration::from_millis(950));
                    }
                    let writing = bytes
                        .zip(owner.writes())
                        .is_none_or(|(a, b)| b.saturating_sub(a) > 256 * 1024);
                    if !busy && !writing && !owner.busy(store, &games) {
                        match rx.try_recv() {
                            Ok(cmd) => {
                                next = Some(cmd);
                                break;
                            }
                            Err(mpsc::TryRecvError::Disconnected) => return,
                            Err(mpsc::TryRecvError::Empty) => {}
                        }
                        let _ = events.send(if owner.close(store) {
                            Outcome::Closed
                        } else {
                            Outcome::Tray
                        });
                        return;
                    }
                    if !notified {
                        let _ = events.send(Outcome::Busy);
                        notified = true;
                    }
                    wait = Duration::from_secs(25);
                }
            }
        }
    }
}

pub struct Report {
    pub scan: Discovery,
    pub source: &'static str,
}
pub struct Search {
    pub result: Receiver<Report>,
    cancel: Sender<()>,
}

impl Search {
    pub fn cancel(&self) {
        let _ = self.cancel.send(());
    }
    pub fn start(store: Store, saved: Vec<Game>) -> Self {
        let (tx, result) = mpsc::channel();
        let (cancel, stop) = mpsc::channel();
        thread::spawn(move || {
            let existing = !pids(store).is_empty();
            let opened = !existing
                && store.executable().is_some()
                && crate::ShellApartment::open()
                    .and_then(|_com| store.open())
                    .is_ok();
            let mut ea = None;
            if existing || opened {
                let started = Instant::now();
                let mut ready = None;
                while started.elapsed() < Duration::from_secs(18) {
                    if !matches!(
                        stop.recv_timeout(Duration::from_millis(400)),
                        Err(RecvTimeoutError::Timeout)
                    ) {
                        return;
                    }
                    let ids = pids(store);
                    if !ids.is_empty()
                        && (existing || os::find_game_window(|p| ids.contains(&p)).is_some())
                    {
                        let age = ready.get_or_insert_with(Instant::now).elapsed();
                        if age >= Duration::from_secs(if existing { 0 } else { 5 }) {
                            break;
                        }
                    }
                }
                if store == Store::Ea {
                    let ids = pids(store);
                    if opened {
                        ui::inspect(store, &ids, true, true);
                        if !matches!(
                            stop.recv_timeout(Duration::from_secs(3)),
                            Err(RecvTimeoutError::Timeout)
                        ) {
                            return;
                        }
                    }
                    ea = ui::inspect(store, &ids, false, true)
                        .filter(|v| v.library)
                        .map(|v| v.games);
                }
            }
            let mut scan = stores::discover_store(store, &saved);
            if let Some(games) = ea {
                scan.collections.push((Store::Ea, games));
            }
            let source = match store {
                Store::Steam => "Caché local",
                Store::Gog => "Colección local",
                Store::Epic => "Cuenta local",
                Store::Ea => "Biblioteca visible",
                Store::Riot => "Catálogo compatible",
            };
            let source = if !opened && !existing {
                "Solo datos locales"
            } else if store != Store::Riot
                && scan.collections.iter().all(|(_, games)| games.is_empty())
            {
                "Sin lista de cuenta"
            } else {
                source
            };
            let _ = tx.send(Report { scan, source });
        });
        Self { result, cancel }
    }
}

pub(crate) fn title_key(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reusing_a_client_cancels_its_pending_close_and_preserves_other_clients() {
        let mut manager = Manager::default();
        let make = || {
            let (tx, requests) = mpsc::channel();
            let (events, rx) = mpsc::channel();
            (Lease { tx, rx, held: true }, requests, events)
        };
        let (a, ra, ea) = make();
        let (b, rb, _eb) = make();
        manager.leases.insert(Store::Epic, a);
        manager.leases.insert(Store::Steam, b);
        assert!(manager.release(Store::Epic, 20, &[]));
        assert!(manager.acquire(Store::Steam));
        assert!(matches!(ra.try_recv(), Ok(Request::Release(_, _))));
        assert!(matches!(rb.try_recv(), Ok(Request::Hold)));
        ea.send(Outcome::Busy).unwrap();
        assert_eq!(manager.poll(), vec![(Store::Epic, Outcome::Busy)]);
        assert!(manager.acquire(Store::Epic));
        assert!(matches!(ra.try_recv(), Ok(Request::Hold)));
        assert!(!manager.release(Store::Riot, 1, &[]));
        manager.abandon(Store::Epic);
        assert!(matches!(
            ra.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
        assert!(rb.try_recv().is_err());
    }
    #[test]
    fn same_name_does_not_grant_ownership() {
        let tree = vec![
            (20, 1, "steam.exe".into()),
            (30, 2, "steam.exe".into()),
            (31, 30, "steam.exe".into()),
        ];
        assert!(!descendant(&tree, 20, 2));
        assert!(descendant(&tree, 31, 2));
    }
}
