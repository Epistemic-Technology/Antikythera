//! A baseline agent that controls another player's turn (CR 723.5,
//! Mindslaver) plays that turn for itself: the controlled player's burn
//! goes at their own creature, their land and creature stay in hand, and
//! their creatures don't attack. Without the control, the same player
//! plays the turn for themself.

use std::sync::Arc;

use antikythera_agents::GreedyAgent;
use antikythera_agents::seat::{self, Controller, Rules};
use antikythera_core::card::CardPool;
use antikythera_core::engine::Engine;
use antikythera_core::ids::PlayerId;

const A: PlayerId = PlayerId(0);
const B: PlayerId = PlayerId(1);

/// Greedy agents play turns 3 and 4 from a position where B, on turn 4,
/// holds a land and a creature, draws a burn spell (in hand a turn sooner,
/// B would cast it on A's turn) and has creatures that can attack freely.
fn after_turn_four(pool: &Arc<CardPool>, artifact: &str) -> Engine {
    let text = format!(
        r#"scenario "controlled turn" {{
  battlefield A: 4 "Island", "{artifact}"
  battlefield B: 4 "Mountain", "Hill Giant", "Grizzly Bears"
  hand B: "Mountain", "Hill Giant"
  library A: 5 "Island"
  library B: "Lightning Bolt", 5 "Mountain"
  start turn 3 A precombat_main
}}
"#
    );
    let sc = antikythera_scenario::parse(&text).expect("scenario parses");
    let mut engine = antikythera_scenario::start_engine(pool, &sc[0]).expect("engine starts");
    let (mut a, mut b) = (GreedyAgent::default(), GreedyAgent::default());
    let mut seats: [&mut dyn Controller; 2] = [&mut a, &mut b];
    let stop = |e: &Engine| e.state().turn_number >= 5;
    let rules = Rules {
        max_decisions: 2_000,
        automatic: None,
        stop: Some(&stop),
    };
    let played = seat::play(&mut engine, &mut seats, &rules, &mut Vec::new()).expect("legal play");
    assert_eq!(played.end, seat::End::Stopped);
    engine
}

fn names(engine: &Engine, ids: &[antikythera_core::ids::ObjId]) -> Vec<String> {
    let st = engine.state();
    let mut out: Vec<String> = ids
        .iter()
        .filter_map(|id| st.def_of(*id).map(|d| d.name.clone()))
        .collect();
    out.sort();
    out
}

#[test]
fn greedy_plays_a_controlled_turn_against_its_owner() {
    let pool = Arc::new(antikythera_dsl::builtin_pool());
    let engine = after_turn_four(&pool, "Mindslaver");
    let st = engine.state();
    // A took no damage: B's creatures stayed home.
    assert_eq!(st.player(A).life, 20);
    // The Bolt B drew killed one of B's own creatures; the land and the
    // creature in hand were not played.
    assert_eq!(
        names(&engine, &st.player(B).hand),
        ["Hill Giant", "Mountain"]
    );
    assert_eq!(
        names(&engine, &st.player(B).graveyard),
        ["Hill Giant", "Lightning Bolt"]
    );
    assert_eq!(st.player(B).life, 20);
}

#[test]
fn greedy_plays_its_own_turn_for_itself() {
    let pool = Arc::new(antikythera_dsl::builtin_pool());
    // An artifact that does nothing here, in Mindslaver's place.
    let engine = after_turn_four(&pool, "Ornithopter");
    let st = engine.state();
    assert!(st.player(A).life < 20);
    let hand = names(&engine, &st.player(B).hand);
    assert!(!hand.contains(&"Hill Giant".to_string()), "{hand:?}");
    assert!(hand.is_empty(), "{hand:?}");
    assert_eq!(names(&engine, &st.player(B).graveyard), ["Lightning Bolt"]);
}
