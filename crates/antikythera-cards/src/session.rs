//! The quick check of a few cards (`aky-cards check`).
//!
//! `aky-cards gate` reads every card file, compiles them all and compares
//! the cards asked for: the check of record, and seconds of work for one
//! card. A `Session` reads the same files but parses and compiles only
//! the cards asked for and the tokens and emblems (`sources`), then runs
//! the same comparison (`check::report`). It keeps the files between
//! requests and reads again only those that changed.

use std::collections::HashSet;

use anyhow::Result;

use crate::DataDir;
use crate::check::{self, Diagnostic, Report};
use crate::sources::{self, SourceFile, Sources};

/// What to check in one request.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Request {
    /// Cards by name, as the card files define them now.
    pub names: Vec<String>,
    /// Card files outside the card directories (drafts): every card each
    /// declares is checked, and its definitions come before any other of
    /// the same name.
    pub paths: Vec<String>,
    /// A card file's text, given directly; checked as `paths` are.
    pub text: Option<String>,
    /// Every card in the files (parses and compiles them all).
    pub all: bool,
    /// List this many corpus cards of similar Oracle text with each card
    /// that fails.
    pub similar: usize,
}

/// The card files and the Oracle index, kept between checks.
pub struct Session {
    data: DataDir,
    sources: Sources,
    /// The token and emblem files, parsed.
    parsed: sources::Parsed,
}

impl Session {
    pub fn new(data: &DataDir) -> Self {
        Self {
            data: data.clone(),
            sources: Sources::read(),
            parsed: sources::Parsed::default(),
        }
    }

    /// Check what `request` names against the files as they are now.
    pub fn check(&mut self, request: &Request) -> Result<(Report, Vec<Diagnostic>)> {
        self.sources.refresh();
        let mut given = Vec::new();
        for path in &request.paths {
            let text = std::fs::read_to_string(path)
                .map_err(|e| anyhow::anyhow!("reading {path}: {e}"))?;
            given.push(SourceFile::given(path.clone(), text));
        }
        if let Some(text) = &request.text {
            given.push(SourceFile::given("<text>", text.clone()));
        }
        let mut names = request.names.clone();
        for f in &given {
            let declared: Vec<&String> = f
                .heads
                .iter()
                .filter(|(k, _)| *k == sources::HeadKind::Card)
                .map(|(_, n)| n)
                .collect();
            anyhow::ensure!(
                !declared.is_empty(),
                "{}: no `card \"...\"` line to check",
                f.path
            );
            names.extend(declared.into_iter().cloned());
        }
        let mut seen = HashSet::new();
        names.retain(|n| seen.insert(n.clone()));
        let files = if request.all {
            self.sources.all(&given)
        } else {
            anyhow::ensure!(!names.is_empty(), "nothing to check: name a card or a file");
            self.sources.select(&given, &names)
        };
        let lenient = self.sources.lenient() || !given.is_empty();
        let loaded = if request.all {
            sources::load(&files, lenient)?
        } else {
            sources::load_with(&files, lenient, &mut self.parsed)?
        };
        let mut report = check::report(&self.data, loaded.cards, &loaded.skipped, &names)?;
        report.paths = loaded.paths;
        report.strict = true;
        let mut results = report.diagnostics();
        if request.similar > 0 && results.iter().any(|d| !d.ok) {
            // Built from the files as they are now; the cache makes that
            // the cost of the files that changed.
            let index = crate::similar::Index::build(&self.data, &self.sources)?;
            let failing: Vec<String> = results
                .iter()
                .filter(|d| !d.ok && d.oracle.is_none())
                .map(|d| d.name.clone())
                .collect();
            let records = crate::llm::records(&self.data, &failing).unwrap_or_default();
            for d in results.iter_mut().filter(|d| !d.ok) {
                let oracle = match (&d.oracle, records.get(&d.name)) {
                    (Some(text), _) => text.clone(),
                    (None, Some(record)) => crate::llm::oracle_text(record),
                    (None, None) => continue,
                };
                d.similar = index
                    .closest(&oracle, request.similar + 1)
                    .into_iter()
                    .filter(|n| **n != d.name)
                    .take(request.similar)
                    .cloned()
                    .collect();
            }
        }
        Ok((report, results))
    }

