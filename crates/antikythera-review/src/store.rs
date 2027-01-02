//! The store: a directory of game and match records with an SQLite index
//! over what the list shows of them.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use antikythera_core::record::GameRecord;
use antikythera_core::state::GameResult;
use antikythera_match::MatchRecord;
use anyhow::{Context, Result};
use rusqlite::{Connection, Row, params};
use serde::{Deserialize, Serialize};

use crate::{matches, result_text};

/// What a record file holds.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum Record {
    Game(Box<GameRecord>),
    Match(Box<MatchRecord>),
}

impl Record {
    /// A match record is the one with a `match_format`.
    pub fn parse(text: &str) -> serde_json::Result<Record> {
        #[derive(Deserialize)]
        struct Probe {
            match_format: Option<u32>,
        }
        let probe: Probe = serde_json::from_str(text)?;
        Ok(if probe.match_format.is_some() {
            Record::Match(serde_json::from_str(text)?)
        } else {
            Record::Game(serde_json::from_str(text)?)
        })
    }

    fn labels(&self) -> &[(String, String)] {
        match self {
            Record::Game(r) => &r.meta,
            Record::Match(r) => &r.meta,
        }
    }

    fn label(&self, key: &str) -> String {
        self.labels()
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    }

    /// Who played each seat. Most sources name both agents. An
    /// `aky-mcp` record may name the caller's seat and the built-in
    /// opponent instead, and older `aky-bench` records `p1` and `p2`.
    fn agents(&self) -> (String, String) {
        for (a, b) in [("agent_a", "agent_b"), ("p1", "p2")] {
            let (a, b) = (self.label(a), self.label(b));
            if !a.is_empty() || !b.is_empty() {
                return (a, b);
            }
        }
        let caller = "mcp client".to_string();
        match self.label("seat").as_str() {
            "0" => (caller, self.label("opponent")),
            "1" => (self.label("opponent"), caller),
            _ => (String::new(), String::new()),
        }
    }
}

/// One row of the index: a game, or a whole match.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GameMeta {
    pub id: String,
    pub path: String,
    /// `game` or `match`.
    pub kind: String,
    pub deck_a: String,
    pub deck_b: String,
    pub agent_a: String,
    pub agent_b: String,
    pub source: String,
    /// For a match its length and deck rules (`best of 3, constructed`);
    /// for a game its `format` or `puzzle` label, if it has one.
    pub format: String,
    /// `P1`, `P2`, `draw`, or `unfinished`.
    pub result: String,
    /// How a match ended: `won`, `game_cap`, or empty.
    pub ending: String,
    /// Games won by each player and games drawn.
    pub wins: [u32; 2],
    pub draws: u32,
    /// How many games the record holds.
    pub games: usize,
    /// Turns and decisions, of all the games of a match together.
    pub turns: u32,
    pub actions: usize,
    pub seed: u64,
    pub engine_version: String,
    /// Unix seconds when the record file was last written.
    pub imported: u64,
    pub tags: String,
}

impl GameMeta {
    fn of(path: &Path, rec: &Record) -> GameMeta {
        let (agent_a, agent_b) = rec.agents();
        let mut meta = GameMeta {
            id: stem(path),
            path: path.to_string_lossy().into_owned(),
            kind: "game".to_string(),
            deck_a: rec.label("deck_a"),
            deck_b: rec.label("deck_b"),
            agent_a,
            agent_b,
            source: rec.label("source"),
            format: String::new(),
            result: String::new(),
            ending: String::new(),
            wins: [0; 2],
            draws: 0,
            games: 1,
            turns: 0,
            actions: 0,
            seed: 0,
            engine_version: String::new(),
            imported: written(path),
            tags: rec.label("tags"),
        };
        match rec {
            Record::Game(r) => {
                meta.format = match rec.label("puzzle") {
                    p if p.is_empty() => rec.label("format"),
                    p => p,
                };
                meta.result = result_text(r.result);
                match r.result {
                    Some(GameResult::Win { winner }) => meta.wins[winner.index()] = 1,
                    Some(GameResult::Draw) => meta.draws = 1,
                    None => {}
                }
                meta.turns = r.turns;
                meta.actions = r.actions.len();
                meta.seed = r.seed;
                meta.engine_version.clone_from(&r.engine_version);
            }
            Record::Match(r) => {
                meta.kind = "match".to_string();
                meta.format = format!("best of {}, {}", r.best_of, matches::rules_text(r.rules));
                meta.result = result_text(r.result);
                meta.ending = matches::match_ending(r).to_string();
                (meta.wins, meta.draws) = matches::score(&r.games);
                meta.games = r.games.len();
                meta.turns = r.games.iter().map(|g| g.record.turns).sum();
                meta.actions = r.games.iter().map(|g| g.record.actions.len()).sum();
                meta.seed = r.seed;
                meta.engine_version.clone_from(&r.engine_version);
            }
        }
        meta
    }

