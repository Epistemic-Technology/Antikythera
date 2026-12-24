//! Cache equivalence in simulated games: seeded games on the benchmark
//! suite's complex-board decks (`aky bench-suite`) run with cache
//! verification on (`antikythera_core::state::set_verify_cache`), so each
//! use of the characteristics cache is checked against a fresh layer pass.
//! A stale cache panics with a report of the first difference, and the
//! game's seed is in the failure.
//!
//! Verification is a switch for the whole process, which is why this is a
//! test binary of its own.

use std::path::Path;
use std::sync::Arc;

/// Decks of both players, agents of both, games. The game counts keep a
/// debug build of this test to about a minute.
const MATCHUPS: &[([&str; 2], [&str; 2], usize)] = &[
    (["layers", "layers"], ["greedy", "greedy"], 24),
    (["layers", "copy"], ["random", "random"], 24),
    (["triggers", "triggers"], ["greedy", "greedy"], 16),
    (["replacement", "replacement"], ["greedy", "greedy"], 12),
    (["copy", "copy"], ["greedy", "random"], 16),
    (["slice6", "slice6"], ["random", "random"], 16),
    (
        ["random-201.txt", "random-251.txt"],
        ["greedy", "greedy"],
        12,
    ),
    (
        ["random-204.txt", "random-254.txt"],
        ["greedy", "random"],
        12,
    ),
    (
        ["random-207.txt", "random-257.txt"],
        ["greedy", "greedy"],
        6,
    ),
    (
        ["std-jund-sac.txt", "std-uw-jace.txt"],
        ["greedy", "greedy"],
        4,
    ),
    (
        ["std-naya-aggro.txt", "std-jund-sac.txt"],
        ["greedy", "random"],
        8,
    ),
];

#[test]
fn seeded_games_pass_with_cache_verification() {
    antikythera_core::state::set_verify_cache(true);
    let pool = Arc::new(antikythera_dsl::builtin_pool());
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut failures = Vec::new();
    let mut played = 0;
    for (names, agents, games) in MATCHUPS {
        let deck = |d: &str| {
            if !d.contains('.') {
                return antikythera_sim::decks::by_name_seeded(&pool, d, 0);
            }
            // The Standard lists are local files (`/decks/` is not in the
            // repository): their matchups run where they exist.
            let dir = if d.starts_with("std-") {
                "decks"
            } else {
                "bench/decks"
            };
            let path = root.join(dir).join(d);
            if d.starts_with("std-") && !path.exists() {
                return None;
            }
            let spec = format!("file:{}", path.display());
            Some(
                antikythera_sim::decks::by_name_seeded(&pool, &spec, 0)
                    .unwrap_or_else(|| panic!("deck {spec}")),
            )
        };
        let (Some(d1), Some(d2)) = (deck(names[0]), deck(names[1])) else {
            assert!(names[0].starts_with("std-"), "unknown deck in {names:?}");
            eprintln!("{names:?}: deck files absent, not run");
            continue;
        };
        // Logged, so that a report lists the events since the cache was
        // filled.
        let stats = antikythera_sim::batch(&pool, &[d1, d2], *games, 4100, true, *agents);
        played += stats.games;
        for (seed, message) in &stats.panics {
            failures.push(format!("{names:?} {agents:?} seed {seed}: {message}"));
        }
    }
    eprintln!("{played} games, verified");
    assert!(
        failures.is_empty(),
        "{} game(s) failed with cache verification on:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
