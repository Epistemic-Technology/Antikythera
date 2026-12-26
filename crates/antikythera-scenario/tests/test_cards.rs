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

/// Two effects that must deal back the damage they prevent (Comeuppance's
/// form) never stop: the game is a draw (CR 104.4b), and the native stack
/// doesn't overflow.
#[test]
fn a_mandatory_loop_of_prevented_damage_is_a_draw() {
    run_with(
        r#"card "Test Rebuke" {
  cost {W}
  type Instant
  spell: prevent all damage to you and permanent you control this turn from permanent you don't control if { deal that much damage to controller of that source }
}
card "Test Mirror" {
  cost {W}
  type Enchantment
  replace damage to you: prevent and {
    this deals that much damage to each opponent
  }
}
"#,
        r#"
scenario "one of them deals the damage back once" {
  battlefield A: "Plains"
  battlefield B: "Mountain"
  hand A: "Test Rebuke"
  hand B: "Shock"
  start turn 1 A precombat_main
  turn 1 A: cast "Test Rebuke"
  turn 1 begin_combat B: cast "Shock" targeting player A
  run_to turn 1 postcombat_main
  assert life A 20
  assert life B 18
}

scenario "two of them never stop" {
  battlefield A: "Plains"
  battlefield B: "Mountain", "Plains"
  hand A: "Test Rebuke"
  hand B: "Shock", "Test Rebuke"
  start turn 1 A precombat_main
  turn 1 A: cast "Test Rebuke"
  turn 1 begin_combat B: cast "Test Rebuke"
  turn 1 begin_combat B: wait
  turn 1 begin_combat B: cast "Shock" targeting player A
  run_to turn 1 postcombat_main
  assert draw
}

scenario "two static ones never stop, in combat" {
  battlefield A: "Test Mirror", "Grizzly Bears"
  battlefield B: "Test Mirror"
  turn 1 A: attack "Grizzly Bears"
  run_to turn 1 postcombat_main
  assert draw
}
"#,
    );
}

/// `this or outlaw`, `this or historic`: words that stand for several
/// alternatives keep them all beside `this` (`trigger_obj`), as the permanent
/// enters and, by its last known information, as it dies.
#[test]
fn this_or_a_word_of_several_alternatives() {
    run_with(
        r#"card "Test Hideout" {
  cost {1}
  type Enchantment
  triggered whenever this or outlaw you control enters: you gain 1 life
}
card "Test Boss" {
  cost {1}{B}
  type Creature — Human
  pt 2/2
  triggered whenever this or nontoken outlaw you control dies: you gain 1 life
}
"#,
        r#"
scenario "this itself, and an outlaw of each type" {
  battlefield A: 20 "Swamp", 6 "Mountain", 6 "Island"
  hand A: "Test Hideout", "Royal Assassin", "Molting Harpy", "Spyglass Siren", "Zulaport Duelist", "Spiteful Hexmage"
  turn 1 A: cast "Test Hideout"
  turn 1 A: wait
  turn 1 A: cast "Royal Assassin"
  turn 1 A: wait
  turn 1 A: cast "Molting Harpy"
  turn 1 A: wait
  turn 1 A: cast "Spyglass Siren"
  turn 1 A: wait
  turn 1 A: cast "Zulaport Duelist"
  turn 1 A: wait
  turn 1 A: cast "Spiteful Hexmage"
  run_to turn 1 postcombat_main
  assert life A 26
}

scenario "not a creature that is no outlaw" {
  battlefield A: "Test Hideout", 2 "Forest"
  hand A: "Grizzly Bears"
  turn 1 A: cast "Grizzly Bears"
  run_to turn 1 postcombat_main
  assert battlefield A contains "Grizzly Bears"
  assert life A 20
}

scenario "a Warlock, the last alternative, and this die" {
  battlefield A: "Test Boss", "Spiteful Hexmage", "Grizzly Bears", 4 "Swamp"
  hand A: "Damnation"
  turn 1 A: cast "Damnation"
  run_to turn 1 postcombat_main
  assert graveyard A contains "Spiteful Hexmage"
  assert life A 22
}
"#,
    );
}
