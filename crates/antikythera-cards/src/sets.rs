//! Which cards each set printed: `data/formats/sets.tsv`, written by
//! `aky-cards sets` from Scryfall's `default_cards` file (one object per
//! printing). That file is fetched for the purpose and not pinned: the
//! table is committed, so the report needs no network.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::DataDir;
use crate::http::Client;
use crate::scryfall::{API_BASE, BulkIndex};

/// Foreign-language reprints of a set already listed.
const REPRINTS: &[&str] = &["4bb", "fbb"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Set {
    pub code: String,
    pub name: String,
    /// `YYYY-MM-DD`.
    pub released: String,
    pub cards: BTreeSet<String>,
}

#[derive(Deserialize)]
struct Printing {
    name: String,
    layout: String,
    set: String,
    set_name: String,
    set_type: String,
    released_at: String,
}

fn table_path(data: &DataDir) -> PathBuf {
    data.root().join("formats/sets.tsv")
}

/// Fetch the printings and rewrite the table. Returns the number of sets.
pub fn update(data: &DataDir) -> Result<usize> {
    let client = Client::new()?;
    let index: BulkIndex =
        serde_json::from_str(&client.get_text(&format!("{API_BASE}/bulk-data"))?)
            .context("parsing bulk-data index")?;
    let entry = index
        .data
        .iter()
        .find(|e| e.bulk_type == "default_cards")
        .context("bulk-data index has no `default_cards` entry")?;
    let path = data.scryfall_bulk("default_cards");
    client.download(&entry.jsonl_download_uri, &path)?;
    // A printing dated after the file is a preview.
    let today = entry.updated_at.get(..10).unwrap_or("9999").to_string();
    let mut sets: BTreeMap<String, Set> = BTreeMap::new();
    for card in crate::scryfall::read_jsonl::<Printing>(&path)? {
        let c = card?;
        if !matches!(c.set_type.as_str(), "core" | "expansion")
            || REPRINTS.contains(&c.set.as_str())
            || c.released_at > today
            // A reversible card is a second printing of one in the set,
            // under a doubled name.
            || matches!(
                c.layout.as_str(),
                "token" | "double_faced_token" | "emblem" | "art_series" | "reversible_card"
            )
        {
            continue;
        }
        let set = sets.entry(c.set.clone()).or_insert_with(|| Set {
            code: c.set.to_uppercase(),
            name: c.set_name,
            released: c.released_at.clone(),
            cards: BTreeSet::new(),
        });
        // Promotional printings can carry an earlier or later date.
        if c.released_at < set.released {
            set.released = c.released_at;
        }
        set.cards.insert(c.name);
    }
    let mut out = format!(
        "# Cards printed in each core set and expansion, from Scryfall's\n\
         # default_cards file of {today}. Written by `aky-cards sets`; do not edit.\n\
         code\tname\treleased\tcards (separated by |)\n"
    );
    for s in sets.values() {
        let cards: Vec<&str> = s.cards.iter().map(String::as_str).collect();
        let _ = writeln!(
            out,
            "{}\t{}\t{}\t{}",
            s.code,
            s.name,
            s.released,
            cards.join("|")
        );
    }
    std::fs::write(table_path(data), out)?;
    Ok(sets.len())
}

/// The committed table, newest set first.
pub fn read(data: &DataDir) -> Result<Vec<Set>> {
    let path = table_path(data);
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let mut sets = Vec::new();
    for line in text.lines().filter(|l| !l.starts_with('#')).skip(1) {
        let mut f = line.split('\t');
        let (Some(code), Some(name), Some(released), Some(cards)) =
            (f.next(), f.next(), f.next(), f.next())
        else {
            anyhow::bail!("{}: malformed line: {line:.60}", path.display());
        };
        sets.push(Set {
            code: code.to_string(),
            name: name.to_string(),
            released: released.to_string(),
            cards: cards.split('|').map(str::to_string).collect(),
        });
    }
    sets.sort_by(|a, b| b.released.cmp(&a.released).then(a.name.cmp(&b.name)));
    Ok(sets)
}
