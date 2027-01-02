//! A cast that turns out to be illegal is reversed, and the card goes back
//! to where it was (CR 733.1). Rolling Thunder ({X}{R}{R}) is offered with
//! two Mountains while an opponent has Void Winnower ("Your opponents can't
//! cast spells with even mana values"), and is undone as the only X it can
//! be paid for, 0, makes its mana value 2 (KNOWN-ISSUES.md, "A few spells
//! are still offered"); a scenario can't script a cast that isn't completed.

use std::sync::Arc;

use antikythera_core::decision::{Choice, ChoiceId};
use antikythera_core::state::Zone;

/// Casts what is offered on turn 1, and gives the zones that cards named
/// Rolling Thunder are in after each cast of it.
fn play(text: &str) -> Vec<Vec<Zone>> {
    const UNDONE: &str = "Rolling Thunder";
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
                .map(|id| pool.get(state.objects[id].def).name.clone())
        };
        let cast = d.options.iter().position(|c| named(c).is_some());
        let undone = cast.is_some_and(|i| named(&d.options[i]).as_deref() == Some(UNDONE));
        let pass = d.options.iter().position(|c| *c == Choice::Pass);
        let pick = cast.or(pass).unwrap_or(0);
        engine
            .step(ChoiceId::try_from(pick).unwrap())
            .expect("legal choice");
        if undone {
            let zones = engine.state().objects.values();
            seen.push(
                zones
                    .filter(|o| pool.get(o.def).name == UNDONE)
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
  battlefield A: "Future Sight", 2 "Mountain"
  battlefield B: "Void Winnower"
  library A: "Rolling Thunder", "Forest"
  run_to turn 1 cleanup
}
"#,
    );
    assert!(!seen.is_empty(), "the cast was never offered");
    assert!(seen.len() < 5, "offered again and again");
    assert!(seen.iter().all(|z| *z == [Zone::Library]), "{seen:?}");
}

// The other card exiled is no land: with a third, X could be 1.
#[test]
fn back_in_exile_with_its_permission() {
    let seen = play(
        r#"scenario "Light Up the Stage" {
  battlefield A: 5 "Mountain"
  battlefield B: "Void Winnower"
  hand A: "Light Up the Stage"
  library A: "Rolling Thunder", "Colossal Dreadmaw", "Forest"
  run_to turn 1 cleanup
}
"#,
    );
    // Offered again in a later step: the permission still covers it.
    assert!((2..10).contains(&seen.len()), "{seen:?}");
    assert!(seen.iter().all(|z| *z == [Zone::Exile]), "{seen:?}");
}
