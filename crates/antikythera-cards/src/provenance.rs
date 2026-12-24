//! Where template-authored cards came from: which of the author's
//! sentence rules and which corpus cards' statements each was written
//! with (`author.rs`), kept in a generated index beside the card data so
//! that a rule or statement found wrong leads to every card written with
//! it (`aky-cards revalidate`).
//!
//! The index is two tab-separated files under `data/provenance/`:
//! `template-authored.tsv` (a card a row) and `templates.tsv` (a rule's
//! id and its pattern). `aky-cards author --write` adds the cards it
//! writes; `aky-cards provenance --backfill` adds every corpus card the
//! author writes today exactly as its file reads.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use antikythera_dsl::ast::{Card, Kind};

use crate::sources::{SourceFile, Sources};
use crate::{DataDir, author, cache, gate};

/// One thing the author did while writing a card.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Note {
    /// A sentence rule matched and wrote `wrote`.
    Rule { pattern: String, wrote: String },
    /// A statement was taken from a corpus card's (`from`, where known)
    /// for the Oracle line `line`.
    Corpus {
        line: String,
        from: Option<String>,
        wrote: String,
    },
}

thread_local! {
    /// The notes of the card being authored; `None` when nothing records.
    static NOTES: RefCell<Option<Vec<Note>>> = const { RefCell::new(None) };
    /// The corpus statement each candidate statement was made from, for
    /// the line being authored.
    static CANDIDATES: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
}

/// Start recording the author's notes on this thread.
pub fn start() {
    NOTES.with(|n| *n.borrow_mut() = Some(Vec::new()));
    CANDIDATES.with(|c| c.borrow_mut().clear());
}

fn note(note: Note) {
    NOTES.with(|n| {
        if let Some(list) = n.borrow_mut().as_mut() {
            list.push(note);
        }
    });
}

fn recording() -> bool {
    NOTES.with(|n| n.borrow().is_some())
}

/// A sentence rule wrote `wrote`.
pub(crate) fn rule(pattern: &str, wrote: &str) {
    if recording() {
        note(Note::Rule {
            pattern: pattern.to_string(),
            wrote: wrote.to_string(),
        });
    }
}

/// The candidate statement `made` comes from the corpus statement
/// `source`.
pub(crate) fn candidate(made: &str, source: &str) {
    if recording() {
        CANDIDATES.with(|c| c.borrow_mut().push((made.to_string(), source.to_string())));
    }
}

/// The corpus gave `wrote` for the Oracle line `line`; `card_of` finds the
/// card a corpus statement is from.
pub(crate) fn corpus_statement(line: &str, wrote: &str, card_of: impl Fn(&str) -> Option<String>) {
    if !recording() {
        return;
    }
    let source = CANDIDATES.with(|c| {
        let mut c = c.borrow_mut();
        let found = c
            .iter()
            .find(|(made, _)| made == wrote)
            .map(|(_, source)| source.clone());
        c.clear();
        found
    });
    note(Note::Corpus {
        line: line.to_string(),
        from: source.and_then(|s| card_of(&s)),
        wrote: wrote.to_string(),
    });
}

/// The corpus gave `wrote` for `line`, from the card `from`.
pub(crate) fn corpus_from(line: &str, from: Option<String>, wrote: &str) {
    if recording() {
        note(Note::Corpus {
            line: line.to_string(),
            from,
            wrote: wrote.to_string(),
        });
    }
}

/// A rule's id: `r:` and the first eight hex digits of its pattern's
/// hash. It changes when the pattern does.
pub fn rule_id(pattern: &str) -> String {
    format!("r:{}", &cache::hash_parts([pattern.as_bytes()])[..8])
}

/// How a card was authored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Provenance {
    /// `template`: written by `author --write`. `template-reproducible`:
    /// found by the backfill to be what the author writes today.
    pub method: String,
    /// The ids of the sentence rules that wrote part of the card. One
    /// ending in `?` wrote something while the card was authored that the
    /// file doesn't hold word for word (a discarded attempt, or text
    /// reworded afterwards).
    pub templates: BTreeSet<String>,
    /// The corpus cards a statement was taken from.
    pub derived_from: BTreeSet<String>,
    /// How many of the card's Oracle lines the corpus index gave.
    pub corpus_lines: usize,
}

