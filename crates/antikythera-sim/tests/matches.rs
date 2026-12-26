//! Matches (`antikythera_match`): the score, who chooses, sideboarding,
//! drawn games and limits, records and resuming, and every built-in agent.

use std::sync::{Arc, OnceLock};

use antikythera_agents::seat::{self, Answer, Controller, PlayError, SeatError};
use antikythera_agents::{Agent, GreedyAgent, RandomAgent};
use antikythera_core::card::{CardPool, CardRef};
use antikythera_core::decision::{ChoiceId, Decision};
use antikythera_core::engine::Engine;
use antikythera_core::ids::PlayerId;
use antikythera_core::state::GameResult;
use antikythera_match::{
    DeckList, DeckRules, Ending, GameLimits, Match, MatchChoice, MatchConfig, MatchDecision,
    MatchDecisionKind, MatchError, MatchRecord, MatchStep, MatchView,
};

const P1: PlayerId = PlayerId(0);
const P2: PlayerId = PlayerId(1);

fn pool() -> Arc<CardPool> {
    static POOL: OnceLock<Arc<CardPool>> = OnceLock::new();
    POOL.get_or_init(|| Arc::new(antikythera_dsl::builtin_pool()))
        .clone()
}

fn cards(pool: &CardPool, spec: &[(&str, usize)]) -> Vec<CardRef> {
    spec.iter()
        .flat_map(|(n, k)| std::iter::repeat_n(pool.lookup(n).expect(n), *k))
        .collect()
}

/// Mono-red and mono-green with sideboards of fifteen and of three.
fn config(best_of: u32, seed: u64) -> MatchConfig {
    let pool = pool();
    let main = |n| antikythera_sim::decks::by_name(&pool, n).unwrap();
    let decks = [
        DeckList {
            main: main("mono-red"),
            sideboard: cards(&pool, &[("Shatter", 4), ("Lava Axe", 4), ("Mountain", 7)]),
        },
        DeckList {
            main: main("mono-green"),
            sideboard: cards(&pool, &[("Naturalize", 3)]),
        },
    ];
    MatchConfig::new(decks, best_of, seed)
}

fn play(config: MatchConfig, agents: [&str; 2]) -> Match {
    let mut m = Match::new(pool(), config).unwrap();
    let mut a = antikythera_agents::by_name(agents[0], 1).unwrap();
    let mut b = antikythera_agents::by_name(agents[1], 2).unwrap();
    let result = seat::play_match(&mut m, &mut [&mut a, &mut b], None).unwrap();
    assert_eq!(m.result(), Some(result));
    m
}

/// Answer 0 until the match asks something between games again (or ends).
fn finish_game(m: &mut Match) {
    let (mut a, mut b) = (GreedyAgent::default(), GreedyAgent::default());
    while let MatchStep::Game(e) = m.current() {
        let d = e.current().decision().unwrap();
        let c = if d.player == P1 {
            a.choose_in(e, d)
        } else {
            b.choose_in(e, d)
        };
        m.step(c).unwrap();
    }
}

fn asked(m: &Match) -> &MatchDecision {
    match m.current() {
        MatchStep::Between(d) => d,
        MatchStep::Game(_) => panic!("a game is under way"),
        MatchStep::Over(r) => panic!("the match is over: {r:?}"),
    }
}

fn sorted(cards: &[CardRef]) -> Vec<u32> {
    let mut v: Vec<u32> = cards.iter().map(|c| c.0).collect();
    v.sort_unstable();
    v
}

