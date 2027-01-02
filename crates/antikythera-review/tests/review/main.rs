//! Tests of the review tool below the page: what a replay contains, what
//! redaction hides, how the store follows its directory, and the API.

mod api;
mod matches;
mod replay;
mod store;

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use antikythera_core::card::CardPool;
use antikythera_core::decision::StepResult;
use antikythera_core::engine::GameConfig;
use antikythera_core::ids::PlayerId;
use antikythera_core::record::GameRecord;
use antikythera_match::{DeckList, Match, MatchConfig, MatchDecisionKind, MatchRecord, MatchStep};

pub fn pool() -> Arc<CardPool> {
    static POOL: OnceLock<Arc<CardPool>> = OnceLock::new();
    POOL.get_or_init(|| Arc::new(antikythera_dsl::builtin_pool()))
        .clone()
}

/// A finished game between two built-in decks, with the labels `aky sim`
/// writes.
pub fn game(deck_a: &str, deck_b: &str, agent_a: &str, agent_b: &str, seed: u64) -> GameRecord {
    let pool = pool();
    let deck = |name| antikythera_sim::decks::by_name(&pool, name).expect("a built-in deck");
    let config = GameConfig {
        decks: vec![deck(deck_a), deck(deck_b)],
        starting_life: 20,
        seed,
        logging: false,
        sideboards: Vec::new(),
        starting_player: None,
    };
    let mut agents: [Box<dyn antikythera_agents::Agent>; 2] = [
        antikythera_agents::by_name(agent_a, seed).expect("a built-in agent"),
        antikythera_agents::by_name(agent_b, seed + 1).expect("a built-in agent"),
    ];
    let (_, mut rec) = antikythera_sim::play(&pool, &config, &mut agents);
    for (k, v) in [
        ("deck_a", deck_a),
        ("deck_b", deck_b),
        ("agent_a", agent_a),
        ("agent_b", agent_b),
        ("source", "sim"),
    ] {
        rec.meta.push((k.to_string(), v.to_string()));
    }
    rec
}

/// The games most tests look at: different decks in each seat, so a card
/// name says whose it is.
pub fn games() -> &'static [GameRecord] {
    static GAMES: OnceLock<Vec<GameRecord>> = OnceLock::new();
    GAMES.get_or_init(|| {
        vec![
            game("mono-red", "mono-green", "greedy", "greedy", 3),
            game("mono-white", "mono-black", "random", "greedy", 11),
            game("mono-blue", "triggers", "greedy", "random", 29),
        ]
    })
}

/// A match played by greedy agents between mono-red and mono-green, each
/// with a sideboard of four cards: P1 brings in two Shatters for game two
/// and takes one out again for game three, P2 never changes anything.
/// Stops before the answer `stop` says to stop at.
pub fn play_match(
    seed: u64,
    setup: impl FnOnce(&mut MatchConfig),
    stop: impl Fn(&Match) -> bool,
) -> MatchRecord {
    let pool = pool();
    let card = |name| pool.lookup(name).expect("a card of the corpus");
    let deck = |name, side| DeckList {
        main: antikythera_sim::decks::by_name(&pool, name).expect("a built-in deck"),
        sideboard: vec![card(side); 4],
    };
    let decks = [
        deck("mono-red", "Shatter"),
        deck("mono-green", "Naturalize"),
    ];
    let mut config = MatchConfig::new(decks, 3, seed);
    setup(&mut config);
    let mut agents = [1, 2].map(|k| {
        antikythera_agents::by_name("greedy", seed.wrapping_add(k)).expect("a built-in agent")
    });
    let mut m = Match::new(pool.clone(), config).expect("a match");
    while !stop(&m) {
        let choice = match m.current() {
            MatchStep::Over(_) => break,
            MatchStep::Between(d) => match d.kind {
                MatchDecisionKind::Sideboard { .. } => {
                    let (shatter, bolt) = (card("Shatter"), m.deck(PlayerId(0)).main[0]);
                    let (out, bring_in) = match (d.player.0, d.game) {
                        (0, 2) => (vec![bolt; 2], vec![shatter; 2]),
                        (0, 3) => (vec![shatter], vec![m.config().decks[0].main[0]]),
                        _ => (Vec::new(), Vec::new()),
                    };
                    m.sideboard(&out, &bring_in).expect("a legal plan");
                    continue;
                }
                MatchDecisionKind::PlayOrDraw => 0,
            },
            MatchStep::Game(engine) => {
                let StepResult::Decision(d) = engine.current() else {
                    unreachable!("a finished game is not under way")
                };
                agents[d.player.index()].choose_in(engine, d)
            }
        };
        m.step(choice).expect("a legal answer");
    }
    let mut rec = m.record();
    rec.add_traces(&pool);
    for (k, v) in [
        ("deck_a", "mono-red"),
        ("deck_b", "mono-green"),
        ("agent_a", "greedy"),
        ("agent_b", "greedy"),
        ("source", "test"),
    ] {
        rec.meta.push((k.to_string(), v.to_string()));
    }
    rec
}

/// A finished match that took three games.
pub fn three_games() -> &'static MatchRecord {
    static MATCH: OnceLock<MatchRecord> = OnceLock::new();
    MATCH.get_or_init(|| {
        (1..40)
            .map(|seed| play_match(seed, |_| {}, |_| false))
            .find(|m| m.games.len() == 3)
            .expect("one of the matches goes to three games")
    })
}

/// An empty directory for one test, removed when the test passes.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(name: &str) -> TempDir {
        let dir =
            std::env::temp_dir().join(format!("antikythera-review-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temporary directory");
        TempDir(dir)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Write a record file as another program would, without the store.
    pub fn write(&self, id: &str, rec: &impl serde::Serialize) -> PathBuf {
        let path = self.0.join(format!("{id}.json"));
        std::fs::write(&path, serde_json::to_string(rec).unwrap()).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

/// Move a file's modification time forward, as a later write would. The
/// index compares whole seconds, and a test writes twice within one.
pub fn touch_later(path: &Path, seconds: u64) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() + Duration::from_secs(seconds))
        .unwrap();
}