/// Stop recording and give what was noted for the card `name`, whose file
/// reads `text`, with the patterns of the rules noted.
pub fn finish(name: &str, text: &str, method: &str) -> (Provenance, BTreeMap<String, String>) {
    let notes = NOTES.with(|n| n.borrow_mut().take()).unwrap_or_default();
    let mut p = Provenance {
        method: method.to_string(),
        ..Provenance::default()
    };
    let mut patterns = BTreeMap::new();
    let mut unsure: BTreeSet<String> = BTreeSet::new();
    for note in notes {
        match note {
            Note::Rule { pattern, wrote } => {
                let id = rule_id(&pattern);
                patterns.insert(id.clone(), pattern);
                if text.contains(&wrote) {
                    p.templates.insert(id);
                } else {
                    unsure.insert(id);
                }
            }
            Note::Corpus { from, wrote, .. } => {
                if text.contains(&wrote) {
                    p.corpus_lines += 1;
                    if let Some(from) = from
                        && from != name
                    {
                        p.derived_from.insert(from);
                    }
                }
            }
        }
    }
    for id in unsure {
        if !p.templates.contains(&id) {
            p.templates.insert(format!("{id}?"));
        }
    }
    (p, patterns)
}

/// The provenance index: the cards and the rules, by name and id.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Index {
    pub cards: BTreeMap<String, Provenance>,
    /// Each rule id's pattern, those of rules since changed or removed
    /// included: a card's row names the rule as it was.
    pub patterns: BTreeMap<String, String>,
}

/// The index's directory in a repository.
pub fn dir(repo: &Path) -> PathBuf {
    repo.join("data/provenance")
}

const CARDS_FILE: &str = "template-authored.tsv";
const RULES_FILE: &str = "templates.tsv";
const CARDS_HEAD: &str = "# Template-authored cards and what each was written with. Generated by\n\
    # `aky-cards author --write` and `aky-cards provenance --backfill`; do\n\
    # not edit. See scripts/coverage/README.md.\n\
    name\tmethod\ttemplates\tcorpus_lines\tderived_from\n";
const RULES_HEAD: &str = "# The author's sentence rules by id (`template-authored.tsv`). Generated;\n\
    # do not edit.\n\
    id\tpattern\n";

/// A field without the characters that would break a row.
fn field(s: &str) -> String {
    s.replace(['\t', '\n'], " ")
}

impl Index {
    /// Read the index under `dir`; empty if there is none.
    pub fn read(dir: &Path) -> Result<Self> {
        let mut index = Self::default();
        let rows = |file: &str| -> Result<Vec<Vec<String>>> {
            let path = dir.join(file);
            let Ok(text) = std::fs::read_to_string(&path) else {
                return Ok(Vec::new());
            };
            Ok(text
                .lines()
                .filter(|l| !l.starts_with('#') && !l.is_empty())
                .skip(1)
                .map(|l| l.split('\t').map(str::to_string).collect())
                .collect())
        };
        for row in rows(CARDS_FILE)? {
            let [name, method, templates, corpus_lines, derived] = row.as_slice() else {
                anyhow::bail!("{CARDS_FILE}: a row of {} fields, want 5", row.len());
            };
            let list = |s: &str, sep: &str| -> BTreeSet<String> {
                s.split(sep)
                    .filter(|x| !x.is_empty())
                    .map(str::to_string)
                    .collect()
            };
            index.cards.insert(
                name.clone(),
                Provenance {
                    method: method.clone(),
                    templates: list(templates, ","),
                    derived_from: list(derived, "; "),
                    corpus_lines: corpus_lines
                        .parse()
                        .with_context(|| format!("{CARDS_FILE}: {name}: corpus_lines"))?,
                },
            );
        }
        for row in rows(RULES_FILE)? {
            let [id, pattern] = row.as_slice() else {
                anyhow::bail!("{RULES_FILE}: a row of {} fields, want 2", row.len());
            };
            index.patterns.insert(id.clone(), pattern.clone());
        }
        Ok(index)
    }

    /// Write the index under `dir`, rows in order.
    pub fn write(&self, dir: &Path) -> Result<()> {
        let mut cards = String::from(CARDS_HEAD);
        for (name, p) in &self.cards {
            let templates: Vec<&str> = p.templates.iter().map(String::as_str).collect();
            let derived: Vec<String> = p.derived_from.iter().map(|d| field(d)).collect();
            let _ = writeln!(
                cards,
                "{}\t{}\t{}\t{}\t{}",
                field(name),
                field(&p.method),
                templates.join(","),
                p.corpus_lines,
                derived.join("; ")
            );
        }
        let mut rules = String::from(RULES_HEAD);
        for (id, pattern) in &self.patterns {
            let _ = writeln!(rules, "{id}\t{}", field(pattern));
        }
        cache::write_atomic(&dir.join(CARDS_FILE), cards.as_bytes())?;
        cache::write_atomic(&dir.join(RULES_FILE), rules.as_bytes())?;
        Ok(())
    }

