//! Which cards use each mechanic, and which scenarios name those cards.
//!
//! A mechanic here is an enum variant of the card syntax tree, written
//! `Type::Variant`: `Effect::Dig`, `Trigger::Dies`, `Keyword::Flying`,
//! `Ability::Activated`. The index is read off each parsed card with
//! [`antikythera_dsl::walk`], so a variant added to the tree is indexed
//! without anything to keep in step, and nothing is found by searching
//! card text.
//!
//! [`Index::load`] keeps the index under `target/aky-cache`, keyed by a
//! hash of the card files, the scenario files and the running binary, so
//! asking twice costs one read.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use antikythera_dsl::ast::{Card, Kind};
use antikythera_dsl::walk::{self, Shape, Visitor};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Bumped when the stored form changes.
const FORMAT: u32 = 1;

/// A card (or token or emblem) and the mechanics its definition uses,
/// its other faces included.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardEntry {
    pub name: String,
    /// `card`, `token` or `emblem`.
    pub kind: String,
    /// Indexes into [`Index::mechanics`], ascending.
    pub mechanics: Vec<u32>,
}

/// A scenario and the indexed cards its text names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScenarioEntry {
    /// Relative to the scenario directory.
    pub file: String,
    pub line: usize,
    pub name: String,
    /// It has a `skip` line: it is parsed but doesn't run.
    pub skipped: bool,
    /// Indexes into [`Index::cards`], ascending.
    pub cards: Vec<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Index {
    /// Every mechanic some card uses, as `Type::Variant`, sorted.
    pub mechanics: Vec<String>,
    /// In the corpus's compile order.
    pub cards: Vec<CardEntry>,
    /// By file, then line.
    pub scenarios: Vec<ScenarioEntry>,
    /// Scenario files that don't parse, with the message: their
    /// scenarios are not indexed.
    pub unparsed: Vec<(String, String)>,
}

/// What a query found: the mechanics it names, the cards using any of
/// them, and the scenarios naming any of those cards.
#[derive(Clone, Debug, Serialize)]
pub struct Found<'a> {
    pub mechanics: Vec<&'a str>,
    pub cards: Vec<FoundCard<'a>>,
    pub scenarios: Vec<FoundScenario<'a>>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FoundCard<'a> {
    pub name: &'a str,
    pub kind: &'a str,
    /// Its mechanics: those asked for (a mechanic query) or all (a card
    /// query).
    pub mechanics: Vec<&'a str>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FoundScenario<'a> {
    pub file: &'a str,
    pub line: usize,
    pub name: &'a str,
    pub skipped: bool,
    /// The found cards it names.
    pub cards: Vec<&'a str>,
}

/// The `Type::Variant` of every enum variant in a card's tree.
fn mechanics_of(card: &Card) -> BTreeSet<(&'static str, &'static str)> {
    struct Variants(BTreeSet<(&'static str, &'static str)>);
    impl Visitor for Variants {
        fn enter(&mut self, ty: &'static str, variant: &'static str, shape: Shape) {
            // An `Option` is how a part is left out, not a mechanic.
            if shape != Shape::List && !variant.is_empty() && ty != "Option" {
                self.0.insert((ty, variant));
            }
        }
    }
    let mut v = Variants(BTreeSet::new());
    walk::walk(card, &mut v);
    v.0
}

/// The quoted strings of a scenario's lines, comments left out.
fn quoted<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    lines
        .iter()
        .map(|l| l.trim_start())
        .filter(|l| !l.starts_with('#') && !l.starts_with("scenario "))
        .flat_map(|l| l.split('"').skip(1).step_by(2))
        .collect()
}

