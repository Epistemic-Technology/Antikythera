//! Batch simulation and fuzzing (design §7.2 item 6, §8).

pub mod decks;
pub mod matches;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::{Duration, Instant};

use antikythera_agents::seat::{self, Controller, End, Rules};
use antikythera_agents::{Agent, RandomAgent};
use antikythera_core::card::{CardPool, CardRef};
use antikythera_core::decision::StepResult;
use antikythera_core::engine::{Engine, GameConfig};
use antikythera_core::record::GameRecord;
use antikythera_core::state::GameResult;
use rayon::prelude::*;

/// Safety valve for agents that never end a game. Not a rule.
pub const MAX_DECISIONS: u32 = 50_000;

#[derive(Clone, Debug)]
pub enum Outcome {
    Finished(GameResult),
    /// Hit `MAX_DECISIONS`.
    Unfinished,
    /// The engine panicked, with this message.
    Panicked(String),
}

#[derive(Clone, Debug)]
pub struct GameSummary {
    pub seed: u64,
    pub outcome: Outcome,
    pub turns: u32,
    pub decisions: u32,
    pub elapsed: Duration,
}

/// Play one game between two agents. The record (design §4.8) reaches to
/// the end of the game, or to where it stopped or panicked.
pub fn play(
    pool: &Arc<CardPool>,
    config: &GameConfig,
    agents: &mut [Box<dyn Agent>; 2],
) -> (GameSummary, GameRecord) {
    let (summary, engine) = play_out(pool, config, agents);
    let record = GameRecord::from_engine(&engine, pool, config);
    (summary, record)
}

/// Play one game; the summary, and the engine where the game ended.
fn play_out(
    pool: &Arc<CardPool>,
    config: &GameConfig,
    agents: &mut [Box<dyn Agent>; 2],
) -> (GameSummary, Engine) {
    let start = Instant::now();
    let mut engine = Engine::new(pool.clone(), config);
    let [a, b] = agents;
    let mut seats: [&mut dyn Controller; 2] = [a, b];
    let mut notes = Vec::new();
    let result = catch_unwind(AssertUnwindSafe(|| {
        let played = seat::play(
            &mut engine,
            &mut seats,
            &Rules::limit(MAX_DECISIONS),
            &mut notes,
        )
        .expect("agent chose a legal option");
        match played.end {
            End::Over(r) => Outcome::Finished(r),
            End::Stopped | End::DecisionLimit => Outcome::Unfinished,
        }
    }));
    let outcome = match result {
        Ok(o) => o,
        Err(payload) => Outcome::Panicked(panic_message(&*payload)),
    };
    let summary = GameSummary {
        seed: config.seed,
        outcome,
        turns: engine.state().turn_number,
        // Every step is one action, and the count survives a panic.
        decisions: u32::try_from(engine.history().len()).unwrap_or(u32::MAX),
        elapsed: start.elapsed(),
    };
    (summary, engine)
}

/// What a caught panic said.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_string()))
        .unwrap_or_else(|| "non-string panic".to_string())
}

/// The two named baseline agents as they play the game or match of `seed`.
///
/// # Panics
/// If an agent name is unknown.
fn agents_for(names: [&str; 2], seed: u64) -> [Box<dyn Agent>; 2] {
    let one = |k: usize| -> Box<dyn Agent> {
        antikythera_agents::by_name(names[k], seed.wrapping_mul(31).wrapping_add(k as u64 + 1))
            .unwrap_or_else(|| panic!("unknown agent {}", names[k]))
    };
    [one(0), one(1)]
}

#[derive(Clone, Debug, Default)]
pub struct BatchStats {
    pub games: usize,
    pub wins: [usize; 2],
    pub draws: usize,
    pub unfinished: usize,
    pub panics: Vec<(u64, String)>,
    pub total_turns: u64,
    pub total_decisions: u64,
    pub wall: Duration,
    pub cpu: Duration,
}