/// CR 103.1 and MTR 2.1, over whole matches: the loser of a game chooses
/// for the next, the choice says who starts, and the match ends when, and
/// only when, someone has won enough.
#[test]
fn matches_follow_the_score_and_the_loser_chooses() {
    let mut lengths = std::collections::BTreeSet::new();
    let mut started = [false; 2];
    for (best_of, need) in [(3, 2), (5, 3)] {
        for seed in 0..12 {
            // The same main deck twice, so that matches go to every length.
            let mut c = config(best_of, seed);
            c.decks[1].main = c.decks[0].main.clone();
            let m = play(c, ["random", "random"]);
            let mut wins = [0, 0];
            let mut chooser = m.games()[0].chooser;
            for (i, g) in m.games().iter().enumerate() {
                assert!(wins.iter().all(|w| *w < need), "a game after the match");
                assert_eq!(g.chooser, chooser, "best of {best_of}, seed {seed}");
                let n = u32::try_from(i + 1).unwrap();
                let choice = m
                    .answers()
                    .iter()
                    .find(|a| {
                        a.game == n
                            && matches!(a.choice, MatchChoice::PlayFirst | MatchChoice::DrawFirst)
                    })
                    .unwrap();
                assert_eq!(choice.player, chooser);
                let plays = choice.choice == MatchChoice::PlayFirst;
                started[usize::from(plays)] = true;
                let first = if plays {
                    chooser
                } else {
                    PlayerId(1 - chooser.0)
                };
                assert_eq!(g.config.starting_player, Some(first));
                if let GameResult::Win { winner } = g.result {
                    wins[winner.index()] += 1;
                    chooser = PlayerId(1 - winner.0);
                }
            }
            assert_eq!(m.wins(), wins);
            if let Some(GameResult::Win { winner }) = m.result() {
                assert_eq!(wins[winner.index()], need);
            }
            lengths.insert((best_of, m.games().len()));
        }
    }
    assert_eq!(started, [true, true], "random agents play and draw");
    for l in [(3, 2), (3, 3), (5, 3), (5, 5)] {
        assert!(lengths.contains(&l), "no match of {l:?}: {lengths:?}");
    }
}

/// Before game two each player is asked in turn to sideboard, one card at a
/// time, then the loser to play or draw; the next game uses the new decks
/// and the registered ones are kept.
#[test]
fn sideboarding_is_a_decision() {
    let pool = pool();
    let mut m = Match::new(pool.clone(), config(3, 4)).unwrap();
    let registered = m.config().decks.clone();
    assert_eq!(asked(&m).kind, MatchDecisionKind::PlayOrDraw);
    m.step(0).unwrap();
    finish_game(&mut m);
    assert_eq!(m.games()[0].config.decks[0], registered[0].main);

    let axe = pool.lookup("Lava Axe").unwrap();
    let d = asked(&m).clone();
    assert_eq!((d.player, d.game), (P1, 2));
    assert_eq!(d.options[0], MatchChoice::Done);
    assert!(d.options.contains(&MatchChoice::In(axe)));
    // Each different card once.
    let distinct: std::collections::BTreeSet<String> =
        d.describe_options(&pool).into_iter().collect();
    assert_eq!(distinct.len(), d.options.len());

    // Take a card out: 59 cards can't be presented (CR 100.2a).
    let out = *d
        .options
        .iter()
        .find(|o| matches!(o, MatchChoice::Out(_)))
        .unwrap();
    let pick = |m: &Match, c: MatchChoice| {
        let i = asked(m).options.iter().position(|o| *o == c);
        ChoiceId::try_from(i.expect("offered")).unwrap()
    };
    let i = pick(&m, out);
    m.step(i).unwrap();
    assert!(!asked(&m).options.contains(&MatchChoice::Done));
    assert_eq!(asked(&m).player, P1);
    let i = pick(&m, MatchChoice::In(axe));
    m.step(i).unwrap();
    let i = pick(&m, MatchChoice::Done);
    m.step(i).unwrap();

    // The opponent is asked next and sees nothing of it.
    assert_eq!(asked(&m).player, P2);
    let view = serde_json::to_string(&m.view(P2)).unwrap();
    assert!(!view.contains("Lava Axe"), "{view}");
    assert!(view.contains("Naturalize"));

    // A whole plan at once, all or nothing.
    let natural = pool.lookup("Naturalize").unwrap();
    let forest = pool.lookup("Forest").unwrap();
    assert!(matches!(
        m.sideboard(&[forest; 2], &[natural]),
        Err(MatchError::DeckSize { main: 59, .. })
    ));
    assert!(matches!(
        m.sideboard(&[forest; 4], &[natural; 4]),
        Err(MatchError::NoCopy { .. })
    ));
    assert_eq!(m.deck(P2), &registered[1]);
    m.sideboard(&[forest; 2], &[natural; 2]).unwrap();

    let loser = match m.games()[0].result {
        GameResult::Win { winner } => PlayerId(1 - winner.0),
        GameResult::Draw => m.games()[0].chooser,
    };
    assert_eq!(asked(&m).kind, MatchDecisionKind::PlayOrDraw);
    assert_eq!(asked(&m).player, loser);
    m.step(1).unwrap();
    finish_game(&mut m);
    let g = &m.games()[1];
    assert_eq!(g.config.starting_player, Some(PlayerId(1 - loser.0)));
    let has = |list: &[CardRef], c| list.iter().filter(|x| **x == c).count();
    assert_eq!(
        has(&g.config.decks[0], axe),
        has(&registered[0].main, axe) + 1
    );
    assert_eq!(has(&g.config.sideboards[0], axe), 3);
    assert_eq!(
        has(&g.config.decks[1], natural),
        has(&registered[1].main, natural) + 2
    );
    assert_eq!(g.config.decks[1].len(), 60);
    assert_eq!(m.config().decks, registered);
}

