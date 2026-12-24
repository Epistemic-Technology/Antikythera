//! On-disk caches of what the authoring tools derive from their inputs
//! (the Oracle index, the similar-card index, the mechanics index). Each
//! cache file is named by the SHA-256 of the inputs it was built from, so
//! one built from other inputs is never read; a cache that can't be read
//! or written is rebuilt or done without. The directory
//! (`<data-dir>/cache`, or `--cache-dir`, or `AKY_CARDS_CACHE_DIR`) is
//! git-ignored.
//!
//! `--no-cache` (or `AKY_CARDS_NO_CACHE=1`) turns every cache off: the
//! tools then read their inputs as they did before there was one, which
//! is what the cached results are checked against.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};

use crate::DataDir;

static DISABLED: AtomicBool = AtomicBool::new(false);
static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Keep the caches in `dir` for this process (`--cache-dir`). The first
/// call decides.
pub fn set_dir(dir: PathBuf) {
    let _ = DIR.set(dir);
}

/// Turn the caches off for this process (`--no-cache`).
pub fn disable() {
    DISABLED.store(true, Ordering::Relaxed);
}

/// Whether caches are read and written.
pub fn enabled() -> bool {
    !DISABLED.load(Ordering::Relaxed)
        && std::env::var_os("AKY_CARDS_NO_CACHE").is_none_or(|v| v.is_empty() || v == "0")
}

/// Where cache files live: what `set_dir` was given, else
/// `AKY_CARDS_CACHE_DIR`, else `<data-dir>/cache`.
pub fn dir(data: &DataDir) -> PathBuf {
    if let Some(dir) = DIR.get() {
        return dir.clone();
    }
    std::env::var_os("AKY_CARDS_CACHE_DIR").map_or_else(|| data.root().join("cache"), PathBuf::from)
}

/// The SHA-256 of a file's contents, in hex.
pub fn file_hash(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(hex::encode(hasher.finalize()))
}

/// The SHA-256 of `parts`, each preceded by its length (so two lists of
/// parts never hash alike by running together), in hex.
pub fn hash_parts<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> String {
    let mut hasher = Sha256::new();
    for p in parts {
        hasher.update((p.len() as u64).to_le_bytes());
        hasher.update(p);
    }
    hex::encode(hasher.finalize())
}

/// Write `bytes` to `path` so that a reader sees the old file or the whole
/// new one: several authoring processes share the directory.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = tmp_path(path);
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(bytes)?;
        f.flush()
    });
    let done = written.and_then(|()| std::fs::rename(&tmp, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// A name beside `path` no other process writes to.
pub fn tmp_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.part", std::process::id()));
    path.with_file_name(name)
}

/// Delete the files of `dir` whose names start with `prefix`, other than
/// those in `keep`: caches of inputs that have since changed.
pub fn prune(dir: &Path, prefix: &str, keep: &[&Path]) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        // Not a file another process is still writing (`tmp_path`).
        let stale = p.extension().is_none_or(|x| x != "part")
            && p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(prefix));
        if stale && !keep.contains(&p.as_path()) {
            let _ = std::fs::remove_file(&p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_do_not_run_together() {
        assert_ne!(
            hash_parts([b"ab".as_slice(), b"c".as_slice()]),
            hash_parts([b"a".as_slice(), b"bc".as_slice()])
        );
    }
}
