//! The gate's verdicts as a report, for people (`print`) and for programs
//! (`to_json`): one result a requested card, each with a kind that stays
//! the same from version to version (`FailureKind`).

use std::collections::{BTreeMap, HashMap, HashSet};

use antikythera_dsl::SkippedFile;
use antikythera_dsl::ast::{Card, Kind};
use antikythera_dsl::render;
use anyhow::Result;
use serde::Serialize;

use crate::DataDir;
use crate::gate::{self, Row, Status};

/// What became of one card, as a word that stays the same from version to
/// version: programs branch on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    /// The rendered text is the Oracle text.
    Match,
    /// The text differs and the card says why (`oracle_mismatch`).
    Allowed,
    /// The rendered text differs from the Oracle text.
    Mismatch,
    /// The cost, type line, power and toughness, loyalty or defense
    /// differs from the snapshot's.
    HeaderMismatch,
    /// The card parses and doesn't compile.
    CompileError,
    /// The file declaring the card doesn't parse.
    ParseError,
    /// No file read defines a card of this name.
    Absent,
    /// The card's `oracle_id` is not in the snapshot.
    NotInSnapshot,
    /// Nothing to compare: a token, an emblem, or a card with no
    /// `oracle_id`.
    NotChecked,
    /// A compile error naming no definition that was read (a token a card
    /// names and nothing defines).
    UnresolvedDefinition,
}

impl FailureKind {
    /// The word in the JSON output.
    pub fn word(self) -> &'static str {
        match self {
            Self::Match => "match",
            Self::Allowed => "allowed",
            Self::Mismatch => "mismatch",
            Self::HeaderMismatch => "header_mismatch",
            Self::CompileError => "compile_error",
            Self::ParseError => "parse_error",
            Self::Absent => "absent",
            Self::NotInSnapshot => "not_in_snapshot",
            Self::NotChecked => "not_checked",
            Self::UnresolvedDefinition => "unresolved_definition",
        }
    }
}

/// The first line at which the rendered text and the Oracle text part.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Difference {
    /// The line's number, from 1.
    pub line: usize,
    /// The rendered line; `None` where the rendered text has ended.
    pub rendered: Option<String>,
    /// The Oracle line; `None` where the Oracle text has ended.
    pub oracle: Option<String>,
}

/// One card's result, for a program.
#[derive(Debug, Clone, Serialize)]
pub struct Diagnostic {
    pub name: String,
    pub kind: FailureKind,
    /// Whether this result lets the run succeed.
    pub ok: bool,
    /// The file the definition that was checked is in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The parser's or compiler's message, the header fields that differ,
    /// or the card's stated reason for an allowed mismatch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The line of the file a parse error is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rendered: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oracle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_difference: Option<Difference>,
    /// Corpus cards whose Oracle text is closest to this card's, as
    /// examples of the wording (`check --similar`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub similar: Vec<String>,
}

/// A requested card the rows can't vouch for.
#[derive(Debug, Clone)]
pub struct Unchecked {
    pub name: String,
    /// The file declaring it that doesn't parse; `None` when no file
    /// defines the card.
    pub skipped: Option<SkippedFile>,
}

impl Unchecked {
    /// The line the gate prints after `UNCHECKED`.
    pub fn line(&self) -> String {
        match &self.skipped {
            Some(s) => format!("{}: {} doesn't parse: {}", self.name, s.path, s.message),
            None => format!("{}: no card of this name in the corpus", self.name),
        }
    }
}

/// The gate's findings on a set of definitions.
#[derive(Debug, Default)]
pub struct Report {
    /// The names asked for; empty for every card.
    pub names: Vec<String>,
    pub rows: Vec<Row>,
    /// Compile errors naming no definition that was read.
    pub stray: Vec<antikythera_dsl::CompileError>,
    pub unchecked: Vec<Unchecked>,
    /// The file each definition was read from, where known.
    pub paths: HashMap<String, String>,
    /// A requested card with nothing to compare against fails (`check`);
    /// the gate has always let it pass.
    pub strict: bool,
}

/// The gate's word for a status in its table of counts.
fn count_key(status: &Status) -> &'static str {
    match status {
        Status::Match => "match",
        Status::Allowed(_) => "allowed",
        Status::Mismatch => "MISMATCH",
        Status::Skipped => "skipped",
        Status::NotInSnapshot => "NOT IN SNAPSHOT",
        Status::HeaderMismatch(_) => "HEADER",
        Status::CompileError(_) => "COMPILE ERROR",
    }
}

fn kind_of(status: &Status) -> FailureKind {
    match status {
        Status::Match => FailureKind::Match,
        Status::Allowed(_) => FailureKind::Allowed,
        Status::Mismatch => FailureKind::Mismatch,
        Status::Skipped => FailureKind::NotChecked,
        Status::NotInSnapshot => FailureKind::NotInSnapshot,
        Status::HeaderMismatch(_) => FailureKind::HeaderMismatch,
        Status::CompileError(_) => FailureKind::CompileError,
    }
}

