//! Scenarios for forms no corpus card uses yet: each loads a test card
//! into a copy of the built-in pool and runs a scenario with it.

use std::sync::Arc;

use antikythera_dsl::builtin_pool;

/// Run every scenario in `scenarios` with the cards in `cards` added to
/// the built-in pool; panics with the failures.
fn run_with(cards: &str, scenarios: &str) {
    let mut pool = builtin_pool();
    antikythera_dsl::load_into(&mut pool, cards).expect("test card loads");
    let pool = Arc::new(pool);
    let parsed = antikythera_scenario::parse(scenarios).expect("scenario parses");
    let failures: Vec<String> = parsed
        .iter()
        .map(|sc| antikythera_scenario::run(&pool, sc))
        .filter_map(|r| {
            r.failure
                .map(|f| format!("\"{}\": line {}: {}", r.name, f.line, f.message))
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// `this attacked this combat` (`SourceHistory::AttackedThisCombat`): an
/// attack in an earlier combat phase this turn doesn't count.
#[test]
fn attacked_this_combat_is_the_current_combat() {
    run_with(
        r#"card "Test Raider" {
  cost {1}{G}
  type Creature — Elf Scout
  pt 2/2
  triggered whenever creature you control attacks if this attacked this combat: you gain 1 life
}
"#,
        r#"
scenario "both attack in the first combat, only the Bears in the second" {
  battlefield A: "Test Raider", "Grizzly Bears", 4 "Mountain", 2 "Forest"
  hand A: "Full Throttle"
  turn 1 A: cast "Full Throttle"
  turn 1 declare_attackers A: attack "Test Raider", "Grizzly Bears"
  turn 1 declare_attackers combat 2 A: attack "Grizzly Bears"
  turn 1 declare_attackers combat 3 A: attack "Grizzly Bears"
  run_to turn 1 end
  assert life A 22
  assert life B 12
}

scenario "the Raider attacks again in the second combat" {
  battlefield A: "Test Raider", "Grizzly Bears", 4 "Mountain", 2 "Forest"
  hand A: "Full Throttle"
  turn 1 A: cast "Full Throttle"
  turn 1 declare_attackers A: attack "Grizzly Bears"
  turn 1 declare_attackers combat 2 A: attack "Test Raider", "Grizzly Bears"
  turn 1 declare_attackers combat 3 A: attack "Grizzly Bears"
  run_to turn 1 end
  assert life A 22
  assert life B 12
}
"#,
    );
}

/// CR 608.2h: the number of counters an effect removes from each of
/// several permanents is determined once, as the effect is applied, not
/// again for each one after the earlier removals changed it
/// (`remove_counters_effect`). No corpus card removes a counted number
/// from more than one permanent.
#[test]
fn a_counted_removal_from_each_is_counted_once() {
    run_with(
        r#"card "Test Leveler" {
  cost {2}
  type Artifact
  activated {T}: remove count where charge counters on this charge counters from each artifact you control
}
"#,
        r#"
scenario "the Leveler first: two come off the other artifact as well" {
  battlefield A: "Test Leveler" with 2 charge, "Ornithopter" with 3 charge
  turn 1 A: activate "Test Leveler"
  run_to turn 1 end
  assert counters "Test Leveler" charge 0
  assert counters "Ornithopter" charge 1
}

scenario "the Leveler last: the same" {
  battlefield A: "Ornithopter" with 3 charge, "Test Leveler" with 2 charge
  turn 1 A: activate "Test Leveler"
  run_to turn 1 end
  assert counters "Test Leveler" charge 0
  assert counters "Ornithopter" charge 1
}
"#,
    );
}

/// `delayed target 1: return those cards` after a phrase with two targets
/// is about both of them.
#[test]
fn those_cards_in_a_delayed_ability_are_all_the_targets() {
    run_with(
        r#"card "Test Exile" {
  cost {U}
  type Instant
  spell: exile 2 target creature you control; delayed target 1: return those cards to battlefield under its owner's control at beginning of the next end step
}
"#,
        r#"
scenario "both come back" {
  battlefield A: "Grizzly Bears", "Hill Giant", "Island"
  hand A: "Test Exile"
  start turn 1 A precombat_main
  turn 1 A: cast "Test Exile" targeting "Grizzly Bears", "Hill Giant"
  run_to turn 2 upkeep
  assert battlefield A contains "Grizzly Bears"
  assert battlefield A contains "Hill Giant"
}
"#,
    );
}