    /// The ids of the rules `query` names: an id, or a part of a pattern.
    pub fn rules_matching(&self, query: &str) -> BTreeSet<String> {
        self.patterns
            .iter()
            .filter(|(id, pattern)| *id == query || pattern.contains(query))
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// The cards written with any of the rules `ids` (a discarded attempt
    /// counts: the row's `id?`), or from any of the cards `from`.
    pub fn related(&self, ids: &BTreeSet<String>, from: &[String]) -> BTreeSet<String> {
        self.cards
            .iter()
            .filter(|(_, p)| {
                p.templates
                    .iter()
                    .any(|t| ids.contains(t.trim_end_matches('?')))
                    || from.iter().any(|f| p.derived_from.contains(f))
            })
            .map(|(name, _)| name.clone())
            .collect()
    }
}

/// The snapshot's record of each corpus card, by name.
pub(crate) fn records(
    data: &DataDir,
    cards: &[&Card],
) -> Result<HashMap<String, crate::scryfall::Card>> {
    let ids: Vec<&str> = cards
        .iter()
        .filter_map(|c| c.oracle_id.as_deref())
        .collect();
    let by_id = gate::oracle_records(data, &ids).context("reading the Scryfall snapshot")?;
    Ok(cards
        .iter()
        .filter_map(|c| Some((c.name.clone(), by_id.get(c.oracle_id.as_deref()?)?.clone())))
        .collect())
}

/// The text of the file that holds `name` and nothing else.
pub(crate) fn file_text<'a>(files: &HashMap<&str, &'a SourceFile>, name: &str) -> Option<&'a str> {
    let file = files.get(name)?;
    (file.heads.len() == 1).then_some(&*file.text)
}

/// The provenance of every corpus card the author writes today exactly as
/// its file reads (`template-reproducible`), with the rules' patterns.
/// The author sees the whole corpus, the card included, as it would have
/// seen the cards before it: a line no rule covers is then the card's
/// own, and is not counted as taken from another.
pub fn backfill(
    data: &DataDir,
    corpus: &[Card],
    sources: &Sources,
) -> Result<(BTreeMap<String, Provenance>, BTreeMap<String, String>)> {
    let cards: Vec<&Card> = corpus.iter().filter(|c| c.kind == Kind::Card).collect();
    let records = records(data, &cards)?;
    let files = sources.files_by_name();
    let (mut found, mut patterns) = (BTreeMap::new(), BTreeMap::new());
    for card in cards {
        let (Some(record), Some(text)) = (records.get(&card.name), file_text(&files, &card.name))
        else {
            continue;
        };
        start();
        let authored = author::author_card(record, corpus);
        let (p, rules) = finish(&card.name, text, "template-reproducible");
        if authored.is_ok_and(|a| a.text == text) {
            found.insert(card.name.clone(), p);
            patterns.extend(rules);
        }
    }
    Ok((found, patterns))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_become_a_row_and_back() {
        start();
        rule(r"^Draw (\w+) cards$", "draw 2 cards");
        rule(r"^Discarded$", "something else");
        candidate("gain 3 life", "gain 2 life");
        corpus_statement("You gain 3 life.", "gain 3 life", |st| {
            (st == "gain 2 life").then(|| "Healing Salve".to_string())
        });
        let text = "card \"X\" {\n  spell: draw 2 cards; gain 3 life\n}\n";
        let (p, patterns) = finish("X", text, "template");
        assert_eq!(p.templates.len(), 2);
        assert!(p.templates.contains(&rule_id(r"^Draw (\w+) cards$")));
        assert!(
            p.templates
                .contains(&format!("{}?", rule_id(r"^Discarded$")))
        );
        assert_eq!(p.corpus_lines, 1);
        assert!(p.derived_from.contains("Healing Salve"));
        // Nothing records once a card is finished.
        rule("^x$", "x");
        assert_eq!(finish("X", text, "template").0.templates.len(), 0);

        let mut index = Index::default();
        index.cards.insert("X".to_string(), p);
        index.patterns = patterns;
        let dir = std::env::temp_dir().join(format!("aky-provenance-{}", std::process::id()));
        index.write(&dir).expect("writes");
        let back = Index::read(&dir).expect("reads");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(back, index);
        let ids = back.rules_matching("Draw (");
        assert_eq!(ids.len(), 1);
        assert_eq!(back.related(&ids, &[]).len(), 1);
        assert_eq!(
            back.related(&BTreeSet::new(), &["Healing Salve".to_string()])
                .len(),
            1
        );
    }
}
