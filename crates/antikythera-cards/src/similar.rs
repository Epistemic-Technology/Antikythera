//! The similar-card index: the words of every corpus card's rendered
//! text, to find the cards whose Oracle text is closest to a given one
//! (`llm::similar` is the definition; this gives the same cards in the
//! same order without parsing and rendering the corpus each time).
//!
//! The words of a file's cards are cached under the hash of the file's
//! text, in a cache file named by the hash of everything else they depend
//! on: this binary (the renderer) and the token and emblem definitions
//! (a card that creates a token prints its description). Writing one card
//! file therefore costs one file's parse, not the corpus's.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use antikythera_dsl::ast::{Card, Kind};
use antikythera_dsl::render;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::sources::{self, SourceFile, Sources};
use crate::{DataDir, cache};

/// What the index keeps of one definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Cached {
    #[serde(rename = "n")]
    name: String,
    /// A card with abilities: one `llm::similar` considers.
    #[serde(rename = "l")]
    listed: bool,
    /// The distinct words of its rendered text, sorted, with spaces
    /// between.
    #[serde(rename = "w")]
    words: String,
}

/// A file's definitions; `None` for a file that doesn't parse.
type CachedFile = Option<Vec<Cached>>;

/// One card of the index.
#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    /// The card's file: its position in the `Sources` the index was built
    /// from.
    pub file: usize,
    words: String,
    count: usize,
}

/// The cards `llm::similar` considers, in its order (by name).
#[derive(Debug, Default)]
pub struct Index {
    entries: Vec<Entry>,
    /// Every definition's name, tokens and emblems included.
    pub names: HashSet<String>,
}

/// The words `llm::similar` compares.
pub fn words(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| w.len() > 2)
        .map(str::to_ascii_lowercase)
        .collect()
}

/// A file's own definitions, then the tokens and emblems of the others.
struct Layered<'a> {
    own: &'a [Card],
    env: &'a HashMap<&'a str, &'a Card>,
}

impl render::Lookup for Layered<'_> {
    fn get(&self, name: &str) -> Option<&Card> {
        self.own
            .iter()
            .find(|c| c.name == name)
            .or_else(|| self.env.get(name).copied())
    }
}

fn cached(card: &Card, lookup: &dyn render::Lookup) -> Cached {
    let listed = card.kind == Kind::Card && !card.abilities.is_empty();
    let mut list: Vec<String> = if listed {
        words(&render::oracle_text(card, lookup))
            .into_iter()
            .collect()
    } else {
        Vec::new()
    };
    list.sort();
    Cached {
        name: card.name.clone(),
        listed,
        words: list.join(" "),
    }
}

/// The hash of this program's file: the renderer the words came from.
fn program_hash() -> Result<String> {
    static HASH: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    HASH.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .and_then(|p| cache::file_hash(&p).ok())
    })
    .clone()
    .context("reading this program's file")
}

impl Index {
    /// Build the index from the card files, reading the words of files
    /// that haven't changed from the cache (when caches are on).
    pub fn build(data: &DataDir, sources: &Sources) -> Result<Self> {
        sources::with_room(|| Self::build_here(data, sources))
    }

    #[allow(clippy::too_many_lines)] // one step after another
    fn build_here(data: &DataDir, sources: &Sources) -> Result<Self> {
        let lenient = sources.lenient();
        let (others, plain): (Vec<&SourceFile>, Vec<&SourceFile>) =
            sources.files.iter().partition(|f| f.defines_other());
        // The token and emblem definitions every rendering looks up.
        let env = sources::load(&others, lenient)?;
        let lookup: HashMap<&str, &Card> = env
            .cards
            .iter()
            .filter(|c| c.kind != Kind::Card)
            .map(|c| (c.name.as_str(), c))
            .collect();
        let path: Option<PathBuf> = if cache::enabled() {
            let program = program_hash()?;
            let key = cache::hash_parts(
                [b"similar-1".as_slice(), program.as_bytes()]
                    .into_iter()
                    .chain(others.iter().map(|f| f.text.as_bytes())),
            );
            Some(cache::dir(data).join(format!("similar-{}.json", &key[..32])))
        } else {
            None
        };
        let mut old: HashMap<String, CachedFile> = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let mut new: HashMap<String, CachedFile> = HashMap::with_capacity(plain.len());
        let mut dirty = false;
        // Each file's definitions, by its position.
        let mut by_file: HashMap<usize, CachedFile> = HashMap::new();
        let position: HashMap<&str, usize> = sources
            .files
            .iter()
            .enumerate()
            .map(|(i, f)| (f.path.as_str(), i))
            .collect();
        for f in &plain {
            let key = cache::hash_parts([f.text.as_bytes()]);
            let key = key[..32].to_string();
            let known = old.remove(&key).or_else(|| new.get(&key).cloned());
            let found = if let Some(found) = known {
                found
            } else {
                dirty = true;
                match sources::load(&[*f], lenient) {
                    Ok(loaded) => {
                        let layered = Layered {
                            own: &loaded.cards,
                            env: &lookup,
                        };
                        Some(loaded.cards.iter().map(|c| cached(c, &layered)).collect())
                    }
                    Err(_) if lenient => None,
                    Err(e) => return Err(e.into()),
                }
            };
            by_file.insert(position[f.path.as_str()], found.clone());
            new.insert(key, found);
        }
        for f in &others {
            let list = env
                .cards
                .iter()
                .filter(|c| env.paths.get(&c.name) == Some(&f.path))
                .map(|c| cached(c, &lookup))
                .collect();
            by_file.insert(position[f.path.as_str()], Some(list));
        }
        // Files that are gone or changed leave their words behind.
        dirty |= !old.is_empty();
        if dirty && let Some(path) = &path {
            // A cache that can't be written is built again next time.
            if let Ok(bytes) = serde_json::to_vec(&new) {
                let _ = cache::write_atomic(path, &bytes);
            }
            cache::prune(&cache::dir(data), "similar-", &[path]);
        }
        // A name's first definition is the one the corpus holds.
        let mut index = Self::default();
        for i in 0..sources.files.len() {
            for c in by_file.remove(&i).flatten().unwrap_or_default() {
                if !index.names.insert(c.name.clone()) {
                    anyhow::ensure!(lenient, "{} is defined twice", c.name);
                    continue;
                }
                if c.listed {
                    index.entries.push(Entry {
                        count: c.words.split(' ').filter(|w| !w.is_empty()).count(),
                        name: c.name,
                        file: i,
                        words: c.words,
                    });
                }
            }
        }
        index.entries.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(index)
    }