#[allow(clippy::cast_precision_loss)] // statistics over counts far below 2^52
impl BatchStats {
    fn add(mut self, s: GameSummary) -> Self {
        self.games += 1;
        self.total_turns += u64::from(s.turns);
        self.total_decisions += u64::from(s.decisions);
        self.cpu += s.elapsed;
        match s.outcome {
            Outcome::Finished(GameResult::Win { winner }) => self.wins[winner.index()] += 1,
            Outcome::Finished(GameResult::Draw) => self.draws += 1,
            Outcome::Unfinished => self.unfinished += 1,
            Outcome::Panicked(message) => self.panics.push((s.seed, message)),
        }
        self
    }

    fn merge(mut self, other: Self) -> Self {
        self.games += other.games;
        self.total_turns += other.total_turns;
        self.total_decisions += other.total_decisions;
        self.cpu += other.cpu;
        self.wins[0] += other.wins[0];
        self.wins[1] += other.wins[1];
        self.draws += other.draws;
        self.unfinished += other.unfinished;
        self.panics.extend(other.panics);
        self
    }

    pub fn games_per_second_wall(&self) -> f64 {
        self.games as f64 / self.wall.as_secs_f64().max(1e-9)
    }

    pub fn games_per_second_cpu(&self) -> f64 {
        self.games as f64 / self.cpu.as_secs_f64().max(1e-9)
    }

    pub fn mean_turns(&self) -> f64 {
        self.total_turns as f64 / (self.games.max(1)) as f64
    }

    pub fn mean_decisions(&self) -> f64 {
        self.total_decisions as f64 / (self.games.max(1)) as f64
    }
}

/// Play `games` random-agent games between two decks, in parallel, seeds
/// `base_seed..base_seed+games`.
pub fn random_batch(
    pool: &Arc<CardPool>,
    decks: &[Vec<CardRef>; 2],
    games: usize,
    base_seed: u64,
    logging: bool,
) -> BatchStats {
    batch(pool, decks, games, base_seed, logging, ["random", "random"])
}

/// Play `games` games between two named baseline agents (see
/// `antikythera_agents::by_name`), in parallel, seeds `base_seed..base_seed+games`.
///
/// # Panics
/// If an agent name is unknown.
pub fn batch(
    pool: &Arc<CardPool>,
    decks: &[Vec<CardRef>; 2],
    games: usize,
    base_seed: u64,
    logging: bool,
    agent_names: [&str; 2],
) -> BatchStats {
    batch_with(
        pool,
        decks,
        &[],
        games,
        base_seed,
        logging,
        agent_names,
        None,
    )
}

/// Called with each finished game's summary and record.
pub type OnGame<'a> = dyn Fn(&GameSummary, GameRecord) + Sync + 'a;

/// `batch`, with each player's sideboard (`GameConfig::sideboards`;
/// empty for none). `on_game`, if given, gets each finished game's summary
/// and record, on the thread that played it; without it no record is built.
///
/// # Panics
/// If an agent name is unknown.
#[allow(clippy::too_many_arguments)]
pub fn batch_with(
    pool: &Arc<CardPool>,
    decks: &[Vec<CardRef>; 2],
    sideboards: &[Vec<CardRef>],
    games: usize,
    base_seed: u64,
    logging: bool,
    agent_names: [&str; 2],
    on_game: Option<&OnGame<'_>>,
) -> BatchStats {
    for n in agent_names {
        assert!(
            antikythera_agents::by_name(n, 0).is_some(),
            "unknown agent {n}"
        );
    }
    let start = Instant::now();
    let mut stats = (0..games)
        .into_par_iter()
        .map(|i| {
            let seed = base_seed + i as u64;
            let config = GameConfig {
                decks: decks.to_vec(),
                starting_life: 20,
                seed,
                logging,
                sideboards: sideboards.to_vec(),
                starting_player: None,
            };
            let mut agents = agents_for(agent_names, seed);
            let (summary, engine) = play_out(pool, &config, &mut agents);
            if let Some(f) = on_game {
                f(&summary, GameRecord::from_engine(&engine, pool, &config));
            }
            summary
        })
        .fold(BatchStats::default, BatchStats::add)
        .reduce(BatchStats::default, BatchStats::merge);
    stats.wall = start.elapsed();
    stats.panics.sort_unstable();
    stats
}

