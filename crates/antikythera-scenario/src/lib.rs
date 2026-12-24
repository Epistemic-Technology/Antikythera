//! Scenario test DSL and runner. See `design.md` §7.1 and `SYNTAX.md` in
//! this crate for the file format.
//!
//! A scenario sets up a board, scripts actions at points in the turn
//! structure, runs the engine to a step, and asserts on the result. Scripted
//! actions that are not legal fail the scenario, so the corpus checks
//! legality as well as effects.

pub mod ast;
pub mod parse;
pub mod run;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use antikythera_core::card::CardPool;
use thiserror::Error;

pub use parse::{ParseError, parse};
pub use run::{Failure, Report, check_legality, run, start_engine};

/// The puzzle files of `scenarios/puzzles/`, embedded: (file name,
/// contents). Each scenario in them is a position seat A can win this
/// turn, with the scripted solution the scenario suite checks. A harness
/// outside this repository starts one with [`parse`] and [`start_engine`].
pub const PUZZLE_FILES: &[(&str, &str)] = &[(
    "win-this-turn.scn",
    include_str!("../../../scenarios/puzzles/win-this-turn.scn"),
)];

#[derive(Debug, Error)]
pub enum FileError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{path}:{}: {}", source.line, source.message)]
    Parse { path: PathBuf, source: ParseError },
    /// The engine panicked while a scenario of the file ran
    /// ([`run_files`]).
    #[error("{path}: engine panic: {message}")]
    Panic { path: PathBuf, message: String },
}

/// Parse and run every scenario in a file.
pub fn run_file(pool: &Arc<CardPool>, path: &Path) -> Result<Vec<Report>, FileError> {
    let text = std::fs::read_to_string(path).map_err(|source| FileError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let scenarios = parse(&text).map_err(|source| FileError::Parse {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(scenarios.iter().map(|sc| run(pool, sc)).collect())
}

/// The environment variable that sets how many scenario files run at
/// once ([`default_jobs`]).
pub const JOBS_VAR: &str = "AKY_JOBS";

/// The most scenario files run at once unless more are asked for: the
/// build's own limit (`.cargo/config.toml`), so a corpus run leaves the
/// rest of a shared machine alone.
pub const MAX_DEFAULT_JOBS: usize = 8;

/// How many scenario files to run at once when the caller doesn't say:
/// `AKY_JOBS` if it is set to a number above zero, else one per core up
/// to [`MAX_DEFAULT_JOBS`].
pub fn default_jobs() -> usize {
    jobs_from(std::env::var(JOBS_VAR).ok().as_deref())
}

fn jobs_from(var: Option<&str>) -> usize {
    match var.and_then(|v| v.trim().parse::<usize>().ok()) {
        Some(n) if n > 0 => n,
        _ => std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(MAX_DEFAULT_JOBS),
    }
}

/// Call `one` on every item, at most `jobs` at a time, and `each` on
/// every result in the items' order, whatever order they finish in: as
/// soon as an item and all those before it are done. With one job
/// everything runs on the calling thread.
pub fn in_order<T: Sync, R: Send>(
    items: &[T],
    jobs: usize,
    one: impl Fn(&T) -> R + Sync,
    mut each: impl FnMut(&T, R),
) {
    let jobs = jobs.clamp(1, items.len().max(1));
    if jobs == 1 {
        for item in items {
            each(item, one(item));
        }
        return;
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let (tx, rx) = std::sync::mpsc::channel::<(usize, R)>();
    std::thread::scope(|s| {
        for _ in 0..jobs {
            let (tx, next, one) = (tx.clone(), &next, &one);
            s.spawn(move || {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(item) = items.get(i) else {
                        return;
                    };
                    if tx.send((i, one(item))).is_err() {
                        return;
                    }
                }
            });
        }
        drop(tx);
        // Results that came before an earlier item's.
        let mut early: std::collections::BTreeMap<usize, R> = std::collections::BTreeMap::new();
        let mut due = 0;
        for (i, r) in rx {
            early.insert(i, r);
            while let Some(r) = early.remove(&due) {
                each(&items[due], r);
                due += 1;
            }
        }
    });
}

/// [`run_file`] on every file, at most `jobs` at a time
/// ([`default_jobs`]); `each` gets the files' reports in the files' order
/// however many jobs there are. A panic in the engine fails its file
/// ([`FileError::Panic`]) and the rest still run.
pub fn run_files(
    pool: &Arc<CardPool>,
    files: &[PathBuf],
    jobs: usize,
    mut each: impl FnMut(&Path, Result<Vec<Report>, FileError>),
) {
    let one = |path: &PathBuf| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_file(pool, path)))
            .unwrap_or_else(|e| {
                let message = e
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| e.downcast_ref::<&str>().copied())
                    .unwrap_or("(no message)")
                    .to_string();
                Err(FileError::Panic {
                    path: path.clone(),
                    message,
                })
            })
    };
    in_order(files, jobs, one, |path, r| each(path, r));
}