/// Whatever a random agent does, it presents a legal deck of its own cards.
#[test]
fn sideboarded_decks_are_legal() {
    let mut changed = 0;
    for seed in 0..10 {
        let m = play(config(5, seed), ["random", "random"]);
        for g in m.games() {
            for i in 0..2 {
                let (main, side) = (&g.config.decks[i], &g.config.sideboards[i]);
                let reg = &m.config().decks[i];
                assert!(main.len() >= 60 && side.len() <= 15);
                assert_eq!(
                    sorted(&[&main[..], side].concat()),
                    sorted(&[&reg.main[..], &reg.sideboard].concat())
                );
                changed += usize::from(sorted(main) != sorted(&reg.main));
            }
        }
    }
    assert!(changed > 0, "random agents sideboard");
}

/// A game past its limit is a draw; after a draw whoever chose chooses
/// again (CR 103.1); and drawn games don't go on for ever.
#[test]
fn limits_draw_games_and_end_matches() {
    for (limits, ending) in [
        (
            GameLimits {
                max_turns: 2,
                max_decisions: 50_000,
            },
            Ending::TurnLimit,
        ),
        (
            GameLimits {
                max_turns: 200,
                max_decisions: 9,
            },
            Ending::DecisionLimit,
        ),
    ] {
        let mut c = config(3, 1);
        c.limits = limits;
        let m = play(c, ["greedy", "greedy"]);
        assert_eq!(m.result(), Some(GameResult::Draw));
        assert_eq!(m.games().len(), 5);
        for g in m.games() {
            assert_eq!((g.result, g.ending), (GameResult::Draw, ending));
            assert_eq!(g.chooser, m.games()[0].chooser);
        }
        if ending == Ending::DecisionLimit {
            assert_eq!(m.games()[0].engine.history().len(), 9);
        }
        let v = m.record().replay_verified(&pool(), false).unwrap();
        assert!(v.reproduced(), "{}", v.report());
    }
}

/// When the games run out, the player with more wins has won (MTR 2.1).
#[test]
fn the_leader_wins_when_games_run_out() {
    let (mut led, mut tied) = (false, false);
    for seed in 0..60 {
        let mut c = config(3, seed);
        c.max_games = 2;
        c.limits.max_turns = 12;
        let m = play(c, ["greedy", "greedy"]);
        match m.wins() {
            [1, 0] => {
                assert_eq!(m.result(), Some(GameResult::Win { winner: P1 }));
                led = true;
            }
            [0, 1] => {
                assert_eq!(m.result(), Some(GameResult::Win { winner: P2 }));
                led = true;
            }
            [1, 1] | [0, 0] => {
                assert_eq!(m.result(), Some(GameResult::Draw));
                tied = true;
            }
            _ => {}
        }
        if led && tied {
            return;
        }
    }
    panic!("led {led}, tied {tied}");
}

