//! The Oracle index: the snapshot's card records by `oracle_id` and by
//! name, and its rulings by `oracle_id`, cached on disk (`cache`).
//!
//! Reading the snapshot means inflating and parsing some 160 MB of JSON
//! for the one record a card check wants. The index is built in one such
//! pass and then answers from two files: the records this crate reads
//! (`scryfall::Card`), one a line, and where each line is. A lookup reads
//! the lines it wants and nothing else.
//!
//! Every lookup here gives what the pass over the snapshot it replaces
//! gives (`gate::oracle_records_uncached`, `llm::records_uncached`, ...):
//! the index keeps the snapshot's order, and the callers choose among
//! records of one name as they did.

use std::collections::HashMap;
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::scryfall::{self, Card as ScryCard};
use crate::{DataDir, cache};

/// Where a line is in the data file: its offset and length in bytes.
type Span = (u64, u32);

#[derive(Default, Serialize, Deserialize)]
struct Spans {
    /// The first record of each `oracle_id` that is not an art card (what
    /// the gate reads).
    by_id: HashMap<String, Span>,
    /// Every record of each name, in the snapshot's order.
    by_name: HashMap<String, Vec<Span>>,
}

/// The card records of a snapshot.
pub struct CardIndex {
    data: Mutex<std::fs::File>,
    spans: Spans,
}