/// Lowercase letters and digits only: `first strike`, `first_strike` and
/// `FirstStrike` are one word.
fn fold(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

impl Index {
    /// Index `cards` and every scenario file under `scenario_dir`.
    pub fn build(cards: &[Card], scenario_dir: &Path) -> Result<Self> {
        let files = scenario_files(scenario_dir)?;
        Ok(Self::from_parts(cards, &files))
    }

    /// The index of `cards` and the scenario `files` (relative path,
    /// text).
    pub fn from_parts(cards: &[Card], files: &[(String, String)]) -> Self {
        let per_card: Vec<_> = cards.iter().map(mechanics_of).collect();
        let mut out = Index::default();
        let names: BTreeSet<String> = per_card
            .iter()
            .flatten()
            .map(|(t, v)| format!("{t}::{v}"))
            .collect();
        out.mechanics = names.into_iter().collect();
        let ids: HashMap<&str, u32> = out.mechanics.iter().map(String::as_str).zip(0..).collect();
        for (card, mechanics) in cards.iter().zip(&per_card) {
            let mut m: Vec<u32> = mechanics
                .iter()
                .map(|(t, v)| ids[format!("{t}::{v}").as_str()])
                .collect();
            m.sort_unstable();
            out.cards.push(CardEntry {
                name: card.name.clone(),
                kind: match card.kind {
                    Kind::Card => "card",
                    Kind::Token => "token",
                    Kind::Emblem => "emblem",
                }
                .to_string(),
                mechanics: m,
            });
        }
        let by_name: HashMap<&str, u32> =
            out.cards.iter().map(|c| c.name.as_str()).zip(0..).collect();
        for (file, text) in files {
            let parsed = match antikythera_scenario::parse(text) {
                Ok(p) => p,
                Err(e) => {
                    out.unparsed
                        .push((file.clone(), format!("line {}: {}", e.line, e.message)));
                    continue;
                }
            };
            let lines: Vec<&str> = text.lines().collect();
            for (i, sc) in parsed.iter().enumerate() {
                let end = parsed.get(i + 1).map_or(lines.len(), |n| n.line - 1);
                let in_text: BTreeSet<u32> = quoted(&lines[sc.line - 1..end])
                    .into_iter()
                    .filter_map(|q| by_name.get(q).copied())
                    .collect();
                out.scenarios.push(ScenarioEntry {
                    file: file.clone(),
                    line: sc.line,
                    name: sc.name.clone(),
                    skipped: sc.skip.is_some(),
                    cards: in_text.into_iter().collect(),
                });
            }
        }
        out
    }

    /// The index of the built-in corpus (or `MTG_CARDS_DIR`) and the
    /// scenarios under `scenario_dir`, from `cache_dir` if it was built
    /// from the same inputs by this binary; else built now and written
    /// there. No cache directory: always built.
    pub fn load(scenario_dir: &Path, cache_dir: Option<&Path>) -> Result<Self> {
        let files = scenario_files(scenario_dir)?;
        let cached = cache_dir.map(|d| d.join(format!("mechanics-{}.json", input_hash(&files))));
        if let Some(path) = &cached
            && let Ok(text) = std::fs::read_to_string(path)
            && let Ok(index) = serde_json::from_str(&text)
        {
            return Ok(index);
        }
        let cards = antikythera_dsl::builtin_cards()?;
        let index = Self::from_parts(&cards, &files);
        if let (Some(dir), Some(path)) = (cache_dir, &cached) {
            // A cache that can't be written costs time, not correctness.
            if std::fs::create_dir_all(dir).is_ok() {
                for old in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                    let name = old.file_name();
                    let name = name.to_string_lossy();
                    if name.starts_with("mechanics-") && name.ends_with(".json") {
                        let _ = std::fs::remove_file(old.path());
                    }
                }
                let part = path.with_extension("part");
                if std::fs::write(&part, serde_json::to_string(&index)?).is_ok() {
                    let _ = std::fs::rename(&part, path);
                }
            }
        }
        Ok(index)
    }

    /// The mechanics a query names: `Type::Variant`, a variant's name
    /// alone (in whatever types have one), or a type's name (all its
    /// variants). Case, spaces, hyphens and underscores don't matter, so
    /// a DSL keyword finds its variant (`first strike`:
    /// `Keyword::FirstStrike`).
    pub fn resolve(&self, query: &str) -> Vec<usize> {
        let (ty, variant) = match query.split_once("::") {
            Some((t, v)) => (Some(fold(t)), fold(v)),
            None => (None, fold(query)),
        };
        let mut out = Vec::new();
        for (i, m) in self.mechanics.iter().enumerate() {
            let (t, v) = m.split_once("::").unwrap_or((m, ""));
            let hit = match &ty {
                Some(ty) => *ty == fold(t) && (variant.is_empty() || variant == fold(v)),
                None => variant == fold(v) || variant == fold(t),
            };
            if hit {
                out.push(i);
            }
        }
        out
    }

    /// Mechanics whose name contains the query, for a query that names
    /// none.
    pub fn suggestions(&self, query: &str) -> Vec<&str> {
        let q = fold(query.rsplit("::").next().unwrap_or(query));
        self.mechanics
            .iter()
            .filter(|m| !q.is_empty() && fold(m).contains(&q))
            .map(String::as_str)
            .collect()
    }

    /// How many cards use each mechanic, in the mechanics' order.
    pub fn counts(&self) -> Vec<(&str, usize)> {
        let mut n = vec![0usize; self.mechanics.len()];
        for c in &self.cards {
            for m in &c.mechanics {
                n[*m as usize] += 1;
            }
        }
        self.mechanics.iter().map(String::as_str).zip(n).collect()
    }

    /// The cards using any of `mechanics` ([`Index::resolve`]), and the
    /// scenarios naming any of them.
    pub fn using(&self, mechanics: &[usize]) -> Found<'_> {
        let wanted: BTreeSet<u32> = mechanics
            .iter()
            .filter_map(|m| u32::try_from(*m).ok())
            .collect();
        let cards: BTreeMap<u32, Vec<u32>> = (0..)
            .zip(&self.cards)
            .filter_map(|(i, c)| {
                let hit: Vec<u32> = c
                    .mechanics
                    .iter()
                    .copied()
                    .filter(|m| wanted.contains(m))
                    .collect();
                (!hit.is_empty()).then_some((i, hit))
            })
            .collect();
        self.found(&wanted.into_iter().collect::<Vec<_>>(), &cards)
    }

    /// A card by name (case doesn't matter), with all its mechanics and
    /// the scenarios naming it.
    pub fn card(&self, name: &str) -> Option<Found<'_>> {
        let (i, c) = (0..)
            .zip(&self.cards)
            .find(|(_, c)| c.name == name)
            .or_else(|| {
                (0..)
                    .zip(&self.cards)
                    .find(|(_, c)| c.name.eq_ignore_ascii_case(name))
            })?;
        let cards = BTreeMap::from([(i, c.mechanics.clone())]);
        Some(self.found(&c.mechanics, &cards))
    }

    fn found(&self, mechanics: &[u32], cards: &BTreeMap<u32, Vec<u32>>) -> Found<'_> {
        let name = |m: &u32| self.mechanics[*m as usize].as_str();
        Found {
            mechanics: mechanics.iter().map(name).collect(),
            cards: cards
                .iter()
                .map(|(i, m)| {
                    let c = &self.cards[*i as usize];
                    FoundCard {
                        name: &c.name,
                        kind: &c.kind,
                        mechanics: m.iter().map(name).collect(),
                    }
                })
                .collect(),
            scenarios: self
                .scenarios
                .iter()
                .filter_map(|s| {
                    let named: Vec<&str> = s
                        .cards
                        .iter()
                        .filter(|c| cards.contains_key(c))
                        .map(|c| self.cards[*c as usize].name.as_str())
                        .collect();
                    (!named.is_empty()).then_some(FoundScenario {
                        file: &s.file,
                        line: s.line,
                        name: &s.name,
                        skipped: s.skipped,
                        cards: named,
                    })
                })
                .collect(),
        }
    }
}

