//! Batches of matches (`antikythera_match`) between baseline agents.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::{Duration, Instant};

use antikythera_agents::seat::{self, Controller};
use antikythera_core::card::CardPool;
use antikythera_core::state::GameResult;
use antikythera_match::{Ending, Match, MatchConfig, MatchError, MatchRecord};
use rayon::prelude::*;

use crate::{agents_for, panic_message};

#[derive(Clone, Debug)]
pub struct MatchSummary {
    pub seed: u64,
    /// The result, or what the engine said as it panicked.
    pub result: Result<GameResult, String>,
    /// Every finished game's result and how it came to it.
    pub games: Vec<(GameResult, Ending)>,
    pub elapsed: Duration,
}

/// Totals over a batch of matches.
#[derive(Clone, Debug, Default)]
pub struct MatchStats {
    pub matches: usize,
    pub wins: [usize; 2],
    pub draws: usize,
    pub games: usize,
    pub game_wins: [usize; 2],
    pub game_draws: usize,
    /// Of `game_draws`, those a limit ended.
    pub games_limited: usize,
    pub panics: Vec<(u64, String)>,
    pub wall: Duration,
    pub cpu: Duration,
}

impl MatchStats {
    fn add(mut self, s: MatchSummary) -> Self {
        fn count(r: GameResult, wins: &mut [usize; 2], draws: &mut usize) {
            match r {
                GameResult::Win { winner } => wins[winner.index()] += 1,
                GameResult::Draw => *draws += 1,
            }
        }
        self.matches += 1;
        self.cpu += s.elapsed;
        match s.result {
            Ok(r) => count(r, &mut self.wins, &mut self.draws),
            Err(message) => self.panics.push((s.seed, message)),
        }
        for (r, ending) in s.games {
            self.games += 1;
            count(r, &mut self.game_wins, &mut self.game_draws);
            self.games_limited += usize::from(ending != Ending::Played);
        }
        self
    }

    fn merge(mut self, other: Self) -> Self {
        self.matches += other.matches;
        self.draws += other.draws;
        self.games += other.games;
        self.game_draws += other.game_draws;
        self.games_limited += other.games_limited;
        for i in 0..2 {
            self.wins[i] += other.wins[i];
            self.game_wins[i] += other.game_wins[i];
        }
        self.panics.extend(other.panics);
        self.cpu += other.cpu;
        self
    }
}

/// Called with each match's summary and record.
pub type OnMatch<'a> = dyn Fn(&MatchSummary, MatchRecord) + Sync + 'a;

/// Play `matches` matches like `config` between two named baseline agents,
/// in parallel, seeds `config.seed..`. `on_match`, if given, gets each one's
/// summary and record; the record of a match that panicked reaches to the
/// panic. An error if `config` is not a match.
///
/// # Panics
/// If an agent name is unknown.
pub fn match_batch(
    pool: &Arc<CardPool>,
    config: &MatchConfig,
    matches: usize,
    agent_names: [&str; 2],
    on_match: Option<&OnMatch<'_>>,
) -> Result<MatchStats, MatchError> {
    // What is wrong with the configuration is wrong for every seed.
    Match::new(pool.clone(), config.clone())?;
    let start = Instant::now();
    let mut stats = (0..matches)
        .into_par_iter()
        .map(|i| {
            let mut config = config.clone();
            config.seed = config.seed.wrapping_add(i as u64);
            let (summary, played) = play_match(pool, config, agent_names);
            if let Some(f) = on_match {
                f(&summary, played.record());
            }
            summary
        })
        .fold(MatchStats::default, MatchStats::add)
        .reduce(MatchStats::default, MatchStats::merge);
    stats.wall = start.elapsed();
    stats.panics.sort_unstable();
    Ok(stats)
}

fn play_match(
    pool: &Arc<CardPool>,
    config: MatchConfig,
    agent_names: [&str; 2],
) -> (MatchSummary, Match) {
    let start = Instant::now();
    let seed = config.seed;
    let [mut a, mut b] = agents_for(agent_names, seed);
    let mut m = Match::new(pool.clone(), config).expect("checked by the caller");
    let result = catch_unwind(AssertUnwindSafe(|| {
        let mut seats: [&mut dyn Controller; 2] = [&mut a, &mut b];
        seat::play_match(&mut m, &mut seats, None).expect("agents choose legal options")
    }))
    .map_err(|payload| panic_message(&*payload));
    let summary = MatchSummary {
        seed,
        result,
        games: m.games().iter().map(|g| (g.result, g.ending)).collect(),
        elapsed: start.elapsed(),
    };
    (summary, m)
}
