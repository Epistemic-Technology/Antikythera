//! `aky bench-suite`: fixed workloads beyond the mono-red mirror, each
//! stressing one part of the engine. Compare binaries with
//! `scripts/bench-suite.sh`; docs/history/benchmarks has recorded results.
//!
//! Workloads stay as they are: a changed one can't be compared with its
//! past. The `random-*` decks are frozen copies of `random:<seed>` decks,
//! which change whenever a card is added.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use antikythera_core::card::CardPool;
use antikythera_dsl::builtin_pool;
use anyhow::{Context, Result, ensure};

/// Name, decks, agent of both players, games.
const GAMES: &[(&str, [&str; 2], &str, usize)] = &[
    ("mono-red", ["mono-red", "mono-red"], "random", 1500),
    ("layers", ["layers", "layers"], "greedy", 800),
    ("triggers", ["triggers", "triggers"], "greedy", 400),
    ("replacement", ["replacement", "replacement"], "greedy", 200),
    ("copy", ["copy", "copy"], "greedy", 400),
    (
        "standard-jund-uw",
        ["std-jund-sac.txt", "std-uw-jace.txt"],
        "greedy",
        60,
    ),
    (
        "standard-naya-jund",
        ["std-naya-aggro.txt", "std-jund-sac.txt"],
        "greedy",
        200,
    ),
    (
        "random-201",
        ["random-201.txt", "random-251.txt"],
        "greedy",
        250,
    ),
    (
        "random-204",
        ["random-204.txt", "random-254.txt"],
        "greedy",
        200,
    ),
    (
        "random-207",
        ["random-207.txt", "random-257.txt"],
        "greedy",
        60,
    ),
    ("mcts", ["mono-red", "mono-green"], "mcts", 2),
];

/// Run every workload once and print `name, value, unit, decisions`.
/// `decisions` differs between binaries when the games themselves do.
#[allow(clippy::cast_precision_loss)]
pub fn run(root: &Path) -> Result<()> {
    println!("workload\tvalue\tunit\tdecisions");
    let start = Instant::now();
    let pool = Arc::new(builtin_pool());
    println!("load\t{:.3}\ts\t0", start.elapsed().as_secs_f64());
    for (name, decks, agent, games) in GAMES {
        let deck = |d: &str| {
            let spec = if d.contains('.') {
                let dir = if d.starts_with("std-") {
                    "decks"
                } else {
                    "bench/decks"
                };
                format!("file:{}", root.join(dir).join(d).display())
            } else {
                d.to_string()
            };
            antikythera_sim::decks::by_name_seeded(&pool, &spec, 0)
                .with_context(|| format!("deck {spec}"))
        };
        let decks = [deck(decks[0])?, deck(decks[1])?];
        let s = antikythera_sim::batch(&pool, &decks, *games, 11, false, [agent, agent]);
        ensure!(
            s.panics.is_empty() && s.unfinished == 0,
            "{name}: {} panics, {} unfinished",
            s.panics.len(),
            s.unfinished
        );
        println!(
            "{name}\t{:.0}\tdecisions/s\t{}",
            s.total_decisions as f64 / s.wall.as_secs_f64(),
            s.total_decisions
        );
    }
    board(&pool, &root.join("bench/boards/wide-board.scn"))
}

fn board(pool: &Arc<CardPool>, path: &Path) -> Result<()> {
    let start = Instant::now();
    let reports = antikythera_scenario::run_file(pool, path)?;
    let elapsed = start.elapsed().as_secs_f64();
    ensure!(
        reports
            .iter()
            .all(antikythera_scenario::run::Report::passed),
        "{} fails",
        path.display()
    );
    println!("wide-board\t{elapsed:.3}\ts\t0");
    Ok(())
}