impl Found<'_> {
    /// The scenario files to run for what was found, sorted, without
    /// those whose every scenario found is skipped.
    pub fn files(&self) -> Vec<&str> {
        let files: BTreeSet<&str> = self
            .scenarios
            .iter()
            .filter(|s| !s.skipped)
            .map(|s| s.file)
            .collect();
        files.into_iter().collect()
    }
}

/// Where [`Index::load`] keeps the index unless told otherwise: under the
/// repository's (git-ignored) `target/`.
pub fn default_cache_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/aky-cache")
}

/// Every scenario file under `dir`: (path relative to it, text), sorted.
fn scenario_files(dir: &Path) -> Result<Vec<(String, String)>> {
    antikythera_scenario::find_files(dir)
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path)
                .with_context(|| format!("reading {}", path.display()))?;
            let rel = path.strip_prefix(dir).unwrap_or(&path);
            Ok((rel.display().to_string(), text))
        })
        .collect()
}

/// A hash of everything the index is built from: the card files, the
/// scenario files, and the binary (whose parser decides what a card file
/// means).
fn input_hash(scenarios: &[(String, String)]) -> String {
    let mut h = Sha256::new();
    let mut part = |bytes: &[u8]| {
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    };
    part(&FORMAT.to_le_bytes());
    let exe = std::env::current_exe()
        .and_then(std::fs::metadata)
        .map(|m| format!("{} {:?}", m.len(), m.modified().ok()))
        .unwrap_or_default();
    part(exe.as_bytes());
    for (path, text) in antikythera_dsl::card_files() {
        part(path.as_bytes());
        part(text.as_bytes());
    }
    part(b"scenarios");
    for (path, text) in scenarios {
        part(path.as_bytes());
        part(text.as_bytes());
    }
    hex::encode(h.finalize())[..32].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> Index {
        let cards = antikythera_dsl::parse(
            r#"
card "Test Bolt" {
  cost {R}
  type Instant
  spell: deal 3 damage to any target
}
card "Test Flier" {
  cost {1}{W}
  type Creature — Bird
  pt 1/1
  keywords flying, first strike
}
"#,
        )
        .unwrap();
        let scenario = r#"scenario "bolt the bird" {
  battlefield B: "Test Flier"
  hand A: "Test Bolt"
}

scenario "later" {
  skip "known issue: none"
  # "Test Bolt" in a comment names nothing
  battlefield A: "Test Flier", "No Such Card"
}
"#;
        Index::from_parts(&cards, &[("t/one.scn".to_string(), scenario.to_string())])
    }

    #[test]
    fn a_mechanic_finds_its_cards_and_their_scenarios() {
        let index = index();
        assert!(index.unparsed.is_empty(), "{:?}", index.unparsed);
        let m = index.resolve("Effect::DealDamage");
        assert_eq!(m.len(), 1);
        let found = index.using(&m);
        assert_eq!(found.mechanics, ["Effect::DealDamage"]);
        let names: Vec<&str> = found.cards.iter().map(|c| c.name).collect();
        assert_eq!(names, ["Test Bolt"]);
        let scenarios: Vec<(&str, usize)> =
            found.scenarios.iter().map(|s| (s.name, s.line)).collect();
        assert_eq!(scenarios, [("bolt the bird", 1)]);
        assert_eq!(found.files(), ["t/one.scn"]);
    }

    #[test]
    fn a_keyword_is_found_as_the_dsl_writes_it() {
        let index = index();
        for q in ["first strike", "FirstStrike", "keyword::first_strike"] {
            let m = index.resolve(q);
            assert_eq!(m.len(), 1, "{q}");
            assert_eq!(index.mechanics[m[0]], "Keyword::FirstStrike");
        }
        let found = index.using(&index.resolve("flying"));
        let names: Vec<&str> = found.cards.iter().map(|c| c.name).collect();
        assert_eq!(names, ["Test Flier"]);
        // Both scenarios name it; one is skipped.
        assert_eq!(found.scenarios.len(), 2);
        assert!(found.scenarios[1].skipped);
        // A type's name asks for all its variants.
        assert!(index.resolve("Keyword").len() >= 2);
        assert_eq!(index.resolve("no such thing"), Vec::<usize>::new());
        assert!(
            index
                .suggestions("strike")
                .contains(&"Keyword::FirstStrike")
        );
    }

    #[test]
    fn a_card_lists_its_mechanics() {
        let index = index();
        let found = index.card("test flier").unwrap();
        assert!(found.mechanics.contains(&"Keyword::Flying"));
        assert!(found.mechanics.contains(&"Kind::Card"));
        assert!(!found.mechanics.contains(&"Effect::DealDamage"));
        assert_eq!(found.scenarios.len(), 2);
        assert!(index.card("Nobody").is_none());
    }

    #[test]
    fn the_index_survives_the_cache() {
        let index = index();
        let text = serde_json::to_string(&index).unwrap();
        assert_eq!(serde_json::from_str::<Index>(&text).unwrap(), index);
    }
}
