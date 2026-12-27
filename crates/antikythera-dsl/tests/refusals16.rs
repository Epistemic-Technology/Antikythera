//! Forms the sixteenth wave's bug fixes make the compiler refuse: each
//! gated Match but did something other than what it printed.

use antikythera_core::card::CardPool;

/// Load one card with `line` (an ability line) into an empty pool; the
/// error's text, if any.
fn load_card(kind: &str, line: &str) -> Result<(), String> {
    let mut pool = CardPool::new();
    let text = format!("card \"Test\" {{\n  cost {{1}}\n  type {kind}\n  {line}\n}}\n");
    antikythera_dsl::load_into(&mut pool, &text)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[test]
fn a_buyback_cost_sacrifices_a_fixed_number() {
    // "Buyback—Sacrifice three Islands." (Walk the Aeons) is a count.
    let r = load_card(
        "Sorcery",
        "buyback sacrifice 3 Island\n  spell: target player takes 1 extra turn",
    );
    assert!(r.is_ok(), "{r:?}");
    let r = load_card(
        "Sorcery",
        "buyback sacrifice land\n  spell: target player takes 1 extra turn",
    );
    assert!(r.is_ok(), "{r:?}");
}

#[test]
fn a_cost_sacrifices_permanents_of_one_filter() {
    // "Sacrifice a black creature, a red creature, and a green creature"
    // (Dragon's Herald) kept only the last filter.
    let e = load_card(
        "Creature — Goblin\n  pt 1/1",
        "activated {T}, sacrifice black creature, sacrifice red creature: you draw 1 card",
    )
    .unwrap_err();
    assert!(e.contains("one filter"), "{e}");
    let r = load_card(
        "Creature — Goblin\n  pt 1/1",
        "activated {T}, sacrifice 2 red creature: you draw 1 card",
    );
    assert!(r.is_ok(), "{r:?}");
}

#[test]
fn protection_from_a_chosen_type_needs_the_choice() {
    // "Human creatures you control have protection from creatures of the
    // chosen type." (Riders of Gavony): the static reads the type its own
    // card chose. With no creature type chosen it would protect from
    // nothing, so it is refused.
    let kind = "Creature — Human Knight\n  pt 3/3";
    let line = "static Human creature you control: has protection from creature of chosen type";
    let r = load_card(
        kind,
        &format!("as this enters choose creature type\n  {line}"),
    );
    assert!(r.is_ok(), "{r:?}");
    for text in [
        line.to_string(),
        format!("as this enters choose color\n  {line}"),
    ] {
        let e = load_card(kind, &text).unwrap_err();
        assert!(e.contains("protection"), "{e}");
    }
    let r = load_card(
        kind,
        "static Human creature you control: has protection from creature",
    );
    assert!(r.is_ok(), "{r:?}");
}

#[test]
fn do_once_each_turn_limits_a_you_may() {
    // Without a "you may" the limit limited nothing.
    let kind = "Creature — Human\n  pt 4/6";
    let e = load_card(
        kind,
        "triggered do once each turn whenever you gain life: put that much +1/+1 counters on each creature you control",
    )
    .unwrap_err();
    assert!(e.contains("do once"), "{e}");
    let r = load_card(
        kind,
        "triggered do once each turn whenever you gain life: you may put that much +1/+1 counters on each creature you control",
    );
    assert!(r.is_ok(), "{r:?}");
}

#[test]
fn a_delayed_ability_reads_the_values_of_the_target_it_is_about() {
    // "where X is that spell's mana value" in a delayed trigger about the
    // source read the delayed ability's own (missing) target: 0.
    let e = load_card(
        "Instant",
        "spell: counter target spell; delayed this: at beginning of your next first main, add X mana any combination count where mana value of that target 1",
    )
    .unwrap_err();
    assert!(e.contains("delayed"), "{e}");
    let r = load_card(
        "Instant",
        "spell: counter target spell; delayed target 1: at beginning of your next first main, add X mana any combination count where mana value of that target 1",
    );
    assert!(r.is_ok(), "{r:?}");
}

#[test]
fn a_creature_quality_after_a_type_list_is_the_creatures() {
    let r = load_card(
        "Instant",
        "spell: destroy target artifact, enchantment, or creature with flying",
    );
    assert!(r.is_ok(), "{r:?}");
    let e = load_card(
        "Instant",
        "spell: destroy target creature or artifact with flying",
    )
    .unwrap_err();
    assert!(e.contains("must end with `creature`"), "{e}");
}

#[test]
fn that_player_needs_a_player_the_event_or_a_target_names() {
    // "that player" of the card's own event is nobody.
    let kind = "Creature — Horror\n  pt 3/2";
    let e = load_card(
        kind,
        "triggered when this leaves the battlefield: that player gains 3 life",
    )
    .unwrap_err();
    assert!(e.contains("linked player"), "{e}");
    let leaves = "triggered when this leaves the battlefield: linked player gains 3 life";
    let e = load_card(kind, leaves).unwrap_err();
    assert!(e.contains("linked player"), "{e}");
    let r = load_card(
        kind,
        &format!("triggered when this enters: target player loses 3 life\n  {leaves}"),
    );
    assert!(r.is_ok(), "{r:?}");
}

#[test]
fn a_subtype_that_does_not_exist_is_refused() {
    // Emeria, the Sky Ruin's `7 Plain` printed "seven or more Plains" and
    // counted none; `Elves` (Timberwatch Elf) likewise.
    let kind = "Creature — Elf\n  pt 1/1";
    for (line, word, meant) in [
        (
            "triggered when this enters if you control 2 Plain: you draw 1 card",
            "Plain",
            "Plains",
        ),
        ("affinity for Plain", "Plain", "Plains"),
        (
            "activated {T}: target creature gets +1/+1 count where Elves on battlefield",
            "Elves",
            "Elf",
        ),
        ("static other Allie you control: +1/+1", "Allie", "Ally"),
        (
            "static non-Humna creature you control: +1/+1",
            "Humna",
            "Human",
        ),
        // Not a filter: the compiler's own check.
        (
            "static other creature you control: add subtype Zombe",
            "Zombe",
            "Zombie",
        ),
    ] {
        let e = load_card(kind, line).unwrap_err();
        assert!(e.contains(&format!("unknown subtype `{word}`")), "{e}");
        assert!(e.contains(&format!("`{meant}`")), "{e}");
    }
    // The parser's names the line.
    let e = load_card(kind, "static other Allie you control: +1/+1").unwrap_err();
    assert!(e.contains("line 5"), "{e}");
    // Plurals in "s", singulars in "s", and the batches still stand.
    for line in [
        "static other Goblins you control: +1/+1",
        "static other Cyclops you control: +1/+1",
        "static other outlaw you control: +1/+1",
        "affinity for Plains",
    ] {
        let r = load_card(kind, line);
        assert!(r.is_ok(), "{line}: {r:?}");
    }
}

#[test]
fn unless_after_sacrifice_this_and_is_refused() {
    // "Sacrifice this creature and it deals 6 damage to you unless you
    // sacrifice an Island" sacrificed at once, then asked about the damage.
    let e = load_card(
        "Creature — Fish\n  pt 6/6",
        "triggered at beginning of your upkeep: sacrifice this and deal 6 damage to you unless you sacrifice 1 Island chosen",
    )
    .unwrap_err();
    assert!(e.contains("covers only the last clause"), "{e}");
    let r = load_card(
        "Creature — Fish\n  pt 6/6",
        "triggered at beginning of your upkeep: sacrifice this unless you sacrifice 1 Island chosen",
    );
    assert!(r.is_ok(), "{r:?}");
}

#[test]
fn that_card_in_a_graveyard_trigger_needs_an_antecedent() {
    // `that card` names a card an earlier instruction moved: here nothing,
    // so nothing was returned.
    for line in [
        "triggered whenever creature is put into your graveyard from battlefield: return that card to your hand",
        "triggered whenever creature is put into your graveyard from battlefield: you may pay {1}; if you do, return that card to your hand",
    ] {
        let e = load_card("Enchantment", line).unwrap_err();
        assert!(e.contains("triggering card"), "{e}");
    }
    let r = load_card(
        "Enchantment",
        "triggered whenever creature is put into your graveyard from battlefield: return triggering card to your hand",
    );
    assert!(r.is_ok(), "{r:?}");
}

#[test]
fn a_copy_after_a_leading_duration_says_how_long_it_lasts() {
    // "Until end of turn, Oko becomes a copy of target creature you
    // control." lasted for good.
    let kind = "Artifact";
    let e = load_card(
        kind,
        "activated {1}: until end of turn, this becomes a copy of target creature you control",
    )
    .unwrap_err();
    assert!(e.contains("leading duration"), "{e}");
    for line in [
        "activated {1}: until end of turn, this becomes a copy of target creature you control until end of turn",
        "activated {1}: this becomes a copy of target creature you control",
    ] {
        let r = load_card(kind, line);
        assert!(r.is_ok(), "{r:?}");
    }
}

#[test]
fn a_spell_that_targets_is_not_sacrificed() {
    // "When this creature becomes the target of a spell, sacrifice it."
    // (Departed Deckhand) tried to sacrifice the spell.
    let kind = "Creature — Spirit\n  pt 2/2";
    for line in [
        "triggered when this becomes targeted by spell: sacrifice it",
        "triggered when this becomes targeted by spell: it phases out",
    ] {
        let e = load_card(kind, line).expect_err(line);
        assert!(e.contains("is the spell"), "{e}");
    }
    for line in [
        "triggered when this becomes targeted by spell: sacrifice this",
        "triggered when this becomes targeted: sacrifice it",
        "triggered whenever creature you control becomes targeted by spell: it phases out",
    ] {
        let r = load_card(kind, line);
        assert!(r.is_ok(), "{r:?}");
    }
}

#[test]
fn a_cast_as_the_ability_resolves_has_no_duration() {
    // "Until end of turn, you may cast the exiled card without paying its
    // mana cost." (Djeru and Hazoret) cast it at once.
    let kind = "Creature — God\n  pt 5/4";
    let dig = "triggered whenever this attacks: dig 6 take legendary creature card may exile rest bottom random";
    let e = load_card(
        kind,
        &format!("{dig}; until end of turn, cast free just exiled card"),
    )
    .unwrap_err();
    assert!(e.contains("no duration"), "{e}");
    for end in [
        "cast free just exiled card",
        "may cast exiled card this turn first free",
    ] {
        let r = load_card(kind, &format!("{dig}; {end}"));
        assert!(r.is_ok(), "{r:?}");
    }
}
