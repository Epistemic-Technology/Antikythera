//! Every `skip` in `scenarios/` has to say why, in one of these forms:
//!
//! - `known issue: <title>` or `<title> (KNOWN-ISSUES.md)`: the bold title of
//!   an entry in `KNOWN-ISSUES.md`;
//! - `adjudicated: <why>`: the test is wrong about the rules;
//! - `unadjudicated: <failure>`: a converted `XMage` test nobody has judged
//!   yet. Only `scenarios/xmage/` has these, and their number is fixed here.
//!
//! A skipped scenario that passes has to lose its `skip`.

use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use antikythera_dsl::builtin_pool;
use antikythera_scenario::{corpus_dir, find_files, parse, run};

/// Skips still to be judged. Lower it with each one settled. Raise it only
/// for newly converted tests, in the commit that adds them.
const UNADJUDICATED: usize = 369;

/// Whitespace runs as one space, double quotes as single (a `skip` reason
/// can't hold a double quote), and no final period.
fn normal(title: &str) -> String {
    let t = title.replace('"', "'");
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    t.trim_end_matches('.').to_string()
}

fn known_titles() -> HashSet<String> {
    let path = corpus_dir().join("../KNOWN-ISSUES.md");
    let text = std::fs::read_to_string(path).unwrap();
    text.split("\n- **")
        .skip(1)
        .filter_map(|e| Some(normal(e.split_once("**")?.0)))
        .collect()
}

#[test]
fn skips_are_accounted_for() {
    let titles = known_titles();
    let pool = Arc::new(builtin_pool());
    let (mut wrong, mut unadjudicated) = (Vec::new(), 0);
    for path in find_files(&corpus_dir()) {
        let text = std::fs::read_to_string(&path).unwrap();
        let converted = path.components().any(|c| c.as_os_str() == "xmage");
        // `corpus_passes` reports a file that doesn't parse.
        for mut sc in parse(&text).unwrap_or_default() {
            let Some(reason) = sc.skip.take() else {
                continue;
            };
            let at = format!("{}: \"{}\"", path.display(), sc.name);
            let cited = reason
                .strip_prefix("known issue: ")
                .map(|r| r.split(" (ran: ").next().unwrap_or(r))
                .or_else(|| reason.strip_suffix(" (KNOWN-ISSUES.md)"));
            if let Some(title) = cited {
                if !titles.contains(&normal(title)) {
                    wrong.push(format!("{at}: no KNOWN-ISSUES.md entry titled: {title}"));
                }
            } else if reason.starts_with("unadjudicated: ") && converted {
                unadjudicated += 1;
            } else if reason
                .strip_prefix("adjudicated: ")
                .is_none_or(|r| r.trim().is_empty())
            {
                wrong.push(format!("{at}: unexplained skip: {reason}"));
            }
            let passes = catch_unwind(AssertUnwindSafe(|| run(&pool, &sc).failure.is_none()));
            if passes.unwrap_or(false) {
                wrong.push(format!("{at}: passes now; remove its skip"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} skip(s) to fix:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert_eq!(
        unadjudicated, UNADJUDICATED,
        "the number of unadjudicated skips changed; see `UNADJUDICATED`"
    );
}