/// The first line at which two texts part, if they do.
pub fn first_difference(rendered: &str, oracle: &str) -> Option<Difference> {
    let (mut ours, mut theirs) = (rendered.lines(), oracle.lines());
    let mut line = 0;
    loop {
        line += 1;
        match (ours.next(), theirs.next()) {
            (None, None) => return None,
            (a, b) if a == b => {}
            (a, b) => {
                return Some(Difference {
                    line,
                    rendered: a.map(str::to_string),
                    oracle: b.map(str::to_string),
                });
            }
        }
    }
}

/// Run the gate over definitions already read: `cards` in compile order,
/// with the files skipped in reading them. With `names`, only those cards
/// are compared (the tokens and emblems stay: cards that create them
/// render their descriptions from them).
pub fn report(
    data: &DataDir,
    cards: Vec<Card>,
    skipped: &[SkippedFile],
    names: &[String],
) -> Result<Report> {
    let unchecked = names
        .iter()
        .filter_map(|n| {
            if let Some(s) = skipped.iter().find(|s| s.names.contains(n)) {
                Some(Unchecked {
                    name: n.clone(),
                    skipped: Some(s.clone()),
                })
            } else if cards.iter().any(|c| c.kind == Kind::Card && c.name == *n) {
                None
            } else {
                Some(Unchecked {
                    name: n.clone(),
                    skipped: None,
                })
            }
        })
        .collect();
    // A card that parses but doesn't compile (an unknown token, a form the
    // compiler refuses) breaks every game and scenario, or is skipped when
    // the cards are read at run time: each one fails the gate whatever it
    // renders.
    let compile_errors = antikythera_dsl::compile::compile_errors(&cards);
    let known: HashSet<&str> = cards.iter().map(|c| c.name.as_str()).collect();
    // An error naming no card in the corpus (a token a card names but
    // nobody defines).
    let stray = compile_errors
        .iter()
        .filter(|e| !known.contains(e.card.as_str()))
        .cloned()
        .collect();
    drop(known);
    let errors: HashMap<&str, &str> = compile_errors
        .iter()
        .map(|e| (e.card.as_str(), e.message.as_str()))
        .collect();
    let cards: Vec<Card> = if names.is_empty() {
        cards
    } else {
        cards
            .into_iter()
            .filter(|c| c.kind != Kind::Card || names.iter().any(|n| n == &c.name))
            .collect()
    };
    let rows = gate::run(data, &cards, &errors)?;
    Ok(Report {
        names: names.to_vec(),
        rows,
        stray,
        unchecked,
        paths: HashMap::new(),
        strict: false,
    })
}

