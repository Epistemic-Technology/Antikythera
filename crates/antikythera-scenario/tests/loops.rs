//! Loops (CR 732) where a scenario can't look: how soon a draw is found,
//! what an engine copied for search asks, and test cards for loops left to
//! chance.

use std::sync::Arc;

use antikythera_core::card::CardPool;
use antikythera_core::decision::{Choice, ChoiceId, Decision, DecisionKind, StepResult};
use antikythera_core::engine::{Engine, MAX_REPETITIONS};
use antikythera_core::ids::PlayerId;
use antikythera_core::state::GameResult;

fn start(pool: &Arc<CardPool>, text: &str) -> Engine {
    let sc = antikythera_scenario::parse(text).expect("scenario parses");
    antikythera_scenario::start_engine(pool, &sc[0]).expect("engine starts")
}

fn with_cards(cards: &str) -> Arc<CardPool> {
    let mut pool = antikythera_dsl::builtin_pool();
    antikythera_dsl::load_into(&mut pool, cards).expect("test card loads");
    Arc::new(pool)
}

/// Always the last thing `d` lets the player activate, else the first
/// option that is a "yes", a target that is a player, or a pass.
fn eager(d: &Decision) -> usize {
    let find = |f: &dyn Fn(&Choice) -> bool| d.options.iter().position(f);
    find(&|c| matches!(c, Choice::Activate { .. }))
        .or_else(|| find(&|c| *c == Choice::Pass))
        .unwrap_or(0)
}

/// Plays `eager` until a loop question, the end of the turn, or 400
/// decisions; the question if there was one.
fn until_asked(engine: &mut Engine, a_activates: usize) -> Option<Decision> {
    let turn = engine.state().turn_number;
    let mut activated = 0;
    for _ in 0..400 {
        let StepResult::Decision(d) = engine.current() else {
            return None;
        };
        if engine.loop_question() {
            return Some(d.clone());
        }
        if engine.state().turn_number != turn {
            return None;
        }
        let act =
            d.player == PlayerId(0) && engine.state().stack.is_empty() && activated < a_activates;
        let i = if act {
            eager(d)
        } else {
            d.options
                .iter()
                .position(|c| *c == Choice::Pass)
                .unwrap_or(0)
        };
        activated += usize::from(matches!(d.options[i], Choice::Activate { .. }));
        engine.step(ChoiceId::try_from(i).unwrap()).expect("legal");
    }
    None
}

const FREE_LIFE: &str = r#"card "Test Fountain" {
  cost {1}
  type Artifact
  activated {0}: you gain 1 life
}
"#;

const FOUNTAIN: &str = r#"scenario "fountain" {
  battlefield A: "Test Fountain"
  library A: 40 "Island"
  library B: 40 "Island"
  start turn 1 A precombat_main
}
"#;

/// The draw is found within a few times round, not at the cap on a turn's
/// resolutions.
#[test]
fn a_loop_nobody_chose_is_a_draw_at_once() {
    let pool = Arc::new(antikythera_dsl::builtin_pool());
    let mut engine = start(
        &pool,
        r#"scenario "rings" {
  battlefield A: 6 "Plains", "Oblivion Ring"
  hand A: 2 "Oblivion Ring"
  start turn 1 A precombat_main
}
"#,
    );
    let mut steps = 0;
    while let StepResult::Decision(d) = engine.current() {
        let i = if engine.state().stack.is_empty() {
            d.options
                .iter()
                .position(|c| matches!(c, Choice::Cast(_)))
                .or_else(|| d.options.iter().position(|c| *c == Choice::Pass))
        } else {
            d.options.iter().position(|c| *c == Choice::Pass)
        };
        engine
            .step(ChoiceId::try_from(i.unwrap_or(0)).unwrap())
            .expect("legal");
        steps += 1;
        assert!(steps < 200, "the loop wasn't noticed");
    }
    assert!(matches!(
        engine.current(),
        StepResult::Over(GameResult::Draw)
    ));
}