#[test]
fn event_settings() {
    // The higher seed chooses in game one, and game two is played without
    // sideboarding.
    for p in [P1, P2] {
        let mut c = config(5, 3);
        c.first_chooser = Some(p);
        c.sideboard_from = 3;
        let m = play(c, ["random", "random"]);
        assert_eq!(m.games()[0].chooser, p);
        let boarded = |n| {
            m.answers()
                .iter()
                .any(|a| a.game == n && a.choice == MatchChoice::Done)
        };
        assert!(!boarded(1) && !boarded(2) && boarded(3));
    }
    // A player with nothing to change is not asked.
    let mut c = config(3, 3);
    c.decks[0].sideboard.clear();
    let m = play(c, ["random", "random"]);
    assert!(
        m.answers()
            .iter()
            .all(|a| a.player == P2 || !matches!(a.choice, MatchChoice::Done))
    );
}

#[test]
fn a_configuration_that_is_no_match_is_refused() {
    let new = |f: &dyn Fn(&mut MatchConfig)| {
        let mut c = config(3, 1);
        f(&mut c);
        Match::new(pool(), c).err()
    };
    assert_eq!(new(&|_| ()), None);
    assert_eq!(new(&|c| c.best_of = 4), Some(MatchError::BestOf(4)));
    assert!(matches!(
        new(&|c| c.max_games = 1),
        Some(MatchError::MaxGames { .. })
    ));
    let short = |c: &mut MatchConfig| {
        c.decks[1].main.truncate(40);
    };
    assert!(matches!(
        new(&short),
        Some(MatchError::DeckSize {
            player: P2,
            main: 40,
            ..
        })
    ));
    assert_eq!(
        new(&|c| {
            short(c);
            c.rules = DeckRules::LIMITED;
        }),
        None
    );
}

/// A record goes through JSON and comes back as the same match; one that
/// was altered does not.
#[test]
fn a_match_record_replays() {
    let pool = pool();
    let m = play(config(3, 8), ["random", "greedy"]);
    let mut rec = m.record();
    rec.add_traces(&pool);
    let json = serde_json::to_string(&rec).unwrap();
    let back: MatchRecord = serde_json::from_str(&json).unwrap();
    let v = back.replay_verified(&pool, false).unwrap();
    assert!(v.reproduced(), "{}", v.report());
    assert_eq!(v.replayed.answers(), m.answers());
    assert_eq!(
        serde_json::to_string(&v.replayed.record()).unwrap(),
        serde_json::to_string(&m.record()).unwrap()
    );
    // Each game stands alone.
    for g in &back.games {
        let v = g.record.replay_verified(pool.clone(), false).unwrap();
        assert!(v.reproduced(), "{}", v.report());
    }

    let altered = |f: &dyn Fn(&mut MatchRecord)| {
        let mut r = back.clone();
        f(&mut r);
        let v = r.replay_verified(&pool, false).unwrap();
        v.problem.expect("the change is noticed")
    };
    let first = |r: &mut MatchRecord| {
        let c = &mut r.choices[0].choice;
        *c = if c == "play first" {
            "draw first"
        } else {
            "play first"
        }
        .into();
    };
    assert!(altered(&first).contains("starting player"));
    assert!(altered(&|r| r.choices[1].choice = "bring in Black Lotus".into()).contains("not"));
    assert!(altered(&|r| r.result = Some(GameResult::Draw)).contains("result"));
    assert!(altered(&|r| r.games[1].record.seed ^= 1).contains("seed"));
    assert!(altered(&|r| r.games[0].ending = Some(Ending::TurnLimit)).contains("game 1"));
    assert!(altered(&|r| drop(r.games.pop())).contains("result"));

    // Another build's record is refused unless asked for.
    let mut other = back.clone();
    other.match_format += 1;
    assert!(other.replay_verified(&pool, false).is_err());
    let v = other.replay_verified(&pool, true).unwrap();
    assert!(v.reproduced());
    assert_eq!(v.mismatches.len(), 1);
}

