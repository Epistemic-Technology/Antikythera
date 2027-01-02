//! What the greedy agent does with ordinary cards, each from a small
//! position: it judges effects by what they do and to whom, and never by
//! the card's name.

use std::sync::Arc;

use antikythera_agents::GreedyAgent;
use antikythera_agents::seat::{self, Controller, Rules};
use antikythera_core::engine::Engine;
use antikythera_core::ids::{ObjId, PlayerId};

const A: PlayerId = PlayerId(0);
const B: PlayerId = PlayerId(1);

/// Greedy agents play the position `setup` from A's turn 3 until turn
/// `until` begins.
fn play(setup: &str, until: u32) -> Engine {
    let pool = Arc::new(antikythera_dsl::builtin_pool());
    let text = format!("scenario \"greedy\" {{\n{setup}\n  start turn 3 A precombat_main\n}}\n");
    let sc = antikythera_scenario::parse(&text).expect("scenario parses");
    let mut engine = antikythera_scenario::start_engine(&pool, &sc[0]).expect("engine starts");
    let (mut a, mut b) = (GreedyAgent::default(), GreedyAgent::default());
    let mut seats: [&mut dyn Controller; 2] = [&mut a, &mut b];
    let stop = |e: &Engine| e.state().turn_number >= until;
    let rules = Rules {
        max_decisions: 2_000,
        automatic: None,
        stop: Some(&stop),
    };
    seat::play(&mut engine, &mut seats, &rules, &mut Vec::new()).expect("legal play");
    engine
}

fn named(engine: &Engine, ids: &[ObjId], name: &str) -> usize {
    let st = engine.state();
    ids.iter()
        .filter(|id| st.def_of(**id).is_some_and(|d| d.name == name))
        .count()
}

fn on_battlefield(engine: &Engine, p: PlayerId, name: &str) -> usize {
    let ids: Vec<ObjId> = engine.state().permanents_of(p).collect();
    named(engine, &ids, name)
}

#[test]
fn cracks_a_fetch_land_with_something_to_find() {
    let e = play(
        r#"  battlefield A: "Flooded Strand"
  library A: 3 "Mountain", "Island", 3 "Mountain"
  library B: 5 "Mountain""#,
        4,
    );
    assert_eq!(on_battlefield(&e, A, "Flooded Strand"), 0);
    assert_eq!(on_battlefield(&e, A, "Island"), 1);
    // Nothing to find: the land stays.
    let e = play(
        r#"  battlefield A: "Flooded Strand"
  library A: 6 "Mountain"
  library B: 5 "Mountain""#,
        4,
    );
    assert_eq!(on_battlefield(&e, A, "Flooded Strand"), 1);
}

#[test]
fn uses_spare_mana_for_a_land_search_to_hand() {
    let e = play(
        r#"  battlefield A: 2 "Forest", "Expedition Map"
  library A: 6 "Grizzly Bears", "Urza's Tower", 6 "Grizzly Bears"
  library B: 5 "Mountain""#,
        4,
    );
    assert_eq!(on_battlefield(&e, A, "Expedition Map"), 0);
}

#[test]
fn casts_a_pact_only_when_it_can_pay() {
    let pact = |forests: u32, pacts: u32, until: u32| {
        play(
            &format!(
                r#"  battlefield A: {forests} "Forest"
  hand A: {pacts} "Summoner's Pact"
  library A: 6 "Forest", 2 "Craw Wurm", 6 "Forest"
  library B: 9 "Mountain""#
            ),
            until,
        )
    };
    let poor = pact(2, 1, 6);
    assert_eq!(
        named(&poor, &poor.state().player(A).hand, "Summoner's Pact"),
        1
    );
    assert!(!pact(6, 2, 6).is_over(), "the Pact was paid for");
    let rich = pact(6, 2, 4);
    assert_eq!(
        named(&rich, &rich.state().player(A).hand, "Summoner's Pact"),
        1,
        "the mana for one is not there for two"
    );
}