/// A bulk file's time of change and size: whether it is the file an index
/// opened earlier in this process was read from.
type Stamp = Option<(std::time::SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// The indexes this process has opened, by bulk file: a session answering
/// many requests hashes the snapshot and reads the index once, and again
/// only when the bulk file's time or size changes.
static OPENED: Mutex<Vec<(PathBuf, Stamp, Arc<CardIndex>)>> = Mutex::new(Vec::new());

/// The data and index files of a bulk file with this hash.
fn files(dir: &Path, kind: &str, hash: &str) -> (PathBuf, PathBuf) {
    let stem = format!("{kind}-{}", hash.get(..32).unwrap_or(hash));
    (
        dir.join(format!("{stem}.jsonl")),
        dir.join(format!("{stem}.idx.json")),
    )
}

/// Run `build` to write the data file, then write the index beside it. The
/// index is written last and names a finished data file.
fn write_both<S: Serialize>(
    data_path: &Path,
    index_path: &Path,
    build: impl FnOnce(&mut dyn Write) -> Result<S>,
) -> Result<S> {
    if let Some(dir) = data_path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = cache::tmp_path(data_path);
    let result = (|| {
        let mut out = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
        let spans = build(&mut out)?;
        out.flush()?;
        drop(out);
        std::fs::rename(&tmp, data_path)?;
        cache::write_atomic(index_path, &serde_json::to_vec(&spans)?)?;
        Ok(spans)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Read the index of a cached bulk file, building both files if they are
/// not there (or can't be read).
fn open<S: Serialize + serde::de::DeserializeOwned>(
    data: &DataDir,
    bulk: &str,
    kind: &str,
    build: impl FnOnce(&Path, &mut dyn Write) -> Result<S>,
) -> Result<(std::fs::File, S)> {
    let source = data.scryfall_bulk(bulk);
    let hash =
        cache::file_hash(&source).with_context(|| format!("reading {}", source.display()))?;
    let dir = cache::dir(data);
    let (data_path, index_path) = files(&dir, kind, &hash);
    let cached = std::fs::read(&index_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<S>(&bytes).ok())
        .and_then(|spans| Some((std::fs::File::open(&data_path).ok()?, spans)));
    if let Some(found) = cached {
        return Ok(found);
    }
    let spans = write_both(&data_path, &index_path, |out| build(&source, out))?;
    cache::prune(&dir, &format!("{kind}-"), &[&data_path, &index_path]);
    Ok((std::fs::File::open(&data_path)?, spans))
}

/// The bytes of one line of a data file.
fn read_span(file: &Mutex<std::fs::File>, (offset, len): Span) -> Result<Vec<u8>> {
    let mut file = file
        .lock()
        .map_err(|_| anyhow::anyhow!("the index was left locked"))?;
    let mut buf = vec![0u8; usize::try_from(len).context("a record's length")?];
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(&mut buf)?;
    Ok(buf)
}

/// Write `value` as one line and give where it went.
fn write_line<T: Serialize>(out: &mut dyn Write, at: &mut u64, value: &T) -> Result<Span> {
    let line = serde_json::to_vec(value)?;
    out.write_all(&line)?;
    out.write_all(b"\n")?;
    let span = (
        *at,
        u32::try_from(line.len()).context("a record over 4 GB")?,
    );
    *at += line.len() as u64 + 1;
    Ok(span)
}

impl CardIndex {
    /// The index of the snapshot in `data`, built on first use. `None`
    /// with the caches off, or when the cache can't be written (the
    /// caller then reads the snapshot itself).
    pub fn open(data: &DataDir) -> Option<Arc<Self>> {
        let source = data.scryfall_bulk("oracle_cards");
        if !cache::enabled() || !source.exists() {
            return None;
        }
        let now = stamp(&source);
        let mut opened = OPENED.lock().ok()?;
        if let Some((_, _, index)) = opened
            .iter()
            .find(|(path, then, _)| *path == source && then.is_some() && *then == now)
        {
            return Some(Arc::clone(index));
        }
        match open(data, "oracle_cards", "oracle-cards", build_cards) {
            Ok((data, spans)) => {
                let index = Arc::new(Self {
                    data: Mutex::new(data),
                    spans,
                });
                opened.retain(|(path, _, _)| *path != source);
                opened.push((source, now, Arc::clone(&index)));
                Some(index)
            }
            Err(e) => {
                eprintln!("no Oracle index ({e:#}); reading the snapshot");
                None
            }
        }
    }

    fn read(&self, span: Span) -> Result<ScryCard> {
        serde_json::from_slice(&read_span(&self.data, span)?).context("reading the Oracle index")
    }

    /// The record the gate checks a card with this `oracle_id` against.
    pub fn by_id(&self, id: &str) -> Result<Option<ScryCard>> {
        self.spans.by_id.get(id).map(|s| self.read(*s)).transpose()
    }

    /// Every record with this name, in the snapshot's order.
    pub fn by_name(&self, name: &str) -> Result<Vec<ScryCard>> {
        self.spans
            .by_name
            .get(name)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .map(|s| self.read(*s))
            .collect()
    }
}

fn build_cards(source: &Path, out: &mut dyn Write) -> Result<Spans> {
    let mut spans = Spans::default();
    let mut at = 0u64;
    for card in scryfall::read_cards(source)? {
        let card = card?;
        let span = write_line(out, &mut at, &card)?;
        if let Some(id) = &card.oracle_id
            && card.layout != "art_series"
        {
            spans.by_id.entry(id.clone()).or_insert(span);
        }
        spans.by_name.entry(card.name).or_default().push(span);
    }
    Ok(spans)
}

/// The rulings of a snapshot: each card's comments, in the snapshot's
/// order.
pub struct RulingIndex {
    data: Mutex<std::fs::File>,
    by_id: HashMap<String, Span>,
}

impl RulingIndex {
    /// As `CardIndex::open`.
    pub fn open(data: &DataDir) -> Option<Self> {
        if !cache::enabled() || !data.scryfall_bulk("rulings").exists() {
            return None;
        }
        match open(data, "rulings", "rulings", build_rulings) {
            Ok((data, by_id)) => Some(Self {
                data: Mutex::new(data),
                by_id,
            }),
            Err(e) => {
                eprintln!("no rulings index ({e:#}); reading the snapshot");
                None
            }
        }
    }

    /// The rulings on the card with this `oracle_id`.
    pub fn get(&self, id: &str) -> Result<Vec<String>> {
        let Some(span) = self.by_id.get(id) else {
            return Ok(Vec::new());
        };
        serde_json::from_slice(&read_span(&self.data, *span)?).context("reading the rulings index")
    }
}

fn build_rulings(source: &Path, out: &mut dyn Write) -> Result<HashMap<String, Span>> {
    #[derive(Deserialize)]
    struct Ruling {
        oracle_id: String,
        comment: String,
    }
    let file =
        std::fs::File::open(source).with_context(|| format!("opening {}", source.display()))?;
    let reader = std::io::BufReader::new(flate2::read::GzDecoder::new(file));
    // The ids in the order they first appear, so the data file is the same
    // whenever it is built.
    let mut order: Vec<String> = Vec::new();
    let mut comments: HashMap<String, Vec<String>> = HashMap::new();
    for line in reader.lines() {
        // A line that isn't a ruling is passed over, as the pass over the
        // snapshot does.
        if let Ok(r) = serde_json::from_str::<Ruling>(&line?) {
            let list = comments.entry(r.oracle_id.clone()).or_default();
            if list.is_empty() {
                order.push(r.oracle_id);
            }
            list.push(r.comment);
        }
    }
    let mut by_id = HashMap::with_capacity(order.len());
    let mut at = 0u64;
    for id in order {
        let span = write_line(out, &mut at, &comments[&id])?;
        by_id.insert(id, span);
    }
    Ok(by_id)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::io::Write as _;

    use crate::{DataDir, gate, llm};

    fn gz(path: &std::path::Path, lines: &[&str]) {
        std::fs::create_dir_all(path.parent().expect("a directory")).expect("a directory");
        let file = std::fs::File::create(path).expect("a file");
        let mut out = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
        for l in lines {
            writeln!(out, "{l}").expect("a line");
        }
        out.finish().expect("a gzip stream");
    }

    /// A snapshot with two records of one name, an art card sharing an
    /// id, a token, and rulings on two cards.
    fn snapshot(name: &str) -> DataDir {
        let root = std::env::temp_dir().join(format!("aky-index-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = DataDir::new(&root);
        gz(
            &data.scryfall_bulk("oracle_cards"),
            &[
                r#"{"object":"card","oracle_id":"a","name":"Twin","layout":"art_series"}"#,
                r#"{"object":"card","oracle_id":"a","name":"Twin","layout":"token","set_type":"token"}"#,
                r#"{"object":"card","oracle_id":"b","name":"Twin","layout":"normal","oracle_text":"Draw a card.","legalities":{"modern":"legal"},"unknown":1}"#,
                r#"{"object":"card","oracle_id":"c","name":"Twin","layout":"normal","legalities":{"modern":"legal"}}"#,
                r#"{"object":"card","oracle_id":"d","name":"Faces","layout":"transform","card_faces":[{"name":"Front","oracle_text":"x"},{"name":"Back","power":"1","toughness":"1"}]}"#,
            ],
        );
        gz(
            &data.scryfall_bulk("rulings"),
            &[
                r#"{"oracle_id":"b","comment":"first"}"#,
                r#"{"oracle_id":"d","comment":"other"}"#,
                "not json",
                r#"{"oracle_id":"b","comment":"second"}"#,
            ],
        );
        data
    }

    #[test]
    fn the_index_answers_as_the_snapshot_does() {
        let data = snapshot("answers");
        let ids = ["a", "b", "c", "d", "missing"];
        // Twice: the first builds the index, the second reads it.
        for _ in 0..2 {
            assert_eq!(
                gate::oracle_records(&data, &ids).expect("indexed"),
                gate::oracle_records_uncached(&data, &ids).expect("read")
            );
            let names = ["Twin", "Faces", "Missing"].map(str::to_string);
            assert_eq!(
                llm::records(&data, &names).expect("indexed"),
                llm::records_uncached(&data, &names).expect("read")
            );
            assert_eq!(
                llm::records(&data, &names).expect("indexed")["Twin"]
                    .oracle_id
                    .as_deref(),
                Some("b")
            );
            let ids: HashSet<String> = ids.iter().map(|s| (*s).to_string()).collect();
            let rulings = llm::rulings_for(&data, &ids).expect("indexed");
            assert_eq!(
                rulings,
                llm::rulings_for_uncached(&data, &ids).expect("read")
            );
            assert_eq!(rulings["b"], ["first", "second"]);
        }
        assert!(super::CardIndex::open(&data).is_some());
        let _ = std::fs::remove_dir_all(data.root());
    }

    #[test]
    fn a_changed_snapshot_gets_a_new_index() {
        let data = snapshot("changed");
        assert!(
            gate::oracle_records(&data, &["z"])
                .expect("indexed")
                .is_empty()
        );
        gz(
            &data.scryfall_bulk("oracle_cards"),
            &[r#"{"object":"card","oracle_id":"z","name":"New","layout":"normal"}"#],
        );
        assert_eq!(
            gate::oracle_records(&data, &["z"]).expect("indexed")["z"].name,
            "New"
        );
        assert!(
            gate::oracle_records(&data, &["b"])
                .expect("indexed")
                .is_empty()
        );
        // The old index is gone.
        let left = std::fs::read_dir(crate::cache::dir(&data))
            .expect("the cache")
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("oracle-cards-"))
            .count();
        assert_eq!(left, 2);
        let _ = std::fs::remove_dir_all(data.root());
    }
}