    fn read(r: &Row<'_>) -> rusqlite::Result<GameMeta> {
        let size = |i| -> rusqlite::Result<usize> {
            Ok(usize::try_from(r.get::<_, i64>(i)?).unwrap_or(0))
        };
        Ok(GameMeta {
            id: r.get(0)?,
            path: r.get(1)?,
            kind: r.get(2)?,
            deck_a: r.get(3)?,
            deck_b: r.get(4)?,
            agent_a: r.get(5)?,
            agent_b: r.get(6)?,
            source: r.get(7)?,
            format: r.get(8)?,
            result: r.get(9)?,
            ending: r.get(10)?,
            wins: [r.get(11)?, r.get(12)?],
            draws: r.get(13)?,
            games: size(14)?,
            turns: r.get(15)?,
            actions: size(16)?,
            seed: r.get::<_, i64>(17)?.cast_unsigned(),
            engine_version: r.get(18)?,
            imported: r.get::<_, i64>(19)?.cast_unsigned(),
            tags: r.get(20)?,
        })
    }

    fn write(&self, db: &Connection) -> Result<()> {
        let int = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
        db.prepare_cached(&format!(
            "INSERT OR REPLACE INTO games ({COLUMNS}) VALUES
             (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18,
              ?19, ?20, ?21)"
        ))?
        .execute(params![
            self.id,
            self.path,
            self.kind,
            self.deck_a,
            self.deck_b,
            self.agent_a,
            self.agent_b,
            self.source,
            self.format,
            self.result,
            self.ending,
            self.wins[0],
            self.wins[1],
            self.draws,
            int(self.games),
            self.turns,
            int(self.actions),
            // Every bit of a large seed is kept; the sign is not one.
            self.seed.cast_signed(),
            self.engine_version,
            self.imported.cast_signed(),
            self.tags
        ])?;
        Ok(())
    }
}

/// The index's columns, in the order [`GameMeta`] reads and writes them.
const COLUMNS: &str = "id, path, kind, deck_a, deck_b, agent_a, agent_b, source, format, result, \
     ending, wins_a, wins_b, draws, games, turns, actions, seed, engine_version, imported, tags";

/// The index's layout, kept in SQLite's `user_version`. An index with
/// another is made again from the records it lists.
const INDEX_VERSION: i64 = 2;

/// A file in the store directory that could not be read as a record.
#[derive(Clone, Debug, Serialize)]
pub struct Unread {
    pub file: String,
    pub why: String,
    #[serde(skip)]
    written: u64,
}

/// The store: records on disk, metadata in `index.sqlite` beside them.
pub struct Store {
    dir: PathBuf,
    db: Mutex<Connection>,
    unread: Mutex<BTreeMap<PathBuf, Unread>>,
}

/// When a file was last written, in Unix seconds.
fn written(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

fn record_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    Ok(files)
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("game")
        .to_string()
}

fn read_meta(path: &Path) -> Result<GameMeta> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let rec = Record::parse(&text).with_context(|| format!("parsing {}", path.display()))?;
    Ok(GameMeta::of(path, &rec))
}