#[test]
fn a_pump_below_zero_is_removal() {
    let e = play(
        r#"  battlefield A: 3 "Swamp", "Hill Giant"
  battlefield B: "Serra Angel"
  hand A: "Dismember"
  library A: 5 "Swamp"
  library B: 5 "Mountain""#,
        4,
    );
    assert_eq!(on_battlefield(&e, A, "Hill Giant"), 1);
    assert_eq!(on_battlefield(&e, B, "Serra Angel"), 0);
}

#[test]
fn pays_the_energy_that_kills_and_no_more() {
    let e = play(
        r#"  battlefield A: "Mountain"
  battlefield B: "Grizzly Bears"
  hand A: "Galvanic Discharge"
  library A: 5 "Plains"
  library B: 5 "Mountain""#,
        4,
    );
    assert_eq!(on_battlefield(&e, B, "Grizzly Bears"), 0);
    assert_eq!(e.state().player(A).energy, 1);
}

#[test]
fn gives_itself_what_helps_a_player() {
    let e = play(
        r#"  battlefield A: 5 "Wastes"
  hand A: "Kozilek's Command"
  library A: 9 "Wastes"
  library B: 9 "Mountain""#,
        4,
    );
    assert_eq!(e.state().creatures_of(B).count(), 0);
    assert_eq!(e.state().creatures_of(A).count(), 3);
}

#[test]
fn counters_a_spell_and_cycles_what_it_cannot_cast() {
    let e = play(
        r#"  battlefield A: 2 "Swamp", 2 "Forest"
  battlefield B: 2 "Island"
  hand A: "Hill Giant", "Grizzly Bears", "Street Wraith"
  hand B: "Counterspell", "Striped Riverwinder"
  library A: 15 "Swamp"
  library B: 15 "Island""#,
        4,
    );
    let st = e.state();
    assert_eq!(on_battlefield(&e, A, "Grizzly Bears"), 0);
    assert_eq!(named(&e, &st.player(A).graveyard, "Grizzly Bears"), 1);
    assert_eq!(named(&e, &st.player(B).graveyard, "Counterspell"), 1);
    // {U}: cycled at the end of turn or once there is mana for it.
    let e = play(
        r#"  battlefield A: "Island"
  hand A: "Striped Riverwinder"
  library A: 15 "Swamp"
  library B: 15 "Island""#,
        4,
    );
    assert_eq!(
        named(&e, &e.state().player(A).graveyard, "Striped Riverwinder"),
        1
    );
}

#[test]
fn plots_a_small_creature_with_haste_and_casts_it_later() {
    let setup = r#"  battlefield A: 2 "Mountain"
  hand A: "Slickshot Show-Off"
  library A: 9 "Plains"
  library B: 9 "Mountain""#;
    let plotted = play(setup, 4);
    assert_eq!(on_battlefield(&plotted, A, "Slickshot Show-Off"), 0);
    assert_eq!(
        named(
            &plotted,
            &plotted.state().player(A).hand,
            "Slickshot Show-Off"
        ),
        0
    );
    assert_eq!(on_battlefield(&play(setup, 6), A, "Slickshot Show-Off"), 1);
}

#[test]
fn keeps_its_last_life_and_an_x_of_nothing() {
    let e = play(
        r#"  life A 2
  battlefield A: "Mountain"
  hand A: "Steam Vents", "Walking Ballista"
  library A: 5 "Plains"
  library B: 5 "Mountain""#,
        4,
    );
    let st = e.state();
    assert_eq!(st.player(A).life, 2);
    assert_eq!(on_battlefield(&e, A, "Steam Vents"), 1);
    assert_eq!(named(&e, &st.player(A).hand, "Walking Ballista"), 1);
}

#[test]
fn does_not_aim_at_what_it_sacrifices() {
    let e = play(
        r#"  battlefield A: "Yawgmoth, Thran Physician", "Memnite"
  library A: 15 "Plains"
  library B: 15 "Mountain""#,
        4,
    );
    // A card is worth more than Memnite and a life; aimed at Memnite the
    // ability would fizzle and draw nothing.
    assert_eq!(on_battlefield(&e, A, "Memnite"), 0);
    assert_eq!(e.state().player(A).library.len(), 14);
    assert_eq!(e.state().player(A).life, 19);
}
