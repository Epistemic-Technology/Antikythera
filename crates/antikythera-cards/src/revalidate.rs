//! Revalidating the cards related to a template (`aky-cards revalidate`):
//! choose them from the provenance index or by a statement they hold,
//! write each again with the author as it is now, and run the scenarios
//! that name them. The gate over the chosen cards is `check::Session`'s.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use antikythera_dsl::ast::{Card, Kind};
use anyhow::Result;
use serde::Serialize;

use crate::provenance::{file_text, records};
use crate::sources::{HeadKind, Sources};
use crate::{DataDir, author};

/// The cards any of whose file's lines matches one of `patterns`: every
/// card of such a file.
pub fn with_statement(sources: &Sources, patterns: &[regex::Regex]) -> BTreeSet<String> {
    sources
        .files
        .iter()
        .filter(|f| {
            f.text
                .lines()
                .any(|l| patterns.iter().any(|p| p.is_match(l)))
        })
        .flat_map(|f| &f.heads)
        .filter(|(k, _)| *k == HeadKind::Card)
        .map(|(_, n)| n.clone())
        .collect()
}

/// What the author makes of a card it wrote before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Reauthored {
    /// The file the card has.
    Same,
    /// Another file: the templates have changed what they write.
    Changed { text: String },
    /// Nothing: the templates no longer cover the card.
    NotAuthored { reason: String },
}

/// Write each of `names` again as the author does now, against the corpus
/// without them (a card is not its own example), and compare with its
/// file.
pub fn reauthor(
    data: &DataDir,
    corpus: &[Card],
    sources: &Sources,
    names: &BTreeSet<String>,
) -> Result<BTreeMap<String, Reauthored>> {
    let chosen: Vec<&Card> = corpus
        .iter()
        .filter(|c| c.kind == Kind::Card && names.contains(&c.name))
        .collect();
    let records = records(data, &chosen)?;
    let rest: Vec<Card> = corpus
        .iter()
        .filter(|c| !names.contains(&c.name))
        .cloned()
        .collect();
    let files = sources.files_by_name();
    let mut out = BTreeMap::new();
    for card in chosen {
        let Some(record) = records.get(&card.name) else {
            continue;
        };
        let result = match author::author_card(record, &rest) {
            Ok(a) if file_text(&files, &card.name) == Some(a.text.as_str()) => Reauthored::Same,
            Ok(a) => Reauthored::Changed { text: a.text },
            Err(skip) => Reauthored::NotAuthored {
                reason: skip.to_string(),
            },
        };
        out.insert(card.name.clone(), result);
    }
    Ok(out)
}

/// How the scenarios naming the chosen cards ran.
#[derive(Debug, Default, Serialize)]
pub struct Scenarios {
    pub files: usize,
    pub passed: usize,
    pub skipped: usize,
    /// Each failure: the file, the scenario, and what went wrong.
    pub failed: Vec<(String, String, String)>,
}

/// The scenario files under `dir` that name any of `names` in quotes.
pub fn scenario_files(dir: &Path, names: &BTreeSet<String>) -> Vec<PathBuf> {
    antikythera_scenario::find_files(dir)
        .into_iter()
        .filter(|p| {
            std::fs::read_to_string(p).is_ok_and(|text| {
                text.split('"')
                    .skip(1)
                    .step_by(2)
                    .any(|quoted| names.contains(quoted))
            })
        })
        .collect()
}

/// Run every scenario of `files`.
pub fn run_scenarios(pool: &Arc<antikythera_core::card::CardPool>, files: &[PathBuf]) -> Scenarios {
    let mut out = Scenarios {
        files: files.len(),
        ..Scenarios::default()
    };
    for path in files {
        let file = path.display().to_string();
        let parsed = std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|text| antikythera_scenario::parse(&text).map_err(|e| e.to_string()));
        let scenarios = match parsed {
            Ok(s) => s,
            Err(e) => {
                out.failed.push((file, String::new(), e));
                continue;
            }
        };
        for sc in &scenarios {
            let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                antikythera_scenario::run(pool, sc)
            }));
            match run {
                Ok(r) if r.skipped.is_some() => out.skipped += 1,
                Ok(r) => match r.failure {
                    None => out.passed += 1,
                    Some(f) => out.failed.push((
                        file.clone(),
                        r.name,
                        format!("line {}: {}", f.line, f.message),
                    )),
                },
                Err(_) => {
                    out.failed
                        .push((file.clone(), sc.name.clone(), "engine panic".to_string()));
                }
            }
        }
    }
    out
}