/// All `.scn` files under `dir`, recursively, sorted.
pub fn find_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "scn") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Where the repository's scenario corpus lives, relative to this crate.
pub fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios")
}

#[cfg(test)]
mod jobs {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn results_come_in_order_whatever_the_jobs() {
        let items: Vec<u64> = (0..200).collect();
        for jobs in [0, 1, 2, 3, 8, 500] {
            let mut got = Vec::new();
            super::in_order(
                &items,
                jobs,
                |i| {
                    // Later items finish first.
                    std::thread::sleep(std::time::Duration::from_micros(200 - *i));
                    i * 2
                },
                |i, r| got.push((*i, r)),
            );
            let want: Vec<(u64, u64)> = items.iter().map(|i| (*i, i * 2)).collect();
            assert_eq!(got, want, "{jobs} jobs");
        }
    }

    #[test]
    fn no_more_run_at_once_than_asked() {
        let items: Vec<u32> = (0..64).collect();
        let (running, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let threads = Mutex::new(std::collections::HashSet::new());
        super::in_order(
            &items,
            3,
            |_| {
                let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
                threads.lock().unwrap().insert(std::thread::current().id());
                std::thread::sleep(std::time::Duration::from_millis(2));
                running.fetch_sub(1, Ordering::SeqCst);
            },
            |_, ()| {},
        );
        assert!(most.load(Ordering::SeqCst) <= 3);
        assert!(threads.lock().unwrap().len() <= 3);
    }

    #[test]
    fn the_variable_sets_the_jobs() {
        assert_eq!(super::jobs_from(Some("3")), 3);
        assert_eq!(super::jobs_from(Some(" 12 ")), 12);
        let default = super::jobs_from(None);
        assert!((1..=super::MAX_DEFAULT_JOBS).contains(&default));
        assert_eq!(super::jobs_from(Some("0")), default);
        assert_eq!(super::jobs_from(Some("many")), default);
    }
}

#[cfg(test)]
mod puzzle_files {
    /// A puzzle file added to the directory has to be added to
    /// `PUZZLE_FILES` too.
    #[test]
    fn every_puzzle_file_is_embedded() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scenarios/puzzles");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| {
                std::path::Path::new(n)
                    .extension()
                    .is_some_and(|x| x == "scn")
            })
            .collect();
        on_disk.sort();
        let mut embedded: Vec<&str> = super::PUZZLE_FILES.iter().map(|(n, _)| *n).collect();
        embedded.sort_unstable();
        assert_eq!(on_disk, embedded);
        for (name, text) in super::PUZZLE_FILES {
            let parsed = super::parse(text).unwrap_or_else(|e| panic!("{name}: {}", e.message));
            assert_ne!(parsed.len(), 0, "{name}");
        }
    }
}