/// A disagreement between what a priority decision offered and what
/// carrying an action out accepts (`Engine::legality_disagreements`), found
/// by [`legality_batch`].
#[derive(Clone, Debug)]
pub struct LegalityFinding {
    pub seed: u64,
    /// How many decisions the game had taken.
    pub decision: usize,
    pub disagreement: antikythera_core::engine::legality::Disagreement,
}

/// A seat that checks the legality of every priority decision it is asked
/// before its agent answers.
struct LegalityChecked<'a> {
    agent: Box<dyn Agent>,
    checked: &'a std::cell::Cell<usize>,
    found: &'a std::cell::RefCell<Vec<(usize, antikythera_core::engine::legality::Disagreement)>>,
}

impl Controller for LegalityChecked<'_> {
    fn decide(
        &mut self,
        engine: &Engine,
        decision: &antikythera_core::decision::Decision,
    ) -> Result<seat::Answer, seat::SeatError> {
        if matches!(
            decision.kind,
            antikythera_core::decision::DecisionKind::PriorityAction
        ) {
            self.checked.set(self.checked.get() + 1);
            let at = engine.history().len();
            self.found
                .borrow_mut()
                .extend(engine.legality_disagreements().into_iter().map(|d| (at, d)));
        }
        Ok(self.agent.choose_in(engine, decision).into())
    }
}

/// Play `games` games as `batch` does, checking every priority decision
/// for legality consistency: the priority decisions checked, and the
/// disagreements in order of seed. Many times slower than `batch`: each
/// offered action is tried on a clone of the game.
///
/// # Panics
/// If an agent name is unknown.
pub fn legality_batch(
    pool: &Arc<CardPool>,
    decks: &[Vec<CardRef>; 2],
    sideboards: &[Vec<CardRef>],
    games: usize,
    base_seed: u64,
    agent_names: [&str; 2],
) -> (usize, Vec<LegalityFinding>) {
    for n in agent_names {
        assert!(
            antikythera_agents::by_name(n, 0).is_some(),
            "unknown agent {n}"
        );
    }
    let mut per_game: Vec<(usize, Vec<LegalityFinding>)> = (0..games)
        .into_par_iter()
        .map(|i| {
            let seed = base_seed + i as u64;
            let config = GameConfig {
                decks: decks.to_vec(),
                starting_life: 20,
                seed,
                logging: false,
                sideboards: sideboards.to_vec(),
                starting_player: None,
            };
            let checked = std::cell::Cell::new(0);
            let found = std::cell::RefCell::new(Vec::new());
            let seat = |k: usize| LegalityChecked {
                agent: antikythera_agents::by_name(
                    agent_names[k],
                    seed.wrapping_mul(31).wrapping_add(k as u64 + 1),
                )
                .expect("checked above"),
                checked: &checked,
                found: &found,
            };
            let (mut a, mut b) = (seat(0), seat(1));
            let mut engine = Engine::new(pool.clone(), &config);
            // A game that panics is `batch`'s to report; what was found
            // before it is kept.
            let _ = catch_unwind(AssertUnwindSafe(|| {
                let mut seats: [&mut dyn Controller; 2] = [&mut a, &mut b];
                let _ = seat::play(
                    &mut engine,
                    &mut seats,
                    &Rules::limit(MAX_DECISIONS),
                    &mut Vec::new(),
                );
            }));
            let found = found
                .into_inner()
                .into_iter()
                .map(|(decision, disagreement)| LegalityFinding {
                    seed,
                    decision,
                    disagreement,
                })
                .collect();
            (checked.get(), found)
        })
        .collect();
    let checked = per_game.iter().map(|(n, _)| n).sum();
    (
        checked,
        per_game.drain(..).flat_map(|(_, found)| found).collect(),
    )
}

