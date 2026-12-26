//! `aky sim --best-of` and `aky replay` of a match record.

use std::path::Path;
use std::sync::Arc;

use antikythera_core::card::CardPool;
use antikythera_match::{MatchConfig, MatchRecord, MatchReplayError};
use antikythera_sim::matches::{MatchSummary, OnMatch, match_batch};
use anyhow::{Result, bail};

/// Play a batch of matches and report.
pub fn sim(
    pool: &Arc<CardPool>,
    config: &MatchConfig,
    matches: usize,
    agents: [&str; 2],
    decks: [&str; 2],
    record_dir: Option<&Path>,
) -> Result<()> {
    let save = |s: &MatchSummary, mut rec: MatchRecord| {
        let Some(dir) = record_dir else { return };
        rec.meta = labels(agents, decks, "aky sim");
        rec.add_traces(pool);
        if let Ok(text) = serde_json::to_string(&rec) {
            let _ = std::fs::write(dir.join(format!("match-{}.json", s.seed)), text);
        }
    };
    let on_match: Option<&OnMatch<'_>> = record_dir.is_some().then_some(&save);
    let stats = match_batch(pool, config, matches, agents, on_match)?;
    println!(
        "{} ({}) vs {} ({}): {} matches, best of {}, seeds {}..",
        decks[0], agents[0], decks[1], agents[1], stats.matches, config.best_of, config.seed
    );
    println!(
        "matches: P1 {}  P2 {}  draws {}  panics {}",
        stats.wins[0],
        stats.wins[1],
        stats.draws,
        stats.panics.len()
    );
    println!(
        "games: {} played, P1 {}  P2 {}  draws {} ({} at a limit)",
        stats.games, stats.game_wins[0], stats.game_wins[1], stats.game_draws, stats.games_limited
    );
    #[allow(clippy::cast_precision_loss)] // counts far below 2^52
    let rate = stats.games as f64 / stats.wall.as_secs_f64().max(1e-9);
    println!("throughput: {rate:.0} games/s wall");
    for (s, m) in stats.panics.iter().take(10) {
        println!("panic (seed {s}): {m}");
    }
    if !stats.panics.is_empty() {
        std::process::exit(1);
    }
    Ok(())
}

/// The labels `aky-review` reads.
pub fn labels(agents: [&str; 2], decks: [&str; 2], source: &str) -> Vec<(String, String)> {
    [
        ("agent_a", agents[0]),
        ("agent_b", agents[1]),
        ("deck_a", decks[0]),
        ("deck_b", decks[1]),
        ("source", source),
    ]
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .to_vec()
}

/// Replay a match record, check it, and print the answers between games
/// and, unless `check`, the games' event logs.
pub fn replay(
    pool: &Arc<CardPool>,
    rec: &MatchRecord,
    best_effort: bool,
    check: bool,
) -> Result<()> {
    let v = match rec.replay_verified(pool, best_effort) {
        Ok(v) => v,
        Err(
            e @ (MatchReplayError::Incompatible(_)
            | MatchReplayError::Game {
                source: antikythera_core::record::ReplayError::Incompatible(_),
                ..
            }),
        ) => bail!("{e}\npass --best-effort to replay it anyway"),
        Err(e) => return Err(e.into()),
    };
    let m = &v.replayed;
    if !check {
        for (i, g) in m.games().iter().enumerate() {
            let n = u32::try_from(i + 1).unwrap_or(u32::MAX);
            println!("--- game {n} ---");
            for a in m.answers().iter().filter(|a| a.game == n) {
                println!("{}: {}", a.player, a.choice.text(pool));
            }
            for (i, e) in g.engine.state().log.iter().enumerate() {
                println!("{i:5} {e:?}");
            }
        }
    }
    for (i, g) in m.games().iter().enumerate() {
        println!("game {}: {:?} ({:?})", i + 1, g.result, g.ending);
    }
    println!("match result: {:?}", m.result());
    print!("{}", v.report());
    if !v.reproduced() {
        std::process::exit(1);
    }
    Ok(())
}
