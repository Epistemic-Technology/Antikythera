//! Birthing Ritual: "look at the top seven cards of your library. Then you
//! may sacrifice a creature." The player decides with the seven cards
//! seen; the scenario runner can't check what a player knows as they
//! decide.

use std::sync::Arc;

use antikythera_core::decision::{Choice, ChoiceId};
use antikythera_core::ids::PlayerId;

#[test]
fn birthing_ritual_shows_the_top_seven_before_the_sacrifice() {
    let pool = Arc::new(antikythera_dsl::builtin_pool());
    let text = r#"scenario "look first" {
  battlefield A: "Birthing Ritual", "Grizzly Bears"
  library A: "Hill Giant", "Serra Angel", "Centaur Courser", "Plains", "Plains", "Plains", "Plains", "Island"
  run_to turn 1 cleanup
}
"#;
    let sc = antikythera_scenario::parse(text).expect("scenario parses");
    let mut engine = antikythera_scenario::start_engine(&pool, &sc[0]).expect("engine starts");
    let a = PlayerId(0);
    for _ in 0..100 {
        let Some(d) = engine.current().decision().cloned() else {
            break;
        };
        if d.options.iter().any(|c| matches!(c, Choice::Sacrifice(_))) {
            let st = engine.state();
            let lib = &st.player(a).library;
            // The bottom card (the eighth from the top) is not seen.
            assert!(!st.knows(a, lib[0]), "the eighth card is not looked at");
            for id in lib.iter().rev().take(7) {
                assert!(
                    st.knows(a, *id),
                    "a top-seven card is not known as A decides"
                );
            }
            return;
        }
        let idx = d
            .options
            .iter()
            .position(|c| *c == Choice::Pass)
            .unwrap_or(0);
        engine
            .step(ChoiceId::try_from(idx).unwrap())
            .expect("legal choice");
    }
    panic!("Birthing Ritual's sacrifice was never asked");
}

/// CR 401.5: with the top card revealed (Future Sight), a spell cast from
/// the top makes a new top card, which stays hidden until the spell is
/// cast.
#[test]
fn a_new_top_card_is_hidden_until_the_spell_is_cast() {
    let pool = Arc::new(antikythera_dsl::builtin_pool());
    let text = r#"scenario "top hidden" {
  battlefield A: "Future Sight", "Mountain"
  library A: "Lightning Bolt", "Island", "Forest"
  start turn 1 A precombat_main
  run_to turn 1 end
}
"#;
    let sc = antikythera_scenario::parse(text).expect("scenario parses");
    let mut engine = antikythera_scenario::start_engine(&pool, &sc[0]).expect("engine starts");
    let (a, b) = (PlayerId(0), PlayerId(1));
    let bolt = *engine.state().player(a).library.last().expect("a library");
    assert!(
        engine.state().knows(b, bolt),
        "Future Sight reveals the top card"
    );
    let dec = engine.current().decision().cloned().expect("a decision");
    let i = dec
        .options
        .iter()
        .position(|c| *c == Choice::Cast(bolt))
        .expect("the bolt is castable from the top");
    engine.step(ChoiceId::try_from(i).unwrap()).expect("legal");
    // Choosing the bolt's target: the cast is not complete.
    let dec = engine.current().decision().cloned().expect("a decision");
    assert!(dec.options.iter().any(|c| matches!(c, Choice::Target(_))));
    let island = *engine.state().player(a).library.last().expect("a library");
    for p in [a, b] {
        assert!(
            !engine.state().knows(p, island),
            "the new top card is hidden while casting"
        );
    }
    let t = dec
        .options
        .iter()
        .position(
            |c| matches!(c, Choice::Target(antikythera_core::state::Target::Player(q)) if *q == b),
        )
        .expect("player B is a target");
    engine.step(ChoiceId::try_from(t).unwrap()).expect("legal");
    // Cast (paid with the Mountain): the new top is revealed.
    for _ in 0..5 {
        if !engine.state().stack.is_empty()
            && engine
                .current()
                .decision()
                .is_some_and(|d| d.options.contains(&Choice::Pass))
        {
            break;
        }
        engine.step(0).expect("legal");
    }
    assert!(!engine.state().stack.is_empty(), "the bolt is on the stack");
    for p in [a, b] {
        assert!(
            engine.state().knows(p, island),
            "the new top card is revealed once cast"
        );
    }
}
