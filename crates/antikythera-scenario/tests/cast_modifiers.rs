//! A modifier on the `cast` line of a spell an effect casts is applied or
//! fails the line: the spell is never quietly cast without it.

use std::sync::Arc;

fn failure(text: &str) -> String {
    let pool = Arc::new(antikythera_dsl::builtin_pool());
    let sc = antikythera_scenario::parse(text).expect("scenario parses");
    format!("{:?}", antikythera_scenario::run(&pool, &sc[0]).failure)
}

/// Brazen Bluff has its caster pick the card from their hand; with no
/// Swamp the kicker of Bloodchief's Thirst is never offered.
#[test]
fn kicked_on_a_spell_an_effect_casts() {
    let out = failure(
        r#"scenario "no mana for the kicker" {
  battlefield A: 2 "Mountain"
  battlefield B: 3 "Island", "Grizzly Bears"
  hand A: "Brazen Bluff", "Bloodchief's Thirst"
  hand B: "Divination"
  start turn 2 B precombat_main
  turn 2 B: cast "Divination"
  turn 2 A: cast "Brazen Bluff" targeting "Divination" in response to "Divination"
  turn 2 B: decline "Brazen Bluff"
  turn 2 A: cast "Bloodchief's Thirst" kicked targeting "Grizzly Bears"
  run_to turn 2 end
}
"#,
    );
    assert!(out.contains("without `kicked`"), "{out}");
}