impl Store {
    /// Open (creating) the store in `dir`.
    pub fn open(dir: impl Into<PathBuf>) -> Result<Store> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let db = Connection::open(dir.join("index.sqlite"))?;
        Store::with_index(dir, db)
    }

    /// The records in `dir` with the index held in memory, so that looking
    /// at a directory leaves nothing behind in it.
    pub fn open_in_memory(dir: impl Into<PathBuf>) -> Result<Store> {
        Store::with_index(dir.into(), Connection::open_in_memory()?)
    }

    fn with_index(dir: PathBuf, db: Connection) -> Result<Store> {
        let store = Store {
            dir,
            db: Mutex::new(db),
            unread: Mutex::default(),
        };
        store.prepare()?;
        Ok(store)
    }

    /// Create the index, or bring one of another layout up to date: only
    /// the paths are taken from it, which may be of records imported from
    /// other directories.
    fn prepare(&self) -> Result<()> {
        let paths: Vec<String> = {
            let db = self.db.lock().expect("index");
            let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            if version == INDEX_VERSION {
                return Ok(());
            }
            let old = db
                .prepare("SELECT path FROM games")
                .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
                .unwrap_or_default();
            db.execute_batch(&format!(
                "BEGIN;
                 DROP TABLE IF EXISTS games;
                 CREATE TABLE games (
                    id TEXT PRIMARY KEY, path TEXT NOT NULL, kind TEXT NOT NULL,
                    deck_a TEXT, deck_b TEXT, agent_a TEXT, agent_b TEXT, source TEXT,
                    format TEXT, result TEXT, ending TEXT,
                    wins_a INTEGER, wins_b INTEGER, draws INTEGER, games INTEGER,
                    turns INTEGER, actions INTEGER, seed INTEGER,
                    engine_version TEXT, imported INTEGER, tags TEXT
                 );
                 PRAGMA user_version = {INDEX_VERSION};
                 COMMIT;"
            ))?;
            old
        };
        let metas = paths.iter().filter_map(|p| read_meta(Path::new(p)).ok());
        self.write(&metas.collect::<Vec<_>>())
    }

    /// Write rows in one transaction.
    fn write(&self, metas: &[GameMeta]) -> Result<()> {
        let mut db = self.db.lock().expect("index");
        let tx = db.transaction()?;
        for m in metas {
            m.write(&tx)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Index one record file (the id is the file stem).
    pub fn index_file(&self, path: &Path) -> Result<GameMeta> {
        let meta = read_meta(path)?;
        self.write(std::slice::from_ref(&meta))?;
        Ok(meta)
    }

    /// Index every `*.json` under `dir` (not recursive). Returns how many.
    pub fn import(&self, dir: &Path) -> Result<usize> {
        let mut metas = Vec::new();
        for p in record_files(dir)? {
            match read_meta(&p) {
                Ok(m) => metas.push(m),
                Err(e) => tracing::warn!("skipping {}: {e:#}", p.display()),
            }
        }
        self.write(&metas)?;
        Ok(metas.len())
    }

    /// Bring the index up to date with the store directory: index record
    /// files that are new or rewritten, and drop rows whose file is gone.
    /// Returns the ids whose records changed, so a server that is running
    /// while games are played shows them without a restart.
    pub fn refresh(&self) -> Result<Vec<String>> {
        let known: HashMap<String, GameMeta> = self
            .list("", usize::MAX)?
            .into_iter()
            .map(|m| (m.id.clone(), m))
            .collect();
        let mut changed = Vec::new();
        let mut metas = Vec::new();
        // A file that is not a record is read again only once it changes.
        let mut was_unread = std::mem::take(&mut *self.unread.lock().expect("unread"));
        let mut unread = BTreeMap::new();
        for p in record_files(&self.dir)? {
            let (id, now) = (stem(&p), written(&p));
            if let Some(u) = was_unread.remove(&p).filter(|u| u.written == now) {
                unread.insert(p, u);
                continue;
            }
            if known.get(&id).is_some_and(|m| m.imported == now) {
                continue;
            }
            match read_meta(&p) {
                Ok(m) => {
                    metas.push(m);
                    changed.push(id);
                }
                Err(e) => {
                    tracing::debug!("skipping {}: {e:#}", p.display());
                    let why = e.root_cause().to_string();
                    let file = p
                        .file_name()
                        .map_or(id, |n| n.to_string_lossy().into_owned());
                    unread.insert(
                        p,
                        Unread {
                            file,
                            why,
                            written: now,
                        },
                    );
                }
            }
        }
        *self.unread.lock().expect("unread") = unread;
        if !metas.is_empty() {
            self.write(&metas)?;
        }
        for m in known.values().filter(|m| !Path::new(&m.path).exists()) {
            self.db
                .lock()
                .expect("index")
                .execute("DELETE FROM games WHERE id = ?1", params![m.id])?;
            changed.push(m.id.clone());
        }
        Ok(changed)
    }

    /// The store directory's `*.json` files that the last
    /// [`refresh`](Store::refresh) could not read as records.
    pub fn unread(&self) -> Vec<Unread> {
        let unread = self.unread.lock().expect("unread");
        unread.values().cloned().collect()
    }

    /// Add a game's record to the store under `id` and index it.
    pub fn add(&self, id: &str, rec: &GameRecord) -> Result<GameMeta> {
        self.add_text(id, &serde_json::to_string(rec)?)
    }

    /// Add a match's record to the store under `id` and index it.
    pub fn add_match(&self, id: &str, rec: &MatchRecord) -> Result<GameMeta> {
        self.add_text(id, &serde_json::to_string(rec)?)
    }

    fn add_text(&self, id: &str, text: &str) -> Result<GameMeta> {
        let path = self.dir.join(format!("{id}.json"));
        std::fs::write(&path, text)?;
        self.index_file(&path)
    }

    /// Games and matches matching a substring filter on any text column,
    /// newest first.
    pub fn list(&self, filter: &str, limit: usize) -> Result<Vec<GameMeta>> {
        self.list_kind("", filter, limit)
    }

    /// As [`list`](Store::list), of one `kind` (`game` or `match`) unless
    /// that is empty.
    pub fn list_kind(&self, kind: &str, filter: &str, limit: usize) -> Result<Vec<GameMeta>> {
        let db = self.db.lock().expect("index");
        // The filter is text to find, so its `%` and `_` match themselves.
        let mut like = String::from("%");
        for c in filter.chars() {
            if matches!(c, '%' | '_' | '\\') {
                like.push('\\');
            }
            like.push(c);
        }
        like.push('%');
        let mut stmt = db.prepare_cached(&format!(
            "SELECT {COLUMNS} FROM games
             WHERE (?4 = '' OR kind = ?4)
               AND (?1 = '' OR id LIKE ?2 ESCAPE '\\' OR deck_a LIKE ?2 ESCAPE '\\'
                OR deck_b LIKE ?2 ESCAPE '\\' OR agent_a LIKE ?2 ESCAPE '\\'
                OR agent_b LIKE ?2 ESCAPE '\\' OR source LIKE ?2 ESCAPE '\\'
                OR format LIKE ?2 ESCAPE '\\' OR result LIKE ?2 ESCAPE '\\'
                OR tags LIKE ?2 ESCAPE '\\')
             ORDER BY imported DESC, id DESC LIMIT ?3"
        ))?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = stmt.query_map(params![filter, like, limit, kind], GameMeta::read)?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn get(&self, id: &str) -> Result<Option<(GameMeta, Record)>> {
        let found = self.db.lock().expect("index").query_row(
            &format!("SELECT {COLUMNS} FROM games WHERE id = ?1"),
            params![id],
            GameMeta::read,
        );
        let meta = match found {
            Ok(meta) => meta,
            Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let text = std::fs::read_to_string(&meta.path)?;
        Ok(Some((meta, Record::parse(&text)?)))
    }
}
