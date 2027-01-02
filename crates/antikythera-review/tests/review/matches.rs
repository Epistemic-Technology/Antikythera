//! Matches: the row in the index, and what the match view is told.

use antikythera_core::state::GameResult;
use antikythera_match::{CardCount, MatchStep};
use antikythera_review::matches::detail;
use antikythera_review::{Record, Store, play_back};

use crate::{TempDir, games, play_match, pool, three_games};

fn cards(list: &[CardCount]) -> Vec<(&str, u32)> {
    list.iter().map(|c| (c.name.as_str(), c.count)).collect()
}

#[test]
fn a_match_is_one_row_with_its_score() {
    let dir = TempDir::new("match-row");
    let store = Store::open(dir.path()).unwrap();
    store.add("g1", &games()[0]).unwrap();
    let rec = three_games();
    let meta = store.add_match("m1", rec).unwrap();
    assert_eq!(meta.kind, "match");
    assert_eq!(meta.format, "best of 3, constructed");
    assert_eq!((meta.games, meta.draws), (3, 0));
    let Some(GameResult::Win { winner }) = rec.result else {
        panic!("a best of three without draws has a winner")
    };
    assert_eq!(meta.result, format!("P{}", winner.0 + 1));
    assert_eq!(meta.ending, "won");
    assert_eq!(meta.wins[winner.index()], 2);
    assert_eq!(meta.wins[1 - winner.index()], 1);
    let actions: usize = rec.games.iter().map(|g| g.record.actions.len()).sum();
    assert_eq!(meta.actions, actions);
    assert_eq!(meta.engine_version, antikythera_core::ENGINE_VERSION);

    // The row read back is the row written, and the record is a match's.
    let (found, record) = store.get("m1").unwrap().unwrap();
    assert_eq!(
        serde_json::to_value(&found).unwrap(),
        serde_json::to_value(&meta).unwrap()
    );
    assert!(matches!(record, Record::Match(_)));

    let ids = |kind: &str, filter: &str| -> Vec<String> {
        let found = store.list_kind(kind, filter, 10).unwrap();
        found.into_iter().map(|m| m.id).collect()
    };
    assert_eq!(ids("match", ""), ["m1"]);
    assert_eq!(ids("game", ""), ["g1"]);
    assert_eq!(ids("", "").len(), 2);
    assert_eq!(ids("", "best of 3"), ["m1"]);
    assert_eq!(ids("game", "best of 3").len(), 0);
}

#[test]
fn the_games_have_their_sideboarding_and_their_chooser() {
    let rec = three_games();
    let m = detail(rec);
    let out = rec.decks[0].main[0].as_str();
    assert_eq!(m.games.len(), 3);
    let [one, two, three] = &m.games[..] else {
        panic!("three games")
    };
    // Game one is played with the registered decks, and no one is asked.
    for s in &one.seats {
        assert!(!s.asked && s.brought_in.is_empty() && s.added.is_empty());
    }
    let p1 = &two.seats[0];
    assert!(p1.asked);
    assert_eq!(cards(&p1.brought_in), [("Shatter", 2)]);
    assert_eq!(cards(&p1.took_out), [(out, 2)]);
    assert_eq!(cards(&p1.added), [("Shatter", 2)]);
    // Game three: one Shatter goes back, one stays against the registered
    // deck.
    let p1 = &three.seats[0];
    assert_eq!(cards(&p1.brought_in), [(out, 1)]);
    assert_eq!(cards(&p1.took_out), [("Shatter", 1)]);
    assert_eq!(cards(&p1.added), [("Shatter", 1)]);
    assert_eq!(cards(&p1.removed), [(out, 1)]);
    assert!(
        p1.deck
            .main
            .iter()
            .any(|c| c.name == "Shatter" && c.count == 1)
    );
    // P2 was asked both times and kept the deck.
    for g in [two, three] {
        assert!(g.seats[1].asked && g.seats[1].brought_in.is_empty());
    }
    for (g, r) in m.games.iter().zip(&rec.games) {
        assert_eq!(g.choice, "play first");
        assert_eq!(g.starting_player, Some(g.chooser));
        assert_eq!(g.ending, "played");
        assert_eq!(g.actions, r.record.actions.len());
    }
    // The loser of a game chooses in the next (CR 103.1).
    for pair in m.games.windows(2) {
        assert_ne!(pair[0].result, format!("P{}", pair[1].chooser + 1));
    }
    assert_eq!(three.score, m.wins);
    assert_eq!(one.score.iter().sum::<u32>(), 1);
    assert!(m.pending.is_empty());
}

