//! What the scenario corpus shows about each card: run every scenario and
//! read from the event logs what each card did.
//!
//! This measures use, not correctness. A card that acted in a passing
//! scenario may have been there to be countered or to pay for something
//! else; only a reader can say whether an assertion checks its text.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use antikythera_core::card::{AbilityDef, CardPool};
use antikythera_core::event::Event;
use antikythera_core::state::Zone;
use antikythera_dsl::ast::{Card, Kind};
use anyhow::{Context, Result};

/// The strongest evidence for a card in any passing scenario, weakest first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Evidence {
    /// No scenario that runs names it.
    #[default]
    None,
    /// Named, but it never entered play or did anything: in a library, or
    /// the object of a check.
    Named,
    /// On the battlefield, from the setup or during the game. For a card
    /// with only static abilities this is all the log can show; tapping for
    /// mana isn't told apart either.
    InPlay,
    /// It resolved as an instant or sorcery, or an ability of it was
    /// activated, triggered, or replaced or prevented something.
    Acted,
}

impl Evidence {
    pub const ALL: [Self; 4] = [Self::Acted, Self::InPlay, Self::Named, Self::None];

    pub const fn word(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Named => "named",
            Self::InPlay => "in-play",
            Self::Acted => "acted",
        }
    }
}

pub struct Corpus {
    /// Every card (no tokens or emblems), by name.
    pub cards: BTreeMap<String, Evidence>,
    /// The cards with no rules text to exercise.
    pub vanilla: HashSet<String>,
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
}

impl Corpus {
    /// How many cards have exactly this evidence, among those with rules
    /// text or among those without.
    pub fn count(&self, e: Evidence, vanilla: bool) -> usize {
        self.cards
            .iter()
            .filter(|(n, x)| **x == e && self.vanilla.contains(*n) == vanilla)
            .count()
    }
}

fn is_vanilla(c: &Card) -> bool {
    c.abilities.is_empty() && c.faces.iter().all(|f| f.abilities.is_empty())
}

/// The quoted strings of a scenario's text, with whether the line is
/// battlefield setup.
fn quoted(text: &str) -> impl Iterator<Item = (&str, bool)> {
    text.lines()
        .map(str::trim_start)
        .filter(|l| !l.starts_with('#') && !l.starts_with("scenario "))
        .flat_map(|l| {
            let setup = l.starts_with("battlefield ");
            l.split('"').skip(1).step_by(2).map(move |q| (q, setup))
        })
}

/// What one event shows about a definition.
fn shown(e: &Event, pool: &CardPool) -> Option<(antikythera_core::card::CardRef, Evidence)> {
    Some(match e {
        Event::Resolve { def, .. } => {
            let c = pool.get(*def);
            if c.is_instant() || c.is_sorcery() {
                (*def, Evidence::Acted)
            } else {
                (*def, Evidence::InPlay)
            }
        }
        // Another card can grant an ability; the event names the card that
        // has it. It counts only for a card with one of its own, which
        // misses about a hundred that grant one to themselves (Slivers) or
        // have it from a keyword (persist).
        Event::Activated { def, .. } => {
            let own = pool
                .get(*def)
                .abilities
                .iter()
                .any(|a| matches!(a, AbilityDef::Activated(_)));
            (
                *def,
                if own {
                    Evidence::Acted
                } else {
                    Evidence::Named
                },
            )
        }
        Event::TriggerOnStack { def, .. } => {
            let own = pool
                .get(*def)
                .abilities
                .iter()
                .any(|a| matches!(a, AbilityDef::Triggered(_)));
            (
                *def,
                if own {
                    Evidence::Acted
                } else {
                    Evidence::Named
                },
            )
        }
        Event::Replaced { by: def }
        | Event::Prevented { by: def, .. }
        | Event::Redirected { by: def, .. }
        | Event::Cycled { def, .. } => (*def, Evidence::Acted),
        Event::ZoneChange {
            def,
            to: Zone::Battlefield,
            ..
        } => (*def, Evidence::InPlay),
        _ => return None,
    })
}

/// One file's counts and what its scenarios show of each card.
struct Seen {
    passed: usize,
    failed: usize,
    skipped: usize,
    notes: Vec<(String, Evidence)>,
}

/// Run one file's scenarios. `tokens` are the names that aren't cards.
fn one_file(path: &Path, pool: &Arc<CardPool>, tokens: &HashSet<&str>) -> Result<Seen> {
    let mut seen = Seen {
        passed: 0,
        failed: 0,
        skipped: 0,
        notes: Vec::new(),
    };
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let parsed = antikythera_scenario::parse(&text)
        .map_err(|e| anyhow::anyhow!("{}: {}", path.display(), e.message))?;
    let lines: Vec<&str> = text.lines().collect();
    for (i, sc) in parsed.iter().enumerate() {
        let report = antikythera_scenario::run(pool, sc);
        if report.skipped.is_some() {
            seen.skipped += 1;
            continue;
        }
        if report.failure.is_some() {
            seen.failed += 1;
            continue;
        }
        seen.passed += 1;
        let end = parsed.get(i + 1).map_or(lines.len(), |n| n.line - 1);
        for (name, setup) in quoted(&lines[sc.line - 1..end].join("\n")) {
            let evidence = if setup {
                Evidence::InPlay
            } else {
                Evidence::Named
            };
            seen.notes.push((name.to_string(), evidence));
        }
        for e in &report.log {
            if let Some((def, evidence)) = shown(e, pool) {
                let name = pool.get(def).name.as_str();
                if !tokens.contains(name) {
                    seen.notes.push((name.to_string(), evidence));
                }
            }
        }
    }
    Ok(seen)
}

/// Run every scenario under `dir` and collect the evidence, a bounded
/// number of files at a time (`AKY_JOBS`).
pub fn collect(cards: &[Card], pool: &Arc<CardPool>, dir: &Path) -> Result<Corpus> {
    // Each name a scenario or the log can use, to the card it is part of.
    let mut owner: HashMap<&str, &str> = HashMap::new();
    let mut out = Corpus {
        cards: BTreeMap::new(),
        vanilla: HashSet::new(),
        passed: 0,
        failed: 0,
        skipped: 0,
    };
    for c in cards.iter().filter(|c| c.kind == Kind::Card) {
        out.cards.insert(c.name.clone(), Evidence::None);
        if is_vanilla(c) {
            out.vanilla.insert(c.name.clone());
        }
        for f in &c.faces {
            owner.entry(&f.name).or_insert(&c.name);
        }
    }
    // A card's own name wins over another card's face.
    for c in cards.iter().filter(|c| c.kind == Kind::Card) {
        owner.insert(&c.name, &c.name);
    }
    let tokens: HashSet<&str> = cards
        .iter()
        .filter(|c| c.kind != Kind::Card)
        .map(|c| c.name.as_str())
        .collect();
    let files = antikythera_scenario::find_files(dir);
    let mut error = None;
    antikythera_scenario::in_order(
        &files,
        antikythera_scenario::default_jobs(),
        |path| one_file(path, pool, &tokens),
        |_, seen| match seen {
            Ok(seen) => {
                out.passed += seen.passed;
                out.failed += seen.failed;
                out.skipped += seen.skipped;
                for (name, e) in seen.notes {
                    if let Some(slot) = owner.get(name.as_str()).and_then(|n| out.cards.get_mut(*n))
                    {
                        *slot = (*slot).max(e);
                    }
                }
            }
            // The first file in order that can't be read or parsed.
            Err(e) => {
                error.get_or_insert(e);
            }
        },
    );
    if let Some(e) = error {
        return Err(e);
    }
    Ok(out)
}
