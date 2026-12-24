//! A modal spell with no mode that can be chosen (CR 700.2a, 601.2b) is
//! not offered, and carrying its cast out anyway undoes it (CR 733.1)
//! rather than panicking. The legality check
//! (`Engine::legality_disagreements`) casts every unoffered card in hand,
//! which a scenario can't.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use antikythera_core::decision::{Choice, ChoiceId};

static PANICS: AtomicUsize = AtomicUsize::new(0);

#[test]
fn a_modal_cast_with_no_mode_is_undone_not_a_panic() {
    let pool = Arc::new(antikythera_dsl::builtin_pool());
    // Abrade: "Choose one — Abrade deals 3 damage to target creature; or
    // destroy target artifact." Neither is on the battlefield.
    let text = r#"scenario "no mode" {
  battlefield A: 2 "Mountain"
  hand A: "Abrade"
  run_to turn 1 cleanup
}
"#;
    let sc = antikythera_scenario::parse(text).expect("scenario parses");
    let mut engine = antikythera_scenario::start_engine(&pool, &sc[0]).expect("engine starts");
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {
        PANICS.fetch_add(1, Ordering::Relaxed);
    }));
    let mut found = Vec::new();
    let mut checked = 0;
    for _ in 0..12 {
        let Some(d) = engine.current().decision().cloned() else {
            break;
        };
        assert!(
            d.options.iter().all(|c| c.card().is_none()),
            "Abrade is offered with no creature and no artifact"
        );
        found.extend(engine.legality_disagreements());
        checked += 1;
        let pass = d
            .options
            .iter()
            .position(|c| *c == Choice::Pass)
            .unwrap_or(0);
        engine
            .step(ChoiceId::try_from(pass).unwrap())
            .expect("legal choice");
    }
    std::panic::set_hook(hook);
    assert!(checked >= 6, "only {checked} decisions checked");
    assert!(found.is_empty(), "disagreements: {found:?}");
    assert_eq!(
        PANICS.load(Ordering::Relaxed),
        0,
        "carrying out the unoffered cast panicked"
    );
}
