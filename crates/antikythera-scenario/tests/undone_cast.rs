//! A cast that turns out to be illegal is reversed, and the card goes back
//! to where it was (CR 733.1). Postmortem Lunge ("Return target creature
//! card with mana value X from your graveyard") is offered with too little
//! mana for the X its only target needs, and is undone when X is to be
//! chosen; a scenario can't script a cast that isn't completed.

use std::sync::Arc;

use antikythera_core::decision::{Choice, ChoiceId};
use antikythera_core::state::Zone;

/// Casts what is offered on turn 1, and gives the zones that cards named
/// Postmortem Lunge are in after each cast of it.
fn play(text: &str) -> Vec<Vec<Zone>> {
    const LUNGE: &str = "Postmortem Lunge";
    let pool = Arc::new(antikythera_dsl::builtin_pool());
    let sc = antikythera_scenario::parse(text).expect("scenario parses");
    let mut engine = antikythera_scenario::start_engine(&pool, &sc[0]).expect("engine starts");
    let mut seen = Vec::new();
    for _ in 0..40 {
        let Some(d) = engine.current().decision().cloned() else {
            break;
        };
        if engine.state().turn_number > 1 {
            break;
        }
        let state = engine.state();
        let named = |c: &Choice| {
            c.card()
                .map(|id| pool.get(state.objects[id].def).name.to_string())
        };
        let cast = d.options.iter().position(|c| named(c).is_some());
        let lunge = cast.is_some_and(|i| named(&d.options[i]).as_deref() == Some(LUNGE));
        let pass = d.options.iter().position(|c| *c == Choice::Pass);
        let pick = cast.or(pass).unwrap_or(0);
        engine
            .step(ChoiceId::try_from(pick).unwrap())
            .expect("legal choice");
        if lunge {
            let zones = engine.state().objects.values();
            seen.push(
                zones
                    .filter(|o| pool.get(o.def).name == LUNGE)
                    .map(|o| o.zone)
                    .collect(),
            );
        }
    }
    seen
}

#[test]
fn back_on_top_of_the_library() {
    let seen = play(
        r#"scenario "Future Sight" {
  battlefield A: "Future Sight", 2 "Swamp"
  graveyard A: "Hill Giant"
  library A: "Postmortem Lunge", "Forest"
  run_to turn 1 cleanup
}
"#,
    );
    assert!(!seen.is_empty(), "the cast was never offered");
    assert!(seen.len() < 5, "offered again and again");
    assert!(seen.iter().all(|z| *z == [Zone::Library]), "{seen:?}");
}

#[test]
fn back_in_exile_with_its_permission() {
    let seen = play(
        r#"scenario "Light Up the Stage" {
  battlefield A: 3 "Mountain", 2 "Swamp"
  graveyard A: "Hill Giant"
  hand A: "Light Up the Stage"
  library A: "Postmortem Lunge", "Forest", "Forest"
  run_to turn 1 cleanup
}
"#,
    );
    // Offered again in a later step: the permission still covers it.
    assert!((2..10).contains(&seen.len()), "{seen:?}");
    assert!(seen.iter().all(|z| *z == [Zone::Exile]), "{seen:?}");
}
