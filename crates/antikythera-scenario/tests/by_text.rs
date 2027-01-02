//! The lines converted `XMage` tests use: abilities named by their text, ways
//! of casting in a `check`, and what is or isn't on the stack.

use std::sync::Arc;

fn failure(text: &str) -> Option<String> {
    let pool = Arc::new(antikythera_dsl::builtin_pool());
    let parsed = antikythera_scenario::parse(text).expect("parses");
    parsed
        .iter()
        .find_map(|s| antikythera_scenario::run(&pool, s).failure)
        .map(|f| f.message)
}

#[test]
fn an_ability_by_its_text() {
    let text = r#"scenario "text" {
  battlefield A: "Prodigal Sorcerer"
  turn 1 A: check can_activate ability "{T}: {this} deals 1 damage"
  turn 1 A: check cannot_activate ability "{T}: {this} deals 2 damage"
  turn 1 A: activate ability "{T}: {this} deals" targeting player B
  run_to turn 1 end
  assert life B 19
}"#;
    assert_eq!(failure(text), None);
    let wrong = text.replace("cannot_activate", "can_activate");
    assert!(failure(&wrong).is_some_and(|m| m.contains("is not legal")));
}

#[test]
fn a_way_of_casting_and_a_special_action() {
    let text = r#"scenario "ways" {
  battlefield A: 3 "Island"
  hand A: "Cyclonic Rift", "Willbender"
  turn 1 A: check can_cast "Willbender" face_down
  turn 1 A: check cannot_cast "Cyclonic Rift" overloaded
  turn 1 A: cast "Willbender" face_down
  turn 1 A: wait
  turn 1 A: check cannot_unmorph "Willbender"
  run_to turn 1 end
  assert battlefield A contains "face-down creature"
}"#;
    assert_eq!(failure(text), None);
}

#[test]
fn not_in_response_waits_for_the_spell_to_leave() {
    let text = r#"scenario "not in response" {
  battlefield A: 3 "Mountain"
  hand A: 3 "Lightning Bolt"
  turn 1 A: cast "Lightning Bolt" targeting player B
  turn 1 A: cast "Lightning Bolt" targeting player B in response to "Lightning Bolt"
  turn 1 A: cast "Lightning Bolt" targeting player B not in response to "Lightning Bolt"
  run_to turn 1 end
  assert life B 11
}"#;
    assert_eq!(failure(text), None);
}
