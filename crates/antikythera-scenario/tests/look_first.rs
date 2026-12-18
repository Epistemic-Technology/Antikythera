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