    /// Answer requests from `input`, one JSON object a line, each with one
    /// line of JSON on `output`: the report (`Report::to_json`), or
    /// `{"ok": false, "error": "..."}` for a request that can't be read
    /// or run.
    pub fn serve(
        &mut self,
        input: impl std::io::BufRead,
        mut output: impl std::io::Write,
    ) -> Result<()> {
        for line in input.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let answer = serde_json::from_str::<Request>(&line)
                .map_err(anyhow::Error::from)
                .and_then(|request| self.check(&request))
                .map_or_else(
                    |e| serde_json::json!({"ok": false, "error": format!("{e:#}")}),
                    |(report, results)| report.json_with(&results),
                );
            writeln!(output, "{answer}")?;
            output.flush()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;
    use crate::check::FailureKind;

    const ID: &str = "00000000-0000-0000-0000-000000000000";

    /// A session over a snapshot of one card, "Text Draft".
    fn session(name: &str) -> (Session, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("aky-session-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = DataDir::new(root.join("data"));
        std::fs::create_dir_all(data.scryfall()).expect("a directory");
        let file = std::fs::File::create(data.scryfall_bulk("oracle_cards")).expect("a file");
        let mut out = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
        writeln!(
            out,
            r#"{{"object":"card","oracle_id":"{ID}","name":"Text Draft","layout":"normal","mana_cost":"{{R}}","type_line":"Instant","oracle_text":"Text Draft deals 3 damage to any target."}}"#
        )
        .expect("a line");
        out.finish().expect("a gzip stream");
        (Session::new(&data), root)
    }

    fn draft(damage: u32) -> String {
        format!(
            "card \"Text Draft\" {{\n  oracle_id {ID}\n  cost {{R}}\n  type Instant\n  \
             spell: deal {damage} damage to any target\n}}\n"
        )
    }

    fn result<'a>(results: &'a [Diagnostic], name: &str) -> &'a Diagnostic {
        let mut found = results.iter().filter(|d| d.name == name);
        let first = found
            .next()
            .unwrap_or_else(|| panic!("no result for {name}"));
        assert!(found.next().is_none(), "two results for {name}");
        first
    }

    #[test]
    fn every_requested_card_gets_one_result() {
        let (mut session, root) = session("results");
        let bad = root.join("bad.card");
        std::fs::write(&bad, "card \"Broken Draft\" {\n  @@@\n").expect("a file");
        let request = Request {
            names: vec!["No Such Card".to_string(), "No Such Card".to_string()],
            paths: vec![bad.display().to_string()],
            text: Some(draft(3)),
            ..Request::default()
        };
        let (report, results) = session.check(&request).expect("a report");
        assert!(!report.ok());
        assert_eq!(results.len(), 3);
        assert_eq!(result(&results, "No Such Card").kind, FailureKind::Absent);
        let broken = result(&results, "Broken Draft");
        assert_eq!(broken.kind, FailureKind::ParseError);
        assert_eq!(broken.line, Some(2));
        assert_eq!(
            broken.source.as_deref(),
            Some(bad.display().to_string().as_str())
        );
        let good = result(&results, "Text Draft");
        assert_eq!(good.kind, FailureKind::Match);
        assert!(good.ok);
        assert_eq!(good.source.as_deref(), Some("<text>"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_mismatch_says_where() {
        let (mut session, root) = session("mismatch");
        let path = root.join("text-draft.card");
        std::fs::write(&path, draft(2)).expect("a file");
        let request = Request {
            paths: vec![path.display().to_string()],
            ..Request::default()
        };
        let (report, results) = session.check(&request).expect("a report");
        assert!(!report.ok());
        let d = result(&results, "Text Draft");
        assert_eq!(d.kind, FailureKind::Mismatch);
        let at = d.first_difference.as_ref().expect("a difference");
        assert_eq!(at.line, 1);
        assert_eq!(
            at.oracle.as_deref(),
            Some("Text Draft deals 3 damage to any target.")
        );
        // The same session sees the file once it is fixed.
        std::fs::write(&path, draft(3)).expect("a file");
        let (report, results) = session.check(&request).expect("a report");
        assert!(report.ok());
        assert_eq!(result(&results, "Text Draft").kind, FailureKind::Match);
        // And answers requests as lines of JSON.
        let input = format!(
            "{}\n\nnot json\n",
            serde_json::json!({"paths": [path.display().to_string()]})
        );
        let mut output = Vec::new();
        session
            .serve(input.as_bytes(), &mut output)
            .expect("answers");
        let lines: Vec<serde_json::Value> = String::from_utf8(output)
            .expect("text")
            .lines()
            .map(|l| serde_json::from_str(l).expect("JSON"))
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["ok"], true);
        assert_eq!(lines[0]["results"][0]["kind"], "match");
        assert_eq!(lines[1]["ok"], false);
        assert!(lines[1]["error"].is_string());
        let _ = std::fs::remove_dir_all(&root);
    }
}