impl Report {
    /// How many rows have each status, under the gate's words.
    pub fn counts(&self) -> BTreeMap<&'static str, usize> {
        let mut counts = BTreeMap::new();
        for r in &self.rows {
            *counts.entry(count_key(&r.status)).or_insert(0usize) += 1;
        }
        counts
    }

    fn requested(&self, name: &str) -> bool {
        self.names.iter().any(|n| n == name)
    }

    /// Whether a row lets the run succeed.
    fn row_ok(&self, row: &Row) -> bool {
        match row.status {
            Status::Match | Status::Allowed(_) => true,
            Status::Skipped => !(self.strict && self.requested(&row.name)),
            Status::Mismatch
            | Status::NotInSnapshot
            | Status::HeaderMismatch(_)
            | Status::CompileError(_) => false,
        }
    }

    /// Whether the gate passes.
    pub fn ok(&self) -> bool {
        self.unchecked.is_empty()
            && self.stray.is_empty()
            && self.rows.iter().all(|r| self.row_ok(r))
    }

    /// The gate's output: a line for each card that isn't a plain match
    /// (with `diff`, the two texts of a mismatch), the counts, and the
    /// requested cards that weren't checked.
    pub fn print(&self, diff: bool) {
        for e in &self.stray {
            println!("ERROR    {}: {}", e.card, e.message);
        }
        for r in &self.rows {
            match &r.status {
                Status::Match => {}
                Status::Skipped => {
                    if !self.row_ok(r) {
                        println!("NO ID    {}: no oracle_id to check against", r.name);
                    }
                }
                Status::Allowed(reason) => println!("allowed  {}: {reason}", r.name),
                Status::NotInSnapshot => println!("missing  {}", r.name),
                Status::HeaderMismatch(d) => println!("header   {}: {d}", r.name),
                Status::CompileError(e) => println!("ERROR    {}: {e}", r.name),
                Status::Mismatch => {
                    println!("MISMATCH {}", r.name);
                    if diff {
                        println!("  rendered:\n    {}", r.rendered.replace('\n', "\n    "));
                        println!(
                            "  oracle:\n    {}",
                            r.oracle.as_deref().unwrap_or("").replace('\n', "\n    ")
                        );
                    }
                }
            }
        }
        println!();
        for (k, n) in &self.counts() {
            println!("{k:<16}{n:>6}");
        }
        for u in &self.unchecked {
            println!("UNCHECKED {}", u.line());
        }
    }

    fn row_diagnostic(&self, row: &Row) -> Diagnostic {
        let kind = kind_of(&row.status);
        let message = match &row.status {
            Status::Allowed(m) | Status::HeaderMismatch(m) | Status::CompileError(m) => {
                Some(m.clone())
            }
            Status::Skipped if !self.row_ok(row) => {
                Some("the card has no oracle_id to check against".to_string())
            }
            _ => None,
        };
        let texts = matches!(row.status, Status::Mismatch | Status::Allowed(_));
        let first_difference = match (&row.oracle, texts) {
            (Some(oracle), true) => first_difference(&render::normalize(&row.rendered), oracle),
            _ => None,
        };
        Diagnostic {
            name: row.name.clone(),
            kind,
            ok: self.row_ok(row),
            source: self.paths.get(&row.name).cloned(),
            message,
            line: None,
            rendered: texts.then(|| row.rendered.clone()),
            oracle: if texts { row.oracle.clone() } else { None },
            first_difference,
            similar: Vec::new(),
        }
    }

    /// One result for each requested card, then one for every other card
    /// that isn't a match (tokens and emblems, which have nothing to
    /// compare, are left out), then the stray compile errors.
    ///
    /// A requested card whose file doesn't parse gets that as its result,
    /// not the verdict on an older definition of the same name.
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        let mut out = Vec::new();
        let mut done: HashSet<&str> = HashSet::new();
        for name in &self.names {
            if !done.insert(name.as_str()) {
                continue;
            }
            if let Some(u) = self.unchecked.iter().find(|u| u.name == *name) {
                let (kind, source, message, line) = match &u.skipped {
                    Some(s) => (
                        FailureKind::ParseError,
                        Some(s.path.clone()),
                        s.message.clone(),
                        parse_line(&s.message),
                    ),
                    None => (
                        FailureKind::Absent,
                        None,
                        "no card of this name in the files read".to_string(),
                        None,
                    ),
                };
                out.push(Diagnostic {
                    name: name.clone(),
                    kind,
                    ok: false,
                    source,
                    message: Some(message),
                    line,
                    rendered: None,
                    oracle: None,
                    first_difference: None,
                    similar: Vec::new(),
                });
            } else if let Some(row) = self.rows.iter().find(|r| r.name == *name) {
                out.push(self.row_diagnostic(row));
            }
        }
        for row in &self.rows {
            if !done.contains(row.name.as_str())
                && !matches!(row.status, Status::Match | Status::Skipped)
            {
                out.push(self.row_diagnostic(row));
            }
        }
        for e in &self.stray {
            out.push(Diagnostic {
                name: e.card.clone(),
                kind: FailureKind::UnresolvedDefinition,
                ok: false,
                source: None,
                message: Some(e.message.clone()),
                line: None,
                rendered: None,
                oracle: None,
                first_difference: None,
                similar: Vec::new(),
            });
        }
        out
    }

    /// The report for a program: whether the gate passes, the counts
    /// under the same words as the results' `kind`, and the results
    /// (`diagnostics`).
    pub fn to_json(&self) -> serde_json::Value {
        self.json_with(&self.diagnostics())
    }

    /// `to_json` with results the caller has added to.
    pub fn json_with(&self, results: &[Diagnostic]) -> serde_json::Value {
        let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
        for r in &self.rows {
            *counts.entry(kind_of(&r.status).word()).or_insert(0) += 1;
        }
        for u in &self.unchecked {
            let kind = if u.skipped.is_some() {
                FailureKind::ParseError
            } else {
                FailureKind::Absent
            };
            *counts.entry(kind.word()).or_insert(0) += 1;
        }
        if !self.stray.is_empty() {
            counts.insert(FailureKind::UnresolvedDefinition.word(), self.stray.len());
        }
        serde_json::json!({
            "ok": self.ok(),
            "counts": counts,
            "results": results,
        })
    }
}

/// The line number in a parse error's message ("line 4: ...").
fn parse_line(message: &str) -> Option<usize> {
    message
        .strip_prefix("line ")?
        .split_once(':')?
        .0
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_line_that_differs() {
        assert_eq!(first_difference("a\nb", "a\nb"), None);
        assert_eq!(
            first_difference("a\nb", "a\nc\nd"),
            Some(Difference {
                line: 2,
                rendered: Some("b".to_string()),
                oracle: Some("c".to_string()),
            })
        );
        assert_eq!(
            first_difference("a", "a\nb"),
            Some(Difference {
                line: 2,
                rendered: None,
                oracle: Some("b".to_string()),
            })
        );
    }

    #[test]
    fn a_parse_errors_line() {
        assert_eq!(parse_line("line 12: expected a type"), Some(12));
        assert_eq!(parse_line("expected a type"), None);
    }

    #[test]
    fn kinds_serialize_as_their_words() {
        for kind in [
            FailureKind::Match,
            FailureKind::Allowed,
            FailureKind::Mismatch,
            FailureKind::HeaderMismatch,
            FailureKind::CompileError,
            FailureKind::ParseError,
            FailureKind::Absent,
            FailureKind::NotInSnapshot,
            FailureKind::NotChecked,
            FailureKind::UnresolvedDefinition,
        ] {
            assert_eq!(
                serde_json::to_value(kind).expect("a word"),
                serde_json::Value::String(kind.word().to_string())
            );
        }
    }
}
