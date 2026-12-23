use crate::{
    covers::Crop,
    playtime::Snapshot,
    stores::{GameSource, Store},
};
use std::{
    collections::{HashMap, HashSet},
    ffi::{CStr, CString, c_char, c_int, c_void},
    path::Path,
    ptr,
    time::{SystemTime, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, String>;

#[link(name = "winsqlite3")]
unsafe extern "C" {
    fn sqlite3_open_v2(
        path: *const c_char,
        db: *mut *mut c_void,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_close(db: *mut c_void) -> c_int;
    fn sqlite3_busy_timeout(db: *mut c_void, millis: c_int) -> c_int;
    fn sqlite3_errmsg(db: *mut c_void) -> *const c_char;
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        len: c_int,
        stmt: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_bind_text(
        stmt: *mut c_void,
        index: c_int,
        value: *const c_char,
        len: c_int,
        destroy: Option<extern "C" fn(*mut c_void)>,
    ) -> c_int;
    fn sqlite3_column_count(stmt: *mut c_void) -> c_int;
    fn sqlite3_column_text(stmt: *mut c_void, index: c_int) -> *const c_char;
    fn sqlite3_step(stmt: *mut c_void) -> c_int;
    fn sqlite3_finalize(stmt: *mut c_void) -> c_int;
    fn sqlite3_last_insert_rowid(db: *mut c_void) -> i64;
}

pub struct Db(*mut c_void);
struct Statement(*mut c_void);

impl Drop for Db {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { sqlite3_close(self.0) };
        }
    }
}

impl Drop for Statement {
    fn drop(&mut self) {
        unsafe { sqlite3_finalize(self.0) };
    }
}

#[derive(Clone, Debug, Default)]
pub struct Game {
    pub id: i64,
    pub source: GameSource,
    pub name: String,
    pub launch: String,
    pub folder: String,
    pub args: String,
    pub cover: String,
    pub crop: Crop,
    pub auto_cover: String,
    pub background: String,
    pub auto_background: String,
    pub process: String,
    pub fullscreen_f11: bool,
    pub note: String,
    pub favorite: bool,
    pub hidden: bool,
    pub time_source: Option<Store>,
    pub seconds: u64,
    pub sessions: u64,
}

#[derive(Clone, Copy, Default)]
pub struct PlaytimeDetail {
    pub last_session: u64,
    pub week: [u64; 7],
}

impl Game {
    pub fn cover_path(&self) -> &str {
        if self.cover.is_empty() {
            &self.auto_cover
        } else {
            &self.cover
        }
    }

    pub fn background_path(&self) -> &str {
        if self.background.is_empty() {
            &self.auto_background
        } else {
            &self.background
        }
    }
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        let path = CString::new(path.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
        let mut handle = ptr::null_mut();
        let code = unsafe { sqlite3_open_v2(path.as_ptr(), &mut handle, 6, ptr::null()) };
        let db = Self(handle);
        if code != 0 {
            return Err(db.error());
        }
        unsafe { sqlite3_busy_timeout(db.0, 1500) };
        for sql in [
            "PRAGMA foreign_keys=ON",
            "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
            "CREATE TABLE IF NOT EXISTS games (
                id INTEGER PRIMARY KEY, steam TEXT UNIQUE, name TEXT NOT NULL,
                launch TEXT NOT NULL, folder TEXT NOT NULL, args TEXT NOT NULL,
                cover TEXT NOT NULL, auto_cover TEXT NOT NULL, background TEXT NOT NULL DEFAULT '',
                auto_background TEXT NOT NULL DEFAULT '', process TEXT NOT NULL,
                note TEXT NOT NULL, favorite INTEGER NOT NULL DEFAULT 0)",
            "CREATE TABLE IF NOT EXISTS sessions (
                id INTEGER PRIMARY KEY, game INTEGER NOT NULL REFERENCES games(id),
                started INTEGER NOT NULL, seconds INTEGER NOT NULL DEFAULT 0)",
            "CREATE INDEX IF NOT EXISTS sessions_game ON sessions(game)",
            "CREATE INDEX IF NOT EXISTS sessions_game_started ON sessions(game,started DESC,id DESC)",
            "CREATE TABLE IF NOT EXISTS playtime_accounts (
                store TEXT PRIMARY KEY, profile TEXT NOT NULL)",
            "CREATE TABLE IF NOT EXISTS playtime_history (
                id INTEGER PRIMARY KEY, store TEXT NOT NULL, profile TEXT NOT NULL,
                source TEXT NOT NULL, seconds INTEGER NOT NULL CHECK(seconds>=0),
                observed_at INTEGER NOT NULL DEFAULT (CAST(strftime('%s','now') AS INTEGER)))",
            "CREATE INDEX IF NOT EXISTS playtime_latest ON playtime_history(source,profile,id)",
            "CREATE TABLE IF NOT EXISTS cover_crops (
                game INTEGER PRIMARY KEY REFERENCES games(id) ON DELETE CASCADE,
                zoom INTEGER NOT NULL, x INTEGER NOT NULL, y INTEGER NOT NULL)",
            "CREATE TABLE IF NOT EXISTS merged_sources (
                source TEXT PRIMARY KEY, game INTEGER NOT NULL REFERENCES games(id) ON DELETE CASCADE)",
            "CREATE TABLE IF NOT EXISTS hidden_games (
                game INTEGER PRIMARY KEY REFERENCES games(id) ON DELETE CASCADE)",
            "CREATE TABLE IF NOT EXISTS store_collection (
                source TEXT PRIMARY KEY, name TEXT NOT NULL)",
            "CREATE TABLE IF NOT EXISTS store_collection_art (
                source TEXT PRIMARY KEY REFERENCES store_collection(source) ON DELETE CASCADE,
                url TEXT NOT NULL)",
        ] {
            db.run(sql, &[])?;
        }
        let columns: Vec<String> = db
            .run("PRAGMA table_info(games)", &[])?
            .into_iter()
            .filter_map(|row| row.get(1).cloned())
            .collect();
        for column in ["background", "auto_background"] {
            if !columns.iter().any(|existing| existing == column) {
                db.run(
                    &format!("ALTER TABLE games ADD COLUMN {column} TEXT NOT NULL DEFAULT ''"),
                    &[],
                )?;
            }
        }
        db.migrate_sources()?;
        Ok(db)
    }

    fn migrate_sources(&self) -> Result<()> {
        let version = || -> Result<u32> {
            self.run("PRAGMA user_version", &[])?
                .first()
                .and_then(|row| row.first()?.parse().ok())
                .ok_or_else(|| "No se pudo leer la versión de la biblioteca.".into())
        };
        if version()? == 1 {
            return Ok(());
        }
        self.transaction(|| {
            match version()? {
                1 => return Ok(()),
                0 => {},
                _ => return Err("La biblioteca usa una versión más reciente de Playbox.".into()),
            }
            for (table,legacy) in [
                ("games","steam"), ("merged_sources","source"),
                ("store_collection","source"), ("playtime_history","source"),
            ] {
                self.run(&format!("ALTER TABLE {table} ADD COLUMN store_key TEXT NOT NULL DEFAULT ''"),&[])?;
                self.run(&format!("ALTER TABLE {table} ADD COLUMN product_id TEXT NOT NULL DEFAULT ''"),&[])?;
                let choices=Store::ALL.into_iter().filter(|s|*s!=Store::Steam)
                    .map(|store|format!("WHEN '{0}:' THEN '{0}'",store.key())).collect::<Vec<_>>().join(" ");
                self.run(&format!(
                    "UPDATE {table} SET store_key=CASE
                     WHEN {legacy}<>'' AND {legacy} NOT GLOB '*[^0-9]*' THEN 'steam'
                     ELSE CASE substr({legacy},1,instr({legacy},':')) {choices} ELSE '' END END"
                ),&[])?;
                self.run(&format!(
                    "UPDATE {table} SET product_id=CASE WHEN store_key IN ('','steam')
                     THEN COALESCE({legacy},'') ELSE substr({legacy},instr({legacy},':')+1) END"
                ),&[])?;
            }
            for sql in [
                "CREATE UNIQUE INDEX games_store_product ON games(store_key,product_id) WHERE store_key<>''",
                "CREATE INDEX merged_store_product ON merged_sources(store_key,product_id)",
                "CREATE INDEX collection_store_product ON store_collection(store_key,product_id)",
                "CREATE INDEX playtime_store_product ON playtime_history(store_key,product_id,profile,id)",
                "PRAGMA user_version=1",
            ] {self.run(sql,&[])?;}
            Ok(())
        })
    }

    pub fn read_external(path: &Path, sql: &str) -> Result<Vec<Vec<String>>> {
        Self::read_external_with(path, sql, &[])
    }

    pub fn read_external_with(path: &Path, sql: &str, args: &[&str]) -> Result<Vec<Vec<String>>> {
        let query = |path: &str, flags| {
            let path = CString::new(path).map_err(|error| error.to_string())?;
            let mut handle = ptr::null_mut();
            let code = unsafe { sqlite3_open_v2(path.as_ptr(), &mut handle, flags, ptr::null()) };
            let db = Self(handle);
            if code != 0 {
                return Err(db.error());
            }
            unsafe { sqlite3_busy_timeout(db.0, 250) };
            db.run(sql, args)
        };
        let name = path.to_string_lossy();
        let result = query(&name, 1);
        if result.is_ok() || !path.is_file() {
            return result;
        }
        // An immutable read can recover a clean snapshot when the WAL sidecar cannot be opened.
        let mut wal = path.as_os_str().to_owned();
        wal.push("-wal");
        let wal = Path::new(&wal);
        let clean = || fs_len(wal).is_some_and(|size| size == 0);
        if !clean() {
            return result;
        }
        let mut uri = String::from("file:/");
        for byte in name.replace('\\', "/").bytes() {
            if byte.is_ascii_alphanumeric() || b":/.-_".contains(&byte) {
                uri.push(char::from(byte));
            } else {
                use std::fmt::Write;
                let _ = write!(uri, "%{byte:02X}");
            }
        }
        uri.push_str("?immutable=1");
        let snapshot = query(&uri, 1 | 0x40);
        if clean() { snapshot } else { result }
    }

    fn error(&self) -> String {
        if self.0.is_null() {
            return "No se pudo abrir la base de datos.".into();
        }
        unsafe { CStr::from_ptr(sqlite3_errmsg(self.0)) }
            .to_string_lossy()
            .into_owned()
    }

    fn run(&self, sql: &str, args: &[&str]) -> Result<Vec<Vec<String>>> {
        let sql = CString::new(sql).map_err(|e| e.to_string())?;
        let args: Vec<CString> = args
            .iter()
            .map(|s| CString::new(*s))
            .collect::<std::result::Result<_, _>>()
            .map_err(|e| e.to_string())?;
        let mut stmt = ptr::null_mut();
        let code =
            unsafe { sqlite3_prepare_v2(self.0, sql.as_ptr(), -1, &mut stmt, ptr::null_mut()) };
        if code != 0 {
            return Err(self.error());
        }
        let stmt = Statement(stmt);
        // Bound strings outlive the statement, so SQLite can borrow them.
        for (index, value) in args.iter().enumerate() {
            let code =
                unsafe { sqlite3_bind_text(stmt.0, index as c_int + 1, value.as_ptr(), -1, None) };
            if code != 0 {
                return Err(self.error());
            }
        }
        let mut rows = Vec::new();
        loop {
            match unsafe { sqlite3_step(stmt.0) } {
                100 => {
                    let columns = unsafe { sqlite3_column_count(stmt.0) };
                    rows.push(
                        (0..columns)
                            .map(|i| {
                                let value = unsafe { sqlite3_column_text(stmt.0, i) };
                                if value.is_null() {
                                    String::new()
                                } else {
                                    unsafe { CStr::from_ptr(value) }
                                        .to_string_lossy()
                                        .into_owned()
                                }
                            })
                            .collect(),
                    );
                }
                101 => return Ok(rows),
                _ => return Err(self.error()),
            }
        }
    }

    pub fn setting(&self, key: &str) -> String {
        self.run("SELECT value FROM settings WHERE key=?1", &[key])
            .ok()
            .and_then(|mut rows| rows.pop()?.pop())
            .unwrap_or_default()
    }

    pub fn set(&self, key: &str, value: &str) -> Result<()> {
        self.run(
            "INSERT OR REPLACE INTO settings VALUES(?1,?2)",
            &[key, value],
        )?;
        Ok(())
    }

    // These are snapshots, never sessions. A corrected total may legitimately
    // decrease. Preserve the previous observation and prefer the newest one.
    pub fn save_playtime(&self, snapshots: &[Snapshot]) -> Result<()> {
        if snapshots.is_empty() {
            return Ok(());
        }
        let known: HashSet<_> = self
            .run(
                "SELECT store_key,product_id FROM games UNION SELECT store_key,product_id FROM merged_sources
                UNION SELECT store_key,product_id FROM store_collection",
                &[],
            )?
            .into_iter()
            .map(|row| GameSource::from_parts(&row[0],row[1].clone()))
            .collect();
        self.transaction(|| {
            for snapshot in snapshots {
                let store = snapshot.store.name();
                self.run(
                    "INSERT INTO playtime_accounts(store,profile) VALUES(?1,?2)
                    ON CONFLICT(store) DO UPDATE SET profile=excluded.profile
                    WHERE profile<>excluded.profile",
                    &[store, &snapshot.profile],
                )?;
                for (source, seconds) in &snapshot.seconds {
                    if !known.contains(source)
                        || source.store != Some(snapshot.store)
                        || *seconds > i64::MAX as u64
                    {
                        continue;
                    }
                    self.run(
                        "INSERT INTO playtime_history(store,profile,source,seconds,store_key,product_id)
                        SELECT ?1,?2,?3,CAST(?4 AS INTEGER),?5,?6
                        WHERE (SELECT seconds FROM playtime_history WHERE store_key=?5 AND product_id=?6 AND profile=?2
                            ORDER BY id DESC LIMIT 1) IS NOT CAST(?4 AS INTEGER)",
                        &[store, &snapshot.profile, &source.legacy_key(), &seconds.to_string(),source.store_key(),&source.product_id],
                    )?;
                }
            }
            Ok(())
        })
    }

    fn client_totals(&self) -> Result<HashMap<i64, (Store, u64)>> {
        // A merged entry uses the retained store, then an available alias.
        // Never add two stores together for the same card.
        let mut totals = HashMap::new();
        for r in self.run(
            "WITH sources(game,store_key,product_id,priority) AS (
                SELECT id,store_key,product_id,0 FROM games UNION ALL SELECT game,store_key,product_id,1 FROM merged_sources)
            SELECT s.game,t.store_key,t.seconds FROM sources s
            JOIN playtime_history t ON t.store_key=s.store_key AND t.product_id=s.product_id
            JOIN playtime_accounts a ON a.store=t.store AND a.profile=t.profile
            WHERE s.store_key<>'' AND t.id=(SELECT MAX(p.id) FROM playtime_history p
                WHERE p.store_key=t.store_key AND p.product_id=t.product_id AND p.profile=t.profile)
            ORDER BY s.priority,t.id DESC",
            &[],
        )? {
            if let (Ok(id), Some(store), Ok(seconds)) =
                (r[0].parse(), Store::from_key(&r[1]), r[2].parse())
            {
                totals.entry(id).or_insert((store, seconds));
            }
        }
        Ok(totals)
    }

    pub fn playtime_detail(&self, game: i64) -> Result<PlaytimeDetail> {
        let game = game.to_string();
        let last_session = self
            .run(
                "SELECT seconds FROM sessions WHERE game=?1 AND seconds>0
             ORDER BY started DESC,id DESC LIMIT 1",
                &[&game],
            )?
            .first()
            .and_then(|r| r[0].parse().ok())
            .unwrap_or_default();
        let mut detail = PlaytimeDetail {
            last_session,
            ..PlaytimeDetail::default()
        };
        let Some(bounds) = crate::playtime::week_bounds() else {
            return Ok(detail);
        };
        let sql="SELECT started,seconds FROM sessions
            WHERE game=?1 AND seconds>0 AND started < CAST(?3 AS INTEGER) AND started+seconds > CAST(?2 AS INTEGER)";
        for r in self.run(
            sql,
            &[&game, &bounds[0].to_string(), &bounds[7].to_string()],
        )? {
            if let (Ok(start), Ok(seconds)) = (r[0].parse::<u64>(), r[1].parse()) {
                let end = start.saturating_add(seconds);
                for (day, range) in detail.week.iter_mut().zip(bounds.windows(2)) {
                    *day += end.min(range[1]).saturating_sub(start.max(range[0]));
                }
            }
        }
        Ok(detail)
    }

    pub fn update_playtime_summaries(&self, games: &mut [Game]) -> Result<()> {
        let totals = self.client_totals()?;
        let sessions: HashMap<i64, (u64, u64)> = self
            .run(
                "SELECT game,SUM(seconds),COUNT(*) FROM sessions GROUP BY game",
                &[],
            )?
            .into_iter()
            .filter_map(|r| Some((r[0].parse().ok()?, (r[1].parse().ok()?, r[2].parse().ok()?))))
            .collect();
        for game in games {
            let (seconds, count) = sessions.get(&game.id).copied().unwrap_or_default();
            let official = totals.get(&game.id);
            game.seconds = official.map_or(seconds, |t| t.1);
            game.time_source = official.map(|t| t.0);
            game.sessions = count;
        }
        Ok(())
    }

    pub fn games(&self) -> Result<Vec<Game>> {
        let mut games = self.game_metadata()?;
        self.update_playtime_summaries(&mut games)?;
        Ok(games)
    }

    fn game_metadata(&self) -> Result<Vec<Game>> {
        Ok(self
            .run(
                "SELECT id,product_id,name,launch,folder,args,cover,auto_cover,process,note,favorite,
                COALESCE(c.zoom,100),COALESCE(c.x,0),COALESCE(c.y,0),
                EXISTS(SELECT 1 FROM hidden_games h WHERE h.game=g.id),background,auto_background,
                EXISTS(SELECT 1 FROM settings p WHERE p.key='fullscreen_f11:' || g.id
                    AND g.process <> '' AND p.value=g.process COLLATE NOCASE),g.store_key
            FROM games g LEFT JOIN cover_crops c ON g.id=c.game ORDER BY name COLLATE NOCASE,id",
                &[],
            )?
            .into_iter()
            .map(|r| {
                let id = r[0].parse().unwrap_or_default();
                Game {
                    id,
                    source: GameSource::from_parts(&r[18],r[1].clone()),
                    name: r[2].clone(),
                    launch: r[3].clone(),
                    folder: r[4].clone(),
                    args: r[5].clone(),
                    cover: r[6].clone(),
                    auto_cover: r[7].clone(),
                    process: r[8].clone(),
                    fullscreen_f11: r[17] == "1",
                    note: r[9].clone(),
                    favorite: r[10] == "1",
                    hidden: r[14] == "1",
                    background: r[15].clone(),
                    auto_background: r[16].clone(),
                    crop: Crop {
                        zoom: r[11].parse().unwrap_or(100),
                        x: r[12].parse().unwrap_or_default(),
                        y: r[13].parse().unwrap_or_default(),
                    },
                    ..Game::default()
                }
            })
            .collect())
    }

    pub fn save(&self, g: &Game) -> Result<i64> {
        self.transaction(|| {
            let id = self.save_row(g)?;
            self.save_crop(id, g.crop)?;
            Ok(id)
        })
    }

    fn transaction<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
        self.run("BEGIN IMMEDIATE", &[])?;
        let outcome = action().and_then(|value| {
            self.run("COMMIT", &[])?;
            Ok(value)
        });
        if outcome.is_err() {
            let _ = self.run("ROLLBACK", &[]);
        }
        outcome
    }

    fn save_crop(&self, id: i64, crop: Crop) -> Result<()> {
        if crop == Crop::default() {
            self.run("DELETE FROM cover_crops WHERE game=?1", &[&id.to_string()])?;
        } else {
            self.run(
                "INSERT OR REPLACE INTO cover_crops VALUES (?1,?2,?3,?4)",
                &[
                    &id.to_string(),
                    &crop.zoom.to_string(),
                    &crop.x.to_string(),
                    &crop.y.to_string(),
                ],
            )?;
        }
        Ok(())
    }

    pub fn merge(&self, keep: i64, remove: i64, cover_from: i64) -> Result<()> {
        if keep == remove || (cover_from != keep && cover_from != remove) {
            return Err("Selecciona dos entradas distintas.".into());
        }
        self.transaction(|| {
            let games = self.game_metadata()?;
            let (mut primary, secondary) = match (
                games.iter().find(|game| game.id == keep),
                games.iter().find(|game| game.id == remove),
            ) {
                (Some(primary), Some(secondary)) => (primary.clone(), secondary),
                _ => return Err("Una de las entradas ya no existe.".into()),
            };
            if cover_from == remove {
                primary.cover = secondary.cover_path().into();
                primary.crop = secondary.crop;
            }
            self.save_row(&primary)?;
            self.save_crop(keep, primary.crop)?;
            let keep = keep.to_string();
            let remove = remove.to_string();
            if secondary.favorite {
                self.run("UPDATE games SET favorite=1 WHERE id=?1", &[&keep])?;
            }
            self.run(
                "UPDATE sessions SET game=?1 WHERE game=?2",
                &[&keep, &remove],
            )?;
            self.run(
                "UPDATE merged_sources SET game=?1 WHERE game=?2",
                &[&keep, &remove],
            )?;
            if !secondary.source.is_local() {
                self.run(
                    "INSERT OR REPLACE INTO merged_sources(source,game,store_key,product_id) VALUES (?1,?2,?3,?4)",
                    &[&secondary.source.legacy_key(), &keep, secondary.source.store_key(), &secondary.source.product_id],
                )?;
            }
            self.run("DELETE FROM games WHERE id=?1", &[&remove])?;
            Ok(())
        })
    }

    fn save_row(&self, g: &Game) -> Result<i64> {
        let fields = [
            &*g.name,
            &*g.launch,
            &*g.folder,
            &*g.args,
            &*g.cover,
            &*g.process,
            &*g.note,
        ];
        if g.id == 0 {
            self.run(
                "INSERT INTO games(name,launch,folder,args,cover,process,note,auto_cover,background,auto_background)
                VALUES(?1,?2,?3,?4,?5,?6,?7,'',?8,'')",
                &[&fields[..], &[&g.background]].concat(),
            )?;
            return Ok(unsafe { sqlite3_last_insert_rowid(self.0) });
        }
        self.run(
            "UPDATE games SET name=?1,launch=?2,folder=?3,args=?4,cover=?5,process=?6,note=?7,background=?8
            WHERE id=?9",
            &[&fields[..], &[&g.background, &g.id.to_string()]].concat(),
        )?;
        Ok(g.id)
    }

    pub fn import(&self, games: &[Game]) -> Result<()> {
        self.transaction(|| {
            for g in games {
                self.import_one(g)?;
            }
            Ok(())
        })
    }

    fn import_one(&self, g: &Game) -> Result<()> {
        self.run("INSERT INTO games(steam,name,launch,folder,args,cover,auto_cover,process,note,auto_background,store_key,product_id)
                    SELECT ?1,?2,?3,?4,?7,'',?5,?6,'',?8,?9,?10 WHERE NOT EXISTS
                        (SELECT 1 FROM merged_sources WHERE store_key=?9 AND product_id=?10)
                    ON CONFLICT(steam) DO UPDATE SET folder=excluded.folder,auto_cover=excluded.auto_cover,auto_background=excluded.auto_background",
                    &[&g.source.legacy_key(), &g.name, &g.launch, &g.folder, &g.auto_cover, &g.process, &g.args, &g.auto_background,g.source.store_key(),&g.source.product_id])?;
        Ok(())
    }

    pub fn record_install(&self, game: &Game, previous: Option<&Game>) -> Result<()> {
        self.transaction(|| {
            self.import_one(game)?;
            if let Some(old) = previous {
                // Repair paths into the previous installation. Keep external launchers,
                // custom arguments, artwork, settings and the session history intact.
                let stale = |s: &str| {
                    let path = Path::new(s);
                    s.is_empty()
                        || (path.is_absolute()
                            && !old.folder.is_empty()
                            && path.starts_with(&old.folder)
                            && !path.is_file())
                };
                if stale(&old.launch) && !game.launch.is_empty() {
                    self.run(
                        "UPDATE games SET launch=?1 WHERE store_key=?2 AND product_id=?3",
                        &[
                            &game.launch,
                            game.source.store_key(),
                            &game.source.product_id,
                        ],
                    )?;
                }
                if stale(&old.process) && !game.process.is_empty() {
                    self.run(
                        "UPDATE games SET process=?1 WHERE store_key=?2 AND product_id=?3",
                        &[
                            &game.process,
                            game.source.store_key(),
                            &game.source.product_id,
                        ],
                    )?;
                }
            }
            Ok(())
        })
    }

    pub fn merged_source_keys(&self) -> Result<Vec<GameSource>> {
        Ok(self
            .run("SELECT store_key,product_id FROM merged_sources", &[])?
            .into_iter()
            .map(|row| GameSource::from_parts(&row[0], row[1].clone()))
            .collect())
    }

    pub fn save_collection(&self, games: &[Game], replace: Option<Store>) -> Result<()> {
        self.transaction(|| {
            if let Some(store)=replace {
                self.run("DELETE FROM store_collection WHERE store_key=?1", &[store.key()])?;
            }
            for game in games {
                self.run(
                    "INSERT INTO store_collection(source,name,store_key,product_id) VALUES (?1,?2,?3,?4) ON CONFLICT(source) DO UPDATE SET name=excluded.name",
                    &[&game.source.legacy_key(), &game.name, game.source.store_key(),&game.source.product_id],
                )?;
                if !game.auto_cover.is_empty() {
                    self.run(
                        "INSERT INTO store_collection_art VALUES (?1,?2) ON CONFLICT(source) DO UPDATE SET url=excluded.url",
                        &[&game.source.legacy_key(), &game.auto_cover],
                    )?;
                }
            }
            Ok(())
        })
    }

    pub fn store_collection(&self) -> Result<Vec<Game>> {
        Ok(self
            .run(
                "SELECT c.product_id,c.name,COALESCE(a.url,''),c.store_key FROM store_collection c
                 LEFT JOIN store_collection_art a ON a.source=c.source ORDER BY c.name COLLATE NOCASE",
                &[],
            )?
            .into_iter()
            .map(|row| Game {
                source: GameSource::from_parts(&row[3],row[0].clone()),
                name: row[1].clone(),
                auto_cover: row[2].clone(),
                ..Game::default()
            })
            .collect())
    }

    pub fn favorite(&self, id: i64) -> Result<()> {
        self.run(
            "UPDATE games SET favorite=1-favorite WHERE id=?1",
            &[&id.to_string()],
        )?;
        Ok(())
    }

    pub fn set_hidden(&self, id: i64, hidden: bool) -> Result<()> {
        let sql = if hidden {
            "INSERT OR IGNORE INTO hidden_games(game) VALUES (?1)"
        } else {
            "DELETE FROM hidden_games WHERE game=?1"
        };
        self.run(sql, &[&id.to_string()])?;
        Ok(())
    }

    pub fn begin(&self, game: i64) -> Result<i64> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        self.run(
            "INSERT INTO sessions(game,started) VALUES(?1,?2)",
            &[&game.to_string(), &now.to_string()],
        )?;
        Ok(unsafe { sqlite3_last_insert_rowid(self.0) })
    }

    pub fn checkpoint(&self, session: i64, seconds: u64) -> Result<()> {
        self.run(
            "UPDATE sessions SET seconds=MAX(seconds,CAST(?2 AS INTEGER)) WHERE id=?1",
            &[&session.to_string(), &seconds.to_string()],
        )?;
        Ok(())
    }
}

