//! Legality consistency (`antikythera_core::engine::legality`): in seeded
//! games, at every priority decision, each action offered can be carried
//! out, and no card in the hand that nothing forbids is left out though
//! carrying its cast out would work. `aky legality` runs the same check
//! over more games, and `aky scenario --legality` over the scenarios.

use std::sync::Arc;

use antikythera_sim::decks;

/// Deck pairs and agents that between them cast by most of the ways the
/// built-in decks have, and two random decks from the whole pool.
const GAMES: [(&str, &str, &str, &str, u64, usize); 6] = [
    ("mono-red", "mono-green", "random", "random", 1, 3),
    ("activated", "copy", "random", "greedy", 11, 3),
    ("slice6", "replacement", "greedy", "random", 21, 3),
    ("layers", "triggers", "random", "random", 31, 3),
    ("random:1", "random:2", "random", "random", 41, 3),
    ("random:3", "random:4", "greedy", "random", 51, 3),
];

#[test]
fn offers_and_execution_agree() {
    let pool = Arc::new(antikythera_dsl::builtin_pool());
    let mut all = Vec::new();
    let mut checked = 0;
    for (d1, d2, a1, a2, seed, games) in GAMES {
        let (deck1, side1) = decks::with_sideboard_seeded(&pool, d1, seed).unwrap();
        let (deck2, side2) = decks::with_sideboard_seeded(&pool, d2, seed + 1).unwrap();
        let (n, found) = antikythera_sim::legality_batch(
            &pool,
            &[deck1, deck2],
            &[side1, side2],
            games,
            seed,
            [a1, a2],
        );
        checked += n;
        all.extend(found.into_iter().map(|f| {
            format!(
                "{d1} vs {d2}, seed {}, decision {}: {:?}: {}",
                f.seed, f.decision, f.disagreement.kind, f.disagreement.text
            )
        }));
    }
    assert!(checked > 500, "only {checked} priority decisions checked");
    assert!(
        all.is_empty(),
        "{} disagreement(s) between offer and execution:\n{}",
        all.len(),
        all.join("\n")
    );
}