    /// The `k` cards whose rendered text shares the most words with
    /// `oracle_text`, by `llm::similar`'s score and in its order.
    #[allow(clippy::cast_precision_loss)] // word counts
    pub fn closest_entries(&self, oracle_text: &str, k: usize) -> Vec<&Entry> {
        let target = words(oracle_text);
        let mut scored: Vec<(f64, &Entry)> = self
            .entries
            .iter()
            .map(|e| {
                let inter = e.words.split(' ').filter(|w| target.contains(*w)).count();
                let union = (e.count + target.len() - inter).max(1);
                (inter as f64 / union as f64, e)
            })
            .collect();
        scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        scored.into_iter().take(k).map(|(_, e)| e).collect()
    }

    /// The names of `closest_entries`.
    pub fn closest(&self, oracle_text: &str, k: usize) -> Vec<&String> {
        self.closest_entries(oracle_text, k)
            .into_iter()
            .map(|e| &e.name)
            .collect()
    }

    /// The definitions of `closest_entries`, read from their files.
    pub fn closest_cards(
        &self,
        sources: &Sources,
        oracle_text: &str,
        k: usize,
    ) -> Result<Vec<Card>> {
        self.closest_entries(oracle_text, k)
            .into_iter()
            .map(|e| {
                let file = sources.files.get(e.file).context("a card file")?;
                sources::load(&[file], sources.lenient())?
                    .cards
                    .into_iter()
                    .find(|c| c.name == e.name)
                    .with_context(|| format!("{} is no longer in {}", e.name, file.path))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The index, built cold and then from its cache, names the cards
    /// `llm::similar` finds, in its order. On one card file in 25 (and
    /// every token and emblem): the whole corpus takes a debug build
    /// minutes, and says nothing more about the index.
    #[test]
    fn the_index_finds_what_the_corpus_scan_finds() {
        if std::env::var_os("MTG_CARDS_DIR").is_some() || !cache::enabled() {
            return;
        }
        let root = std::env::temp_dir().join(format!("aky-similar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = DataDir::new(&root);
        let mut sources = Sources::read();
        let mut plain = 0;
        sources.files.retain(|f| {
            f.defines_other() || {
                plain += 1;
                plain % 25 == 0
            }
        });
        let corpus = sources::load(&sources.files.iter().collect::<Vec<_>>(), false)
            .expect("the sample")
            .cards;
        let cold = Index::build(&data, &sources).expect("a cold build");
        let warm = Index::build(&data, &sources).expect("a build from the cache");
        assert!(
            std::fs::read_dir(cache::dir(&data)).is_ok_and(|d| d.count() == 1),
            "one cache file"
        );
        let by_name: HashMap<&str, &Card> = corpus.iter().map(|c| (c.name.as_str(), c)).collect();
        let texts: Vec<String> = corpus
            .iter()
            .filter(|c| c.kind == Kind::Card)
            .step_by(199)
            .map(|c| render::oracle_text(c, &by_name))
            .chain([
                "Draw two cards, then discard a card.".to_string(),
                String::new(),
            ])
            .collect();
        assert!(texts.len() > 6);
        for text in &texts {
            let want: Vec<&String> = crate::llm::similar(&corpus, text, 8)
                .into_iter()
                .map(|c| &c.name)
                .collect();
            assert_eq!(cold.closest(text, 8), want, "cold, for {text:?}");
            assert_eq!(warm.closest(text, 8), want, "warm, for {text:?}");
        }
        let names: HashSet<String> = corpus.iter().map(|c| c.name.clone()).collect();
        assert_eq!(cold.names, names);
        assert_eq!(warm.names, names);
        // The definitions come back as the corpus holds them.
        let again = warm
            .closest_cards(&sources, &texts[0], 3)
            .expect("the files");
        for card in &again {
            assert_eq!(
                antikythera_dsl::format::format(card),
                antikythera_dsl::format::format(by_name[card.name.as_str()])
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