fn fs_len(path: &Path) -> Option<u64> {
    match std::fs::metadata(path) {
        Ok(metadata) => Some(metadata.len()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(0),
        Err(_) => None,
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_product_id_can_exist_in_two_stores_with_independent_statistics() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let steam = GameSource::new(Store::Steam, "42");
        let gog = GameSource::new(Store::Gog, "42");
        db.import(&[
            Game {
                source: steam.clone(),
                name: "Steam".into(),
                ..Game::default()
            },
            Game {
                source: gog.clone(),
                name: "GOG".into(),
                ..Game::default()
            },
        ])
        .unwrap();
        db.save_playtime(&[
            Snapshot {
                store: Store::Steam,
                profile: "account".into(),
                seconds: HashMap::from([(steam.clone(), 60)]),
            },
            Snapshot {
                store: Store::Gog,
                profile: "account".into(),
                seconds: HashMap::from([(gog.clone(), 120)]),
            },
        ])
        .unwrap();
        let games = db.games().unwrap();
        assert_eq!(games.len(), 2);
        assert_eq!(
            games.iter().find(|g| g.source == steam).unwrap().seconds,
            60
        );
        assert_eq!(games.iter().find(|g| g.source == gog).unwrap().seconds, 120);
    }

    #[test]
    fn playtime_uses_latest_counter_without_adding_sessions_or_repeated_snapshots() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.import(&[Game {
            name: "Demo".into(),
            source: "42".into(),
            ..Game::default()
        }])
        .unwrap();
        let id = db.games().unwrap()[0].id;
        db.checkpoint(db.begin(id).unwrap(), 751).unwrap();
        let save = |profile: &str, value| {
            db.save_playtime(&[Snapshot {
                store: Store::Steam,
                profile: profile.into(),
                seconds: HashMap::from([("42".into(), value)]),
            }])
            .unwrap();
        };
        save("one", 5400);
        save("one", 5400);
        let game = &db.games().unwrap()[0];
        assert_eq!(
            (
                game.seconds,
                db.playtime_detail(id).unwrap().last_session,
                game.sessions
            ),
            (5400, 751, 1)
        );
        assert_eq!(game.time_source, Some(Store::Steam));
        save("one", 4800);
        db.save_playtime(&[]).unwrap();
        assert_eq!(db.games().unwrap()[0].seconds, 4800);
        save("two", 0);
        assert_eq!(db.games().unwrap()[0].seconds, 0);
        save("one", 4800);
        assert_eq!(db.games().unwrap()[0].seconds, 4800);
        assert_eq!(
            db.run("SELECT count(*) FROM playtime_history", &[])
                .unwrap()[0][0],
            "3"
        );
    }

    #[test]
    fn playtime_splits_sessions_at_local_midnight_and_week_boundary() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let id = db
            .save(&Game {
                name: "Local".into(),
                ..Game::default()
            })
            .unwrap();
        let bounds = crate::playtime::week_bounds().unwrap();
        let today = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert!((bounds[6]..bounds[7]).contains(&today));
        for (offset, length) in [(0, 1200), (1, 2400)] {
            db.run(
                "INSERT INTO sessions(game,started,seconds) VALUES(?1,?2,?3)",
                &[
                    &id.to_string(),
                    &(bounds[offset] - 600).to_string(),
                    &length.to_string(),
                ],
            )
            .unwrap();
        }
        let game = &db.games().unwrap()[0];
        let detail = db.playtime_detail(id).unwrap();
        assert_eq!(detail.week, [1200, 1800, 0, 0, 0, 0, 0]);
        assert_eq!(detail.last_session, 2400);
        assert_eq!(game.seconds, 3600);
        assert_eq!(game.time_source, None);
    }

    #[test]
    fn fullscreen_f11_is_scoped_to_one_game_and_its_process() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let mut game = Game {
            name: "Juego".into(),
            process: r"C:\Games\bin\game.exe".into(),
            ..Game::default()
        };
        let id = db.save(&game).unwrap();
        db.save(&game).unwrap();
        db.set(&format!("fullscreen_f11:{id}"), &game.process)
            .unwrap();
        game.id = id;
        game.name = "Otro nombre".into();
        db.save(&game).unwrap();
        let games = db.games().unwrap();
        assert_eq!(games.len(), 2);
        assert!(games.iter().all(|g| g.fullscreen_f11 == (g.id == id)));
        game.process = r"C:\Games\other.exe".into();
        db.save(&game).unwrap();
        assert!(db.games().unwrap().iter().all(|g| !g.fullscreen_f11));
    }

    #[test]
    fn merge_preserves_crop_favorite_and_both_histories_without_reimporting_the_duplicate() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let steam = Game {
            source: "42".into(),
            name: "Juego".into(),
            launch: "steam://rungameid/42".into(),
            ..Game::default()
        };
        let epic = Game {
            source: "epic:juego".into(),
            name: "Juego".into(),
            launch: "com.epicgames.launcher://apps/juego".into(),
            ..Game::default()
        };
        db.import(&[steam.clone(), epic.clone()]).unwrap();
        let games = db.games().unwrap();
        let keep = games
            .iter()
            .find(|game| game.source == steam.source)
            .unwrap()
            .id;
        let mut duplicate = games
            .into_iter()
            .find(|game| game.source == epic.source)
            .unwrap();
        duplicate.cover = "mi carátula.png".into();
        duplicate.crop = Crop {
            zoom: 170,
            x: -20,
            y: 30,
        };
        db.save(&duplicate).unwrap();
        db.favorite(duplicate.id).unwrap();
        db.checkpoint(db.begin(keep).unwrap(), 27).unwrap();
        db.checkpoint(db.begin(duplicate.id).unwrap(), 85).unwrap();
        db.merge(keep, duplicate.id, duplicate.id).unwrap();
        db.import(&[steam, epic]).unwrap();

        let games = db.games().unwrap();
        assert_eq!(games.len(), 1);
        let game = &games[0];
        assert_eq!(game.id, keep);
        assert_eq!(game.cover, duplicate.cover);
        assert_eq!(game.crop, duplicate.crop);
        assert_eq!((game.favorite, game.sessions, game.seconds), (true, 2, 112));
    }
    #[test]
    fn importing_again_preserves_user_edits_and_recorded_time() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let mut steam = Game {
            source: "42".into(),
            name: "Nombre de Steam".into(),
            launch: "steam://rungameid/42".into(),
            folder: "D:/Juegos/Original".into(),
            auto_cover: "automatica.jpg".into(),
            ..Game::default()
        };
        db.import(&[steam.clone()]).unwrap();
        let mut game = db.games().unwrap().remove(0);
        game.name = "Mi juego".into();
        game.cover = "mía.png".into();
        db.save(&game).unwrap();
        db.favorite(game.id).unwrap();
        let session = db.begin(game.id).unwrap();
        db.checkpoint(session, 77).unwrap();
        db.checkpoint(session, 34).unwrap();

        steam.folder = "E:/Juegos/Muevo".into();
        db.import(&[steam]).unwrap();
        let games = db.games().unwrap();
        assert_eq!(games.len(), 1);
        let saved = &games[0];
        assert_eq!(saved.name, "Mi juego");
        assert_eq!(saved.cover_path(), "mía.png");
        assert_eq!(saved.folder, "E:/Juegos/Muevo");
        assert!(saved.favorite);
        assert_eq!((saved.seconds, saved.sessions), (77, 1));
    }
}
