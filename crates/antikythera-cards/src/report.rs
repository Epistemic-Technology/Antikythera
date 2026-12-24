//! `report`: how many cards are available, what the scenarios show about
//! them, and the generated parts of `README.md`.

use std::collections::HashSet;
use std::fmt::Write as _;

use antikythera_dsl::ast::{Card, Kind};
use anyhow::{Context, Result};

use crate::DataDir;
use crate::evidence::{Corpus, Evidence};
use crate::{author, sets};

const FORMATS: &[&str] = &[
    "standard", "pauper", "pioneer", "modern", "historic", "timeless", "legacy", "vintage",
];

/// "26,130".
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "95.7%"; 100% only when nothing is missing.
#[allow(clippy::cast_precision_loss)]
fn percent(have: usize, total: usize) -> String {
    if have == total {
        return "100%".to_string();
    }
    let p = (1000.0 * have as f64 / total.max(1) as f64).round() / 10.0;
    format!("{:.1}%", p.min(99.9))
}

/// Replace the text between `<!-- generated: name -->` and
/// `<!-- end generated -->`.
fn splice(readme: &str, name: &str, body: &str) -> Result<String> {
    let open = format!("<!-- generated: {name} -->\n");
    let close = "<!-- end generated -->";
    let start = readme
        .find(&open)
        .with_context(|| format!("README.md has no `{}`", open.trim_end()))?
        + open.len();
    let end = start
        + readme[start..]
            .find(close)
            .with_context(|| format!("README.md: `{name}` has no `{close}`"))?;
    Ok(format!("{}{body}{}", &readme[..start], &readme[end..]))
}

/// What the scenarios show, as a table.
pub fn evidence_table(c: &Corpus) -> String {
    let text = c.cards.len() - c.vanilla.len();
    let mut out =
        String::from("| Best evidence in a passing scenario | Cards | |\n|---|---:|---:|\n");
    for e in Evidence::ALL {
        let what = match e {
            Evidence::Acted => {
                "Resolved as an instant or sorcery, or an ability was used, triggered or applied"
            }
            Evidence::InPlay => "On the battlefield only",
            Evidence::Named => "Named only",
            Evidence::None => "Not in any scenario",
        };
        let n = c.count(e, false);
        let _ = writeln!(out, "| {what} | {} | {} |", thousands(n), percent(n, text));
    }
    out
}

/// `README.md` with its generated parts brought up to date.
pub fn readme(old: &str, data: &DataDir, cards: &[Card], corpus: &Corpus) -> Result<String> {
    let summary = format!(
        "- **{} cards available** in the engine.\n\
         - **{} rules-test scenarios** pass, including tests converted from\n  \
         [XMage](https://github.com/magefree/mage).\n",
        thousands(corpus.cards.len()),
        thousands(corpus.passed),
    );
    let mut formats = String::from("| Format | Cards available | |\n|---|---:|---:|\n");
    for f in FORMATS {
        let (have, total) = author::coverage(data, f, cards)?;
        let _ = writeln!(
            formats,
            "| {}{} | {} of {} | {} |",
            f[..1].to_uppercase(),
            &f[1..],
            thousands(have),
            thousands(total),
            percent(have, total)
        );
    }
    let names: HashSet<&str> = cards
        .iter()
        .filter(|c| c.kind == Kind::Card)
        .map(|c| c.name.as_str())
        .collect();
    let mut by_set =
        String::from("| Set | Code | Released | Cards available | |\n|---|---|---|---:|---:|\n");
    for s in sets::read(data)? {
        let have = s
            .cards
            .iter()
            .filter(|c| names.contains(c.as_str()))
            .count();
        let _ = writeln!(
            by_set,
            "| {} | {} | {} | {} of {} | {} |",
            s.name,
            s.code,
            &s.released[..7],
            thousands(have),
            thousands(s.cards.len()),
            percent(have, s.cards.len())
        );
    }
    let mut out = splice(old, "summary", &summary)?;
    out = splice(&out, "formats", &formats)?;
    out = splice(&out, "sets", &by_set)?;
    splice(&out, "evidence", &evidence_table(corpus))
}

/// One line per card: name, evidence, and whether it has rules text.
pub fn card_lines(c: &Corpus) -> String {
    let mut out = String::from("card\tevidence\trules text\n");
    for (name, e) in &c.cards {
        let text = if c.vanilla.contains(name) {
            "no"
        } else {
            "yes"
        };
        let _ = writeln!(out, "{name}\t{}\t{text}", e.word());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{percent, splice, thousands};

    #[test]
    fn figures() {
        assert_eq!(thousands(311), "311");
        assert_eq!(thousands(26_130), "26,130");
        assert_eq!(thousands(1_000_000), "1,000,000");
        assert_eq!(percent(5, 5), "100%");
        assert_eq!(percent(22_028, 23_010), "95.7%");
        // One missing card is not 100%.
        assert_eq!(percent(9_999, 10_000), "99.9%");
    }

    #[test]
    fn splice_replaces_only_its_part() {
        let t = "a\n<!-- generated: x -->\nold\n<!-- end generated -->\nb\n";
        let new = splice(t, "x", "new\n").unwrap();
        assert_eq!(
            new,
            "a\n<!-- generated: x -->\nnew\n<!-- end generated -->\nb\n"
        );
        assert!(splice(t, "y", "").is_err());
    }
}