#[test]
fn every_game_of_a_match_plays_back_alone() {
    for (i, g) in three_games().games.iter().enumerate() {
        let played = play_back(&pool(), &g.record).unwrap();
        assert!(played.check.ok && played.check.traced);
        assert_eq!(played.steps.len(), g.record.actions.len() + 1);
        let first = &played.steps[0];
        assert!(first.decision.is_some(), "game {}", i + 1);
        assert!(played.steps.last().unwrap().over.is_some());
    }
}

#[test]
fn drawn_games_and_a_match_ended_by_the_cap_say_so() {
    let rec = play_match(4, |c| c.limits.max_turns = 2, |_| false);
    let m = detail(&rec);
    assert_eq!(m.games.len(), 5, "two games more than the best of three");
    assert!(
        m.games
            .iter()
            .all(|g| g.result == "draw" && g.ending == "turn_limit")
    );
    // After a drawn game the same player chooses again.
    assert!(m.games.iter().all(|g| g.chooser == m.games[0].chooser));
    assert_eq!((m.wins, m.draws), ([0, 0], 5));
    assert_eq!((m.result.as_str(), m.ending.as_str()), ("draw", "game_cap"));
    // To the engine such a game is not over, and the replay is still right.
    let played = play_back(&pool(), &rec.games[0].record).unwrap();
    assert!(played.check.ok);
    assert!(played.steps.last().unwrap().over.is_none());

    // Ahead at the cap, short of the games needed.
    let mut rec = three_games().clone();
    rec.best_of = 7;
    rec.max_games = 3;
    let m = detail(&rec);
    assert_eq!(m.ending, "game_cap");
    assert_ne!(m.result, "draw");
}

#[test]
fn a_match_left_unfinished_shows_what_there_is() {
    // In the middle of game two.
    let rec = play_match(
        4,
        |_| {},
        |m| match m.current() {
            MatchStep::Game(e) => m.game_number() == 2 && e.history().len() == 30,
            _ => false,
        },
    );
    let m = detail(&rec);
    assert_eq!(
        (m.result.as_str(), m.ending.as_str(), m.games.len()),
        ("unfinished", "", 2)
    );
    assert_eq!(
        (m.games[1].result.as_str(), m.games[1].ending.as_str()),
        ("unfinished", "")
    );
    assert_eq!(m.games[1].actions, 30);
    let played = play_back(&pool(), &rec.games[1].record).unwrap();
    assert!(played.check.ok);
    assert_eq!(played.steps.len(), 31);

    // Between games: P1 has sideboarded and P2 has not.
    let rec = play_match(
        4,
        |_| {},
        |m| match m.current() {
            MatchStep::Between(d) => d.game == 2 && d.player.0 == 1,
            _ => false,
        },
    );
    let m = detail(&rec);
    assert_eq!(m.games.len(), 1);
    let said: Vec<(u32, u8, &str)> = m
        .pending
        .iter()
        .map(|a| (a.game, a.player, a.choice.as_str()))
        .collect();
    assert_eq!(said.len(), 5);
    assert!(said.contains(&(2, 0, "bring in Shatter")));
    assert_eq!(said[4], (2, 0, "done sideboarding"));
}
