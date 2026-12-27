//! Random games in which both players pay by hand
//! (`Engine::set_pay_by_hand`): every offered step can be carried out and
//! leaves the cost payable (the engine's assertions), and the records
//! replay.

use std::sync::Arc;

use antikythera_agents::{Agent, RandomAgent};
use antikythera_core::decision::{Choice, DecisionKind, StepResult};
use antikythera_core::engine::{Engine, GameConfig};
use antikythera_core::ids::PlayerId;
use antikythera_core::record::GameRecord;
use antikythera_dsl::builtin_pool;

#[test]
fn random_games_paid_by_hand_replay() {
    let pool = Arc::new(builtin_pool());
    let (mut steps, mut activated, mut spent, mut tapped) = (0, 0, 0, 0);
    for (n, deck) in [
        "mono-green",
        "activated",
        "slice6",
        "random:3",
        "random:8",
        "random:21",
    ]
    .into_iter()
    .enumerate()
    {
        let deck = antikythera_sim::decks::by_name_seeded(&pool, deck, 1).expect("a built-in deck");
        for seed in 0..4u64 {
            let config = GameConfig {
                decks: vec![deck.clone(), deck.clone()],
                starting_life: 20,
                seed: seed + 100 * n as u64,
                logging: false,
                sideboards: Vec::new(),
                starting_player: None,
            };
            let mut engine = Engine::new(pool.clone(), &config);
            for p in [PlayerId(0), PlayerId(1)] {
                engine.set_pay_by_hand(p, true);
            }
            let mut agents = [RandomAgent::new(seed), RandomAgent::new(seed + 1)];
            let mut made = 0;
            while let StepResult::Decision(d) = engine.current() {
                made += 1;
                if made > 4000 {
                    break;
                }
                let choice = agents[d.player.index()].choose_in(&engine, d);
                let picked = &d.options[choice as usize];
                if matches!(d.kind, DecisionKind::PayMana { .. }) {
                    assert_eq!(d.options[0], Choice::Done);
                    steps += 1;
                    match picked {
                        Choice::ActivateForMana(_) => activated += 1,
                        Choice::SpendMana { .. } => spent += 1,
                        _ => {}
                    }
                } else if matches!(picked, Choice::TapForMana { .. }) {
                    tapped += 1;
                }
                engine.step(choice).expect("an offered option is legal");
            }
            let record = GameRecord::from_engine(&engine, &pool, &config);
            assert_eq!(record.by_hand, 3);
            let again = record
                .replay(pool.clone(), false)
                .expect("the record replays");
            assert_eq!(engine.state().version, again.state().version);
        }
    }
    assert!(
        steps > 100 && spent > 0 && tapped > 0,
        "{steps} {activated} {spent} {tapped}"
    );
}
