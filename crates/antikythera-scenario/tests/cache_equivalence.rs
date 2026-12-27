//! Cache equivalence over the scenario corpus: every scenario runs with
//! cache verification on (`antikythera_core::state::set_verify_cache`), so
//! each use of the characteristics cache is checked against a fresh layer
//! pass. A stale cache fails its scenario with a report of the first
//! difference.
//!
//! Verification is a switch for the whole process, which is why this is a
//! test binary of its own.

use std::sync::Arc;

use antikythera_dsl::builtin_pool;
use antikythera_scenario::{corpus_dir, default_jobs, find_files, run_files};

/// Files left out: verification makes each cache read cost a layer pass, and
/// these build boards of a thousand permanents. The `corpus` test runs them.
const TOO_SLOW: &[&str] = &["agents/audit-R30-growing-loop.scn"];

#[test]
fn corpus_passes_with_cache_verification() {
    antikythera_core::state::set_verify_cache(true);
    let pool = Arc::new(builtin_pool());
    let files: Vec<_> = find_files(&corpus_dir())
        .into_iter()
        .filter(|f| !TOO_SLOW.iter().any(|slow| f.ends_with(slow)))
        .collect();
    assert!(
        !files.is_empty(),
        "no scenario files under {}",
        corpus_dir().display()
    );
    let mut failures = Vec::new();
    let mut total = 0;
    run_files(&pool, &files, default_jobs(), |path, reports| {
        let reports = match reports {
            Ok(r) => r,
            Err(e) => {
                failures.push(e.to_string());
                return;
            }
        };
        for r in reports {
            total += 1;
            if let Some(f) = &r.failure {
                failures.push(format!(
                    "{}:{}: \"{}\": {}",
                    path.display(),
                    f.line,
                    r.name,
                    f.message
                ));
            }
        }
    });
    eprintln!("{total} scenarios in {} files, verified", files.len());
    assert!(
        failures.is_empty(),
        "{} scenario failure(s) with cache verification on:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The check itself: a counter put on a creature without `cbump` leaves
/// the cache stale, and the next lookup reports the creature and its power.
#[test]
fn a_stale_cache_is_reported() {
    use antikythera_core::card::CounterKind;

    antikythera_core::state::set_verify_cache(true);
    let pool = Arc::new(builtin_pool());
    let text = r#"scenario "stale cache" {
  battlefield A: "Grizzly Bears", "Glorious Anthem"
  start turn 1 A precombat_main
}
"#;
    let sc = antikythera_scenario::parse(text).expect("scenario parses");
    let engine = antikythera_scenario::start_engine(&pool, &sc[0]).expect("engine starts");
    let mut state = engine.state().clone();
    let bears = *state
        .battlefield
        .iter()
        .find(|id| state.obj_name(&state.objects[**id]) == "Grizzly Bears")
        .expect("the Bears");
    assert_eq!(state.characteristics(bears).map(|c| c.power), Some(3));
    // The change `GameState::cbump` should have followed.
    state.objects[bears].add_counters(CounterKind::PlusOnePlusOne, 1);
    state.bump();
    let report = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        state.characteristics(bears)
    }))
    .expect_err("the stale cache is caught");
    let report = report.downcast_ref::<String>().expect("a report");
    assert!(
        report.contains("object: Grizzly Bears") && report.contains("power: cached 3, fresh 4"),
        "{report}"
    );
    // After the bump it missed, the cache agrees again.
    state.cbump();
    assert_eq!(state.characteristics(bears).map(|c| c.power), Some(4));
}