/// The number is an option of its own, up to 1,000, and a loop declined is
/// not asked about again that turn.
#[test]
fn the_player_names_a_number_or_declines_for_the_turn() {
    let pool = with_cards(FREE_LIFE);
    let mut engine = start(&pool, FOUNTAIN);
    let d = until_asked(&mut engine, 10).expect("asked");
    assert_eq!(d.kind, DecisionKind::LoopCount);
    assert_eq!(d.player, PlayerId(0));
    assert_eq!(d.options.len(), MAX_REPETITIONS as usize + 1);
    assert_eq!(d.options[40], Choice::X(40));
    let before = engine.state().player(PlayerId(0)).life;

    // The whole number, accepted: past the 1,000 resolutions that would
    // end the turn in a draw.
    let mut yes = engine.clone();
    yes.step(MAX_REPETITIONS).unwrap();
    let r = yes.current().decision().unwrap().clone();
    assert_eq!(r.kind, DecisionKind::LoopResponse { count: 1000 });
    assert_eq!(r.player, PlayerId(1));
    assert_eq!(r.options[0], Choice::Accept);
    yes.step(0).unwrap();
    assert_eq!(yes.state().player(PlayerId(0)).life, before + 1000);
    assert!(until_asked(&mut yes, 10).is_none(), "asked for more");
    assert!(!yes.is_over());

    engine.step(0).unwrap();
    assert!(until_asked(&mut engine, 10).is_none(), "asked again");
}

/// A stopped loop leaves the opponent with priority, and may be taken up
/// again.
#[test]
fn an_opponent_with_nothing_to_do_stops_a_loop_once() {
    let pool = with_cards(FREE_LIFE);
    let mut engine = start(&pool, FOUNTAIN);
    until_asked(&mut engine, 10).expect("asked");
    let before = engine.state().player(PlayerId(0)).life;
    engine.step(100).unwrap();
    // After 5.
    engine.step(6).unwrap();
    let d = engine.current().decision().unwrap();
    assert_eq!(d.player, PlayerId(1));
    assert_eq!(d.kind, DecisionKind::PriorityAction);
    assert_eq!(engine.state().player(PlayerId(0)).life, before + 5);
    assert_eq!(engine.state().stack.len(), 1);
    // They have nothing but a pass, so it was no reason to stop, and the
    // next time they aren't asked.
    until_asked(&mut engine, 10).expect("asked again");
    let before = engine.state().player(PlayerId(0)).life;
    engine.step(100).unwrap();
    assert_eq!(engine.state().player(PlayerId(0)).life, before + 100);
}

/// CR 732.2c: one who has something else to do must do it.
#[test]
fn a_player_who_stops_a_loop_may_not_pass() {
    let pool = with_cards(FREE_LIFE);
    let text = FOUNTAIN.replace(
        "  library A",
        "  battlefield B: \"Mountain\"\n  hand B: \"Lightning Bolt\"\n  library A",
    );
    let mut engine = start(&pool, &text);
    until_asked(&mut engine, 10).expect("asked");
    engine.step(100).unwrap();
    engine.step(1).unwrap();
    let mut sim = engine.clone();
    sim.determinize(PlayerId(1), 3);
    for e in [&engine, &sim] {
        let d = e.current().decision().unwrap();
        assert_eq!(d.player, PlayerId(1));
        assert!(d.options.iter().any(|c| matches!(c, Choice::Cast(_))));
        assert!(!d.options.contains(&Choice::Pass));
    }
}

/// Chance in the cycle, even chance that changed nothing (CR 732.2a).
#[test]
fn a_loop_left_to_chance_is_not_offered() {
    for effect in [
        "flip coin; if you win the flip, you gain 1 life",
        "shuffle library; you gain 1 life",
        "you draws 1 cards; you gain 1 life",
    ] {
        let pool = with_cards(&format!(
            "card \"Test Fountain\" {{\n  cost {{1}}\n  type Artifact\n  activated {{0}}: {effect}\n}}\n"
        ));
        let mut engine = start(&pool, FOUNTAIN);
        assert!(until_asked(&mut engine, 12).is_none(), "{effect}");
        assert!(!engine.is_over());
    }
}

/// A copy with the hidden cards redrawn asks the same question, and going
/// on from it works.
#[test]
fn determinizing_keeps_the_question() {
    let pool = with_cards(FREE_LIFE);
    let mut engine = start(&pool, FOUNTAIN);
    until_asked(&mut engine, 10).expect("asked");
    let mut sim = engine.clone();
    sim.determinize(PlayerId(0), 7);
    assert!(sim.loop_question());
    let life = sim.state().player(PlayerId(0)).life;
    sim.step(9).unwrap();
    sim.determinize(PlayerId(1), 8);
    assert_eq!(
        sim.current().decision().unwrap().kind,
        DecisionKind::LoopResponse { count: 9 }
    );
    sim.step(0).unwrap();
    assert_eq!(sim.state().player(PlayerId(0)).life, life + 9);
    // The same answers give the same game.
    let mut again = engine.clone();
    again.step(9).unwrap();
    again.step(0).unwrap();
    engine.step(9).unwrap();
    engine.step(0).unwrap();
    assert_eq!(engine.history(), again.history());
}