/// Measure `GameState::clone` on a mid-game state: play `warmup` random
/// decisions, then clone `iterations` times. Returns mean time per clone.
pub fn clone_cost(
    pool: &Arc<CardPool>,
    decks: &[Vec<CardRef>; 2],
    seed: u64,
    warmup: u32,
    iterations: u32,
) -> Duration {
    let config = GameConfig {
        decks: decks.to_vec(),
        starting_life: 20,
        seed,
        logging: false,
        sideboards: Vec::new(),
        starting_player: None,
    };
    let mut engine = Engine::new(pool.clone(), &config);
    let mut agent = RandomAgent::new(seed);
    for _ in 0..warmup {
        match engine.current() {
            StepResult::Over(_) => break,
            StepResult::Decision(d) => {
                let c = agent.choose_in(&engine, d);
                engine.step(c).expect("legal");
            }
        }
    }
    let state = engine.state();
    let start = Instant::now();
    let mut sink = 0usize;
    for _ in 0..iterations {
        let c = state.clone();
        sink = sink.wrapping_add(c.battlefield.len());
    }
    let elapsed = start.elapsed();
    std::hint::black_box(sink);
    elapsed / iterations.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use antikythera_dsl::builtin_pool;

    /// Fuzz: every built-in deck pair, a few dozen seeded random games each,
    /// must finish without panics. Release CI runs far more via `aky sim`.
    #[test]
    fn random_games_finish_without_panics() {
        let pool = Arc::new(builtin_pool());
        let games = if cfg!(debug_assertions) { 12 } else { 200 };
        for a in crate::decks::NAMES {
            for b in crate::decks::NAMES {
                let decks = [
                    crate::decks::by_name(&pool, a).unwrap(),
                    crate::decks::by_name(&pool, b).unwrap(),
                ];
                let stats = random_batch(&pool, &decks, games, 42, false);
                assert_eq!(stats.panics.len(), 0, "{a} vs {b}: {:?}", stats.panics);
                assert_eq!(stats.unfinished, 0, "{a} vs {b}");
                assert_eq!(stats.wins[0] + stats.wins[1] + stats.draws, games);
            }
        }
    }

    /// The statistics don't depend on whether records are asked for, and
    /// each game's record replays to the result it was counted under.
    #[test]
    fn records_are_built_on_request_and_change_nothing() {
        let pool = Arc::new(builtin_pool());
        let deck = crate::decks::by_name(&pool, "mono-red").unwrap();
        let decks = [deck.clone(), deck];
        let plain = random_batch(&pool, &decks, 10, 7, false);
        let seen = std::sync::Mutex::new(Vec::new());
        let keep = |s: &GameSummary, r: GameRecord| seen.lock().unwrap().push((s.seed, r));
        let names = ["random", "random"];
        let kept = batch_with(&pool, &decks, &[], 10, 7, false, names, Some(&keep));
        let key = |s: &BatchStats| (s.games, s.wins, s.draws, s.total_turns, s.total_decisions);
        assert_eq!(key(&plain), key(&kept));
        let mut wins = [0; 2];
        let seen = seen.into_inner().unwrap();
        assert_eq!(seen.len(), 10);
        for (seed, record) in seen {
            assert_eq!(record.seed, seed);
            let engine = record.replay(pool.clone(), false).unwrap();
            assert_eq!(engine.state().result, record.result);
            if let Some(GameResult::Win { winner }) = record.result {
                wins[winner.index()] += 1;
            }
        }
        assert_eq!(wins, kept.wins);
    }

    /// A mana-boost Aura that asks for colors (Market Festival, CR 605.1b)
    /// resolves inside any payment, including "unless its controller pays"
    /// (Mana Tithe): those payments need the mid-event snapshot too. Found
    /// by random-deck fuzzing.
    #[test]
    fn mana_boost_color_choice_during_any_payment() {
        let pool = Arc::new(builtin_pool());
        let spec: &[(&str, usize)] = &[
            ("Plains", 12),
            ("Forest", 12),
            ("Market Festival", 8),
            ("Mana Tithe", 8),
            ("Grizzly Bears", 10),
            ("Savannah Lions", 10),
        ];
        let deck: Vec<_> = spec
            .iter()
            .flat_map(|(n, k)| std::iter::repeat_n(pool.lookup(n).expect(n), *k))
            .collect();
        let games = if cfg!(debug_assertions) { 12 } else { 100 };
        let stats = random_batch(&pool, &[deck.clone(), deck], games, 5, false);
        assert_eq!(stats.panics.len(), 0, "{:?}", stats.panics);
    }

    /// Decisions taken in the middle of an event (which of several
    /// replacement effects applies first, CR 616.1; which legend to keep,
    /// CR 704.5j) make the engine roll an action back and replay it. A
    /// record of such a game must re-simulate to the same state.
    #[test]
    fn games_with_mid_event_decisions_replay_identically() {
        use antikythera_core::decision::{DecisionKind, StepResult};
        use antikythera_core::engine::Engine;
        use antikythera_core::ids::ObjId;
        use antikythera_core::record::GameRecord;
        let pool = Arc::new(builtin_pool());
        for (deck_name, kind) in [
            ("replacement", DecisionKind::ChooseReplacement),
            ("activated", DecisionKind::LegendRule),
            ("copy", DecisionKind::ChooseCopy),
            (
                "slice6",
                DecisionKind::ChooseAttackTarget {
                    attacker: ObjId::default(),
                },
            ),
        ] {
            let deck = crate::decks::by_name(&pool, deck_name).unwrap();
            let mut mid_decisions = 0;
            for seed in 0..12u64 {
                let config = GameConfig {
                    decks: vec![deck.clone(), deck.clone()],
                    starting_life: 20,
                    seed,
                    logging: true,
                    sideboards: Vec::new(),
                    starting_player: None,
                };
                let mut agents = [RandomAgent::new(seed), RandomAgent::new(seed + 1)];
                let mut engine = Engine::new(pool.clone(), &config);
                while let StepResult::Decision(d) = engine.current() {
                    if std::mem::discriminant(&d.kind) == std::mem::discriminant(&kind) {
                        mid_decisions += 1;
                    }
                    let choice = agents[d.player.index()].choose_in(&engine, d);
                    engine.step(choice).unwrap();
                }
                let record = GameRecord::from_engine(&engine, &pool, &config);
                let again = record.replay(pool.clone(), true).unwrap();
                assert_eq!(
                    engine.state().version,
                    again.state().version,
                    "{deck_name} seed {seed}"
                );
                assert_eq!(
                    engine.state().log.len(),
                    again.state().log.len(),
                    "{deck_name} seed {seed}"
                );
                assert_eq!(
                    engine.state().result,
                    again.state().result,
                    "{deck_name} seed {seed}"
                );
                for (p, q) in engine.state().players.iter().zip(&again.state().players) {
                    assert_eq!(p.life, q.life, "{deck_name} seed {seed}");
                }
            }
            assert!(
                mid_decisions > 0,
                "no {deck_name} game asked a {kind:?} question"
            );
        }
    }

    /// The greedy agent must beat the random agent clearly; a regression here
    /// means a heuristic broke (or the engine started offering bad options).
    #[test]
    fn greedy_beats_random() {
        let pool = Arc::new(builtin_pool());
        let games = if cfg!(debug_assertions) { 40 } else { 200 };
        let decks = [
            crate::decks::by_name(&pool, "mono-green").unwrap(),
            crate::decks::by_name(&pool, "mono-red").unwrap(),
        ];
        let stats = batch(&pool, &decks, games, 7, false, ["greedy", "random"]);
        assert_eq!(stats.panics.len(), 0, "{:?}", stats.panics);
        assert!(
            stats.wins[0] * 10 >= games * 8,
            "greedy won only {} of {games}",
            stats.wins[0]
        );
    }

    /// The search agent plays complete games with legal choices and, in
    /// release builds, beats greedy over both seats (M5 acceptance; the
    /// full matchup set is `scripts/mcts-vs-greedy.sh`).
    #[test]
    fn mcts_plays_and_beats_greedy() {
        let pool = Arc::new(builtin_pool());
        let games = if cfg!(debug_assertions) { 2 } else { 60 };
        let decks = [
            crate::decks::by_name(&pool, "mono-red").unwrap(),
            crate::decks::by_name(&pool, "mono-green").unwrap(),
        ];
        let a = batch(&pool, &decks, games, 11, false, ["mcts", "greedy"]);
        let b = batch(&pool, &decks, games, 12, false, ["greedy", "mcts"]);
        assert_eq!(a.panics.len() + b.panics.len(), 0);
        assert_eq!(a.unfinished + b.unfinished, 0);
        if !cfg!(debug_assertions) {
            let won = a.wins[0] + b.wins[1];
            assert!(won * 2 > games * 2, "mcts won only {won} of {}", games * 2);
        }
    }
}
