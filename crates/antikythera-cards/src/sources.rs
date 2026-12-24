//! The card files as text, with what each declares, so that a tool can
//! find the few files it needs and parse only those.
//!
//! `antikythera_dsl::builtin_cards` parses every file (26,000 of them)
//! whatever is asked. A check of one card needs that card's file and the
//! tokens and emblems it may create; this module finds them by the
//! `card "..."`, `token "..."` and `emblem "..."` lines that open each
//! definition. Selecting files this way and loading them (`load`) gives
//! the definitions `builtin_cards` gives for the same names, with the
//! same precedence among directories and the same leniency.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use antikythera_dsl::ast::Card;
use antikythera_dsl::{LoadError, SkippedFile};

/// The kind of definition a head line opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadKind {
    Card,
    /// A token or an emblem: other cards' text is rendered from it.
    Other,
}

/// One card file.
#[derive(Debug, Clone)]
pub struct SourceFile {
    /// Where the file is: its path under `MTG_CARDS_DIR`, or `cards/...`
    /// for a file built into the binary.
    pub path: String,
    pub text: Arc<str>,
    /// The definitions the file's head lines declare.
    pub heads: Vec<(HeadKind, String)>,
    /// When a file on disk was last changed, and its size (`refresh`).
    stamp: Option<(SystemTime, u64)>,
}

impl SourceFile {
    fn new(path: String, text: Arc<str>, stamp: Option<(SystemTime, u64)>) -> Self {
        let heads = heads(&text);
        Self {
            path,
            text,
            heads,
            stamp,
        }
    }

    /// A file that isn't among the card files: a draft given by path, or
    /// text given directly.
    pub fn given(path: impl Into<String>, text: impl Into<Arc<str>>) -> Self {
        Self::new(path.into(), text.into(), None)
    }

    pub fn declares(&self, name: &str) -> bool {
        self.heads.iter().any(|(_, n)| n == name)
    }

    /// Whether the file must be parsed to know what it defines: it
    /// declares a token or an emblem, or has text and no head line this
    /// module can read.
    pub fn defines_other(&self) -> bool {
        self.heads.iter().any(|(k, _)| *k == HeadKind::Other)
            || (self.heads.is_empty() && !self.text.trim().is_empty())
    }
}

/// The definitions a file's head lines declare: `card "Name" {` and the
/// like at the start of a line.
pub fn heads(text: &str) -> Vec<(HeadKind, String)> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim_start();
            let (kind, rest) = if let Some(r) = l.strip_prefix("card") {
                (HeadKind::Card, r)
            } else if let Some(r) = l.strip_prefix("token") {
                (HeadKind::Other, r)
            } else {
                (HeadKind::Other, l.strip_prefix("emblem")?)
            };
            let rest = rest.strip_prefix(char::is_whitespace)?;
            Some((kind, quoted(rest.trim_start())?))
        })
        .collect()
}

/// The string `text` opens with, read as the lexer reads one: `\"` and
/// `\\` stand for a quote and a backslash.
fn quoted(text: &str) -> Option<String> {
    let mut chars = text.strip_prefix('"')?.chars();
    let mut out = String::new();
    loop {
        match chars.next()? {
            '"' => return Some(out),
            '\\' => match chars.next() {
                Some(e @ ('"' | '\\')) => out.push(e),
                Some(e) => {
                    out.push('\\');
                    out.push(e);
                }
                None => out.push('\\'),
            },
            c => out.push(c),
        }
    }
}

/// How many threads read the card files.
const READ_THREADS: usize = 6;

/// The card files the tools read: those under `MTG_CARDS_DIR` when it is
/// set (an earlier directory's card wins), else those built in.
#[derive(Debug, Clone)]
pub struct Sources {
    /// The directories of `MTG_CARDS_DIR`; `None` for the built-in files.
    dirs: Option<Vec<PathBuf>>,
    pub files: Vec<SourceFile>,
}

/// The `.card` files under `root`, sorted, as `antikythera_dsl` reads
/// them.
fn walk(root: &Path) -> Vec<PathBuf> {
    fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            // The entry's own type where it has one (no call per file); a
            // link is followed, as `antikythera_dsl` follows it.
            let is_dir = match e.file_type() {
                Ok(t) if !t.is_symlink() => t.is_dir(),
                _ => p.is_dir(),
            };
            if is_dir {
                collect(&p, out);
            } else if p.extension().is_some_and(|x| x == "card") {
                out.push(p);
            }
        }
    }
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut files = Vec::new();
    collect(&root, &mut files);
    files.sort();
    files
}

fn stamp(meta: &std::fs::Metadata) -> Option<(SystemTime, u64)> {
    Some((meta.modified().ok()?, meta.len()))
}

