//! "Each player discards a card" (Liliana of the Veil's +1), driven choice
//! by choice: the scenario runner answers a decision whoever it comes to
//! first, so it can't check the order. CR 101.4: each player in turn order
//! from the active player chooses, then the cards are discarded at once.

use std::sync::Arc;

use antikythera_core::card::AbilityDef;
use antikythera_core::decision::{Choice, ChoiceId, DecisionKind};
use antikythera_core::ids::PlayerId;

#[test]
fn each_player_chooses_in_turn_order_then_all_discard() {
    let pool = Arc::new(antikythera_dsl::builtin_pool());
    let text = r#"scenario "discard order" {
  battlefield B: "Liliana of the Veil"
  hand A: "Forest", "Lightning Bolt"
  hand B: "Shock", "Island"
  start turn 2 B precombat_main
  run_to turn 2 end
}
"#;
    let sc = antikythera_scenario::parse(text).expect("scenario parses");
    let mut engine = antikythera_scenario::start_engine(&pool, &sc[0]).expect("engine starts");
    let (a, b) = (PlayerId(0), PlayerId(1));
    let mut activated = false;
    // Who chose, and the two hand sizes as they chose.
    let mut asked: Vec<(PlayerId, usize, usize)> = Vec::new();
    for _ in 0..100 {
        let Some(d) = engine.current().decision().cloned() else {
            break;
        };
        let st = engine.state();
        let idx = if d.kind == DecisionKind::Discard {
            asked.push((d.player, st.player(a).hand.len(), st.player(b).hand.len()));
            0
        } else if !activated && d.player == b {
            let plus = d.options.iter().position(|c| {
                matches!(c, Choice::Activate { ability, .. }
                    if matches!(st.pool.ability(*ability),
                        AbilityDef::Activated(x) if x.text.starts_with("+1")))
            });
            match plus {
                Some(i) => {
                    activated = true;
                    i
                }
                None => panic!("Liliana's +1 not offered: {:?}", d.options),
            }
        } else if activated && st.stack.is_empty() {
            break;
        } else {
            d.options
                .iter()
                .position(|c| *c == Choice::Pass)
                .unwrap_or(0)
        };
        engine
            .step(ChoiceId::try_from(idx).unwrap())
            .expect("legal choice");
    }
    // B, the active player, chooses first; A chooses before B's card has
    // left B's hand.
    assert_eq!(asked, vec![(b, 2, 2), (a, 2, 2)]);
    let st = engine.state();
    assert_eq!(st.player(a).hand.len(), 1);
    assert_eq!(st.player(b).hand.len(), 1);
    assert_eq!(st.player(a).graveyard.len(), 1);
    assert_eq!(st.player(b).graveyard.len(), 1);
}