/// A match can be recorded at any point, brought back, and played on.
#[test]
fn a_match_resumes_from_its_record() {
    let pool = pool();
    for steps in [0, 1, 40, 400] {
        let mut m = Match::new(pool.clone(), config(3, 5)).unwrap();
        let mut agent = RandomAgent::new(9);
        for _ in 0..steps {
            let c = match m.current() {
                MatchStep::Over(_) => break,
                MatchStep::Between(d) => agent.choose_between(&m.view(d.player), d),
                MatchStep::Game(e) => agent.choose_in(e, e.current().decision().unwrap()),
            };
            m.step(c).unwrap();
        }
        let v = m.record().replay_verified(&pool, false).unwrap();
        assert!(v.reproduced(), "after {steps}: {}", v.report());
        let mut again = v.replayed;
        assert_eq!(again.to_act(), m.to_act());
        assert_eq!(again.game_number(), m.game_number());
        for m in [&mut m, &mut again] {
            let (mut a, mut b) = (GreedyAgent::default(), GreedyAgent::default());
            seat::play_match(m, &mut [&mut a, &mut b], None).unwrap();
        }
        assert_eq!(
            serde_json::to_string(&m.record()).unwrap(),
            serde_json::to_string(&again.record()).unwrap()
        );
    }
}

/// Fails the first time each question between games is put to it.
struct Flaky {
    agent: RandomAgent,
    failed: bool,
}

impl Controller for Flaky {
    fn decide(&mut self, engine: &Engine, d: &Decision) -> Result<Answer, SeatError> {
        Ok(self.agent.choose_in(engine, d).into())
    }

    fn decide_between(
        &mut self,
        view: &MatchView,
        d: &MatchDecision,
    ) -> Result<ChoiceId, SeatError> {
        self.failed = !self.failed;
        if self.failed {
            return Err("the provider is down".into());
        }
        Ok(self.agent.choose_between(view, d))
    }
}

/// A seat that fails between games stops the match without losing it.
#[test]
fn a_failed_answer_is_asked_again() {
    let mut m = Match::new(pool(), config(3, 6)).unwrap();
    let mut flaky = Flaky {
        agent: RandomAgent::new(1),
        failed: false,
    };
    let mut greedy = GreedyAgent::default();
    let mut failures = 0;
    loop {
        let before = m.answers().len();
        match seat::play_match(&mut m, &mut [&mut flaky, &mut greedy], None) {
            Ok(_) => break,
            Err(PlayError::Seat { player, .. }) => {
                assert_eq!(player, P1);
                assert_eq!(asked(&m).player, P1);
                assert!(m.answers().len() >= before);
                failures += 1;
            }
            Err(e) => panic!("{e}"),
        }
    }
    assert!(failures > 0);
    assert_eq!(
        failures,
        m.answers().iter().filter(|a| a.player == P1).count()
    );
}

/// Each built-in agent plays a match to its end.
#[test]
fn every_built_in_agent_plays_matches() {
    for name in ["random", "greedy", "first", "mcts:1"] {
        let m = play(config(3, 2), [name, "greedy"]);
        assert!(m.result().is_some(), "{name}");
        assert!(
            m.answers()
                .iter()
                .any(|a| a.player == P1 && a.choice == MatchChoice::Done),
            "{name} is asked to sideboard"
        );
    }
}

#[test]
fn batches_count_every_match_and_game() {
    use antikythera_sim::matches::match_batch;
    let seen = std::sync::Mutex::new(Vec::new());
    let keep = |s: &antikythera_sim::matches::MatchSummary, r: MatchRecord| {
        seen.lock().unwrap().push((s.seed, r));
    };
    let c = config(3, 100);
    let names = ["random", "greedy"];
    let stats = match_batch(&pool(), &c, 8, names, Some(&keep)).unwrap();
    assert_eq!(stats.panics, Vec::new());
    assert_eq!(stats.wins[0] + stats.wins[1] + stats.draws, 8);
    assert_eq!(
        stats.game_wins[0] + stats.game_wins[1] + stats.game_draws,
        stats.games
    );
    let mut seen = seen.into_inner().unwrap();
    seen.sort_by_key(|(s, _)| *s);
    assert!(seen.iter().map(|(s, _)| *s).eq(100..108));
    assert_eq!(
        seen.iter().map(|(_, r)| r.games.len()).sum::<usize>(),
        stats.games
    );
    let plain = match_batch(&pool(), &c, 8, names, None).unwrap();
    assert_eq!((plain.wins, plain.game_wins), (stats.wins, stats.game_wins));
}