/// A file's text and its stamp, from one opening of it.
fn read_stamped(path: &Path) -> Option<(String, Option<(SystemTime, u64)>)> {
    use std::io::Read as _;
    let file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).ok()? + 1);
    // `take`: read to the end without asking the file its size again.
    file.take(u64::MAX).read_to_end(&mut bytes).ok()?;
    Some((String::from_utf8(bytes).ok()?, stamp(&meta)))
}

impl Sources {
    /// The files as they are now.
    pub fn read() -> Self {
        let mut sources = match std::env::var_os("MTG_CARDS_DIR") {
            Some(dirs) => Self {
                dirs: Some(std::env::split_paths(&dirs).collect()),
                files: Vec::new(),
            },
            None => Self {
                dirs: None,
                files: antikythera_dsl::card_files()
                    .iter()
                    .map(|(path, text)| {
                        SourceFile::new(format!("cards/{path}"), Arc::from(*text), None)
                    })
                    .collect(),
            },
        };
        sources.refresh();
        sources
    }

    /// Read again the files on disk that have changed since they were
    /// read, and drop those that are gone. Nothing to do for the built-in
    /// files.
    pub fn refresh(&mut self) {
        let Some(dirs) = &self.dirs else {
            return;
        };
        let old: HashMap<String, SourceFile> = std::mem::take(&mut self.files)
            .into_iter()
            .map(|f| (f.path.clone(), f))
            .collect();
        let paths: Vec<PathBuf> = dirs.iter().flat_map(|d| walk(d)).collect();
        // A file as it is now: the one read before if it hasn't changed.
        let one = |path: &PathBuf| -> Option<SourceFile> {
            let name = path.display().to_string();
            if let Some(f) = old.get(&name)
                && f.stamp.is_some()
                && f.stamp == std::fs::metadata(path).ok().and_then(|m| stamp(&m))
            {
                return Some(f.clone());
            }
            let (text, now) = read_stamped(path)?;
            Some(SourceFile::new(name, Arc::from(text), now))
        };
        // Opening tens of thousands of small files is most of a quick
        // check's time: a few threads share it.
        let threads = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(READ_THREADS);
        let chunk = paths.len().div_ceil(threads).max(1);
        self.files = std::thread::scope(|s| {
            let workers: Vec<_> = paths
                .chunks(chunk)
                .map(|part| s.spawn(|| part.iter().filter_map(one).collect::<Vec<_>>()))
                .collect();
            workers
                .into_iter()
                .flat_map(|w| w.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
                .collect()
        });
    }

    /// Whether a file that doesn't parse is skipped (files read at run
    /// time) or an error (the built-in files).
    pub fn lenient(&self) -> bool {
        self.dirs.is_some()
    }

    /// The files that define tokens and emblems, and those declaring any
    /// of `names`, in order. `first` come before them all.
    pub fn select<'a>(&'a self, first: &'a [SourceFile], names: &[String]) -> Vec<&'a SourceFile> {
        let wanted: HashSet<&str> = names.iter().map(String::as_str).collect();
        first
            .iter()
            .chain(self.files.iter().filter(|f| {
                f.defines_other() || f.heads.iter().any(|(_, n)| wanted.contains(n.as_str()))
            }))
            .collect()
    }

    /// Every file, `first` before them all.
    pub fn all<'a>(&'a self, first: &'a [SourceFile]) -> Vec<&'a SourceFile> {
        first.iter().chain(&self.files).collect()
    }

    /// The file each definition is declared in first.
    pub fn files_by_name(&self) -> HashMap<&str, &SourceFile> {
        let mut out = HashMap::new();
        for f in &self.files {
            for (_, name) in &f.heads {
                out.entry(name.as_str()).or_insert(f);
            }
        }
        out
    }

    /// The file each definition is read from: the first to declare it.
    pub fn paths(&self, first: &[SourceFile]) -> HashMap<String, String> {
        let mut out = HashMap::new();
        for f in self.all(first) {
            for (_, name) in &f.heads {
                out.entry(name.clone()).or_insert_with(|| f.path.clone());
            }
        }
        out
    }
}

/// What `load` read: the definitions in compile order, the files it
/// skipped, and the file each definition came from.
#[derive(Debug, Default)]
pub struct Loaded {
    pub cards: Vec<Card>,
    pub skipped: Vec<SkippedFile>,
    pub paths: HashMap<String, String>,
}

thread_local! {
    /// Whether this thread is one `with_room` made.
    static ROOMY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `f` with room for the parser's and compiler's debug-build stack
/// frames, as `antikythera_dsl` does when it reads the corpus: a nested
/// ability overflows the main thread of a debug binary. A release build
/// runs `f` in place, and so does a thread that already has the room.
pub fn with_room<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    if cfg!(debug_assertions) && !ROOMY.get() {
        std::thread::scope(|s| {
            std::thread::Builder::new()
                .stack_size(256 << 20)
                .spawn_scoped(s, || {
                    ROOMY.set(true);
                    f()
                })
                .expect("a thread to read cards on")
                .join()
                .unwrap_or_else(|e| std::panic::resume_unwind(e))
        })
    } else {
        f()
    }
}

/// Parse `files` as `antikythera_dsl::builtin_cards_and_skipped` parses
/// the card files: in order, a name's first definition kept. `lenient`
/// skips a file that doesn't parse, and a second definition of a name;
/// otherwise each is an error.
pub fn load(files: &[&SourceFile], lenient: bool) -> Result<Loaded, LoadError> {
    with_room(|| load_here(files, lenient, None))
}

/// Files already parsed, by path: the text that was parsed and what it
/// gave. A session keeps one, so that the tokens and emblems every check
/// needs are parsed once.
#[derive(Debug, Default)]
pub struct Parsed(HashMap<String, (Arc<str>, Vec<Card>)>);

/// `load`, taking from `parsed` the files it holds unchanged and adding
/// the rest.
pub fn load_with(
    files: &[&SourceFile],
    lenient: bool,
    parsed: &mut Parsed,
) -> Result<Loaded, LoadError> {
    with_room(|| load_here(files, lenient, Some(parsed)))
}

fn load_here(
    files: &[&SourceFile],
    lenient: bool,
    mut parsed: Option<&mut Parsed>,
) -> Result<Loaded, LoadError> {
    let mut out = Loaded::default();
    for f in files {
        let known = parsed
            .as_ref()
            .and_then(|p| p.0.get(&f.path))
            .filter(|(text, _)| Arc::ptr_eq(text, &f.text))
            .map(|(_, cards)| cards.clone());
        let cards = match known.map_or_else(|| antikythera_dsl::parse(&f.text), Ok) {
            Ok(c) => {
                if let Some(p) = parsed.as_mut()
                    && !p
                        .0
                        .get(&f.path)
                        .is_some_and(|(text, _)| Arc::ptr_eq(text, &f.text))
                {
                    p.0.insert(f.path.clone(), (Arc::clone(&f.text), c.clone()));
                }
                c
            }
            Err(e) if lenient => {
                out.skipped.push(SkippedFile {
                    path: f.path.clone(),
                    message: e.to_string(),
                    names: f
                        .heads
                        .iter()
                        .filter(|(k, _)| *k == HeadKind::Card)
                        .map(|(_, n)| n.clone())
                        .collect(),
                });
                continue;
            }
            Err(source) => {
                return Err(LoadError::Parse {
                    path: f.path.clone(),
                    source,
                });
            }
        };
        for c in cards {
            if let Some(first) = out.paths.get(&c.name) {
                if lenient {
                    continue;
                }
                return Err(LoadError::Duplicate {
                    name: c.name,
                    first: first.clone(),
                    second: f.path.clone(),
                });
            }
            out.paths.insert(c.name.clone(), f.path.clone());
            out.cards.push(c);
        }
    }
    antikythera_dsl::compile::compile_order(&mut out.cards);
    for c in &mut out.cards {
        antikythera_dsl::compile::split_mana(c);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head_lines() {
        let text = "# a comment\ncard \"Grizzly Bears\" {\n  face \"Other\" {\n  }\n}\n\
                    card \"Dr. Leonard \\\"Bones\\\" McCoy\" {\n}\n\
                    token \"2/2 green Bear creature\" {\n}\n  emblem  \"An Emblem\" {\n}\ncardboard \"x\"\n";
        assert_eq!(
            heads(text),
            vec![
                (HeadKind::Card, "Grizzly Bears".to_string()),
                (HeadKind::Card, "Dr. Leonard \"Bones\" McCoy".to_string()),
                (HeadKind::Other, "2/2 green Bear creature".to_string()),
                (HeadKind::Other, "An Emblem".to_string()),
            ]
        );
    }

    #[test]
    fn an_earlier_file_wins_when_lenient() {
        let draft = SourceFile::given("drafts/a.card", "card \"A\" {\n  type Instant\n}\n");
        let old = SourceFile::given("cards/a/a.card", "card \"A\" {\n  type Sorcery\n}\n");
        let loaded = load(&[&draft, &old], true).expect("loads");
        assert_eq!(loaded.cards.len(), 1);
        assert_eq!(loaded.paths["A"], "drafts/a.card");
        assert!(load(&[&draft, &old], false).is_err());
    }

    #[test]
    fn an_unparsable_file_is_skipped_with_its_names() {
        let draft = SourceFile::given("drafts/a.card", "card \"A\" {\n  @@@\n");
        let old = SourceFile::given("cards/a/a.card", "card \"A\" {\n  type Sorcery\n}\n");
        let loaded = load(&[&draft, &old], true).expect("loads");
        assert_eq!(loaded.skipped.len(), 1);
        assert_eq!(loaded.skipped[0].names, vec!["A".to_string()]);
        assert_eq!(loaded.paths["A"], "cards/a/a.card");
    }
}
