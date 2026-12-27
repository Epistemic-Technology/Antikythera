//! Checks of what `antikythera-core`'s `card/analysis.rs` works out about
//! cards ahead of a game. `Effect::facts` names every effect, so the
//! compiler already refuses an effect nobody classified; these check the
//! classification against something else: the variants' names, the types'
//! structure, and the finished pool worked out a second time.

use std::collections::BTreeSet;

use antikythera_core::card::{AbilityDef, AbilityId, CardPool, Effect, EffectFacts};
use antikythera_dsl::walk::{self, Shape, Visitor};

mod common;
use common::each_variant;

/// The name of `e`'s variant.
fn variant(e: &Effect) -> &'static str {
    struct First(Option<&'static str>);
    impl Visitor for First {
        fn enter(&mut self, ty: &'static str, variant: &'static str, shape: Shape) {
            if self.0.is_none() && ty == "Effect" && shape != Shape::List {
                self.0 = Some(variant);
            }
        }
    }
    let mut v = First(None);
    walk::walk(e, &mut v);
    v.0.expect("an effect")
}

/// Whether an effect with this name adds mana, by how such effects are
/// named.
fn named_for_mana(name: &str) -> bool {
    name.starts_with("AddMana") || name == "DoublePool"
}

/// An effect adds mana (`EffectFacts::ADDS_MANA`) exactly when its name
/// says so. A new way to add mana that is put under "nothing here" in
/// `Effect::facts` would make its ability use the stack (CR 605.1a).
#[test]
fn the_effects_that_add_mana_are_the_ones_named_for_it() {
    let mut adders = BTreeSet::new();
    let (variants, _) = each_variant::<Effect>("Effect", |e| {
        let name = variant(e);
        assert_eq!(
            e.facts().has(EffectFacts::ADDS_MANA),
            named_for_mana(name),
            "`Effect::facts` (card/analysis.rs) and the name of {name} disagree on whether it adds mana"
        );
        if named_for_mana(name) {
            adders.insert(name);
        }
    });
    assert!(variants > 400, "only {variants} effects");
    assert!(adders.len() >= 15, "only {} effects add mana", adders.len());
}

/// A fact of an effect is about that effect, not the ones inside it: an
/// effect that holds others must give the same facts whatever it holds.
/// (Holders are joined by `AbilityDef::facts`, through the one walk.)
/// `each_variant` makes each holder with every kind of effect inside it
/// in turn, so a holder that looked inside would differ between them.
#[test]
fn a_holders_facts_do_not_depend_on_what_it_holds() {
    let mut seen: std::collections::BTreeMap<&'static str, EffectFacts> =
        std::collections::BTreeMap::new();
    let mut holders = 0;
    each_variant::<Effect>("Effect", |e| {
        let mut inside = 0;
        e.visit(&mut |_| inside += 1);
        if inside < 2 {
            return;
        }
        holders += 1;
        let name = variant(e);
        let facts = e.facts();
        let first = *seen.entry(name).or_insert(facts);
        assert_eq!(
            first, facts,
            "`Effect::facts` of {name} differs between two made-up values: a holder's facts mustn't look inside it"
        );
    });
    assert!(holders > 40, "only {holders} made-up effects hold another");
}

/// The card and place of each registered ability that is printed on a
/// card, for a report.
fn printed_on(pool: &CardPool) -> Vec<(String, &AbilityDef)> {
    let mut out = Vec::new();
    for (_, def) in pool.iter() {
        for a in &def.abilities {
            out.push((def.name.clone(), a));
        }
    }
    out
}

/// Everything `CardPool::add` and `register` stored about the corpus is
/// what the same functions give for the finished pool: each ability's
/// facts, each definition's flags, and the pool-wide flags as the union
/// over definitions. A flag set anywhere else, or one that depended on
/// the order cards were compiled in, shows here.
#[test]
fn what_the_pool_stored_can_be_worked_out_again() {
    let pool = antikythera_dsl::builtin_pool();
    assert!(pool.len() > 20_000, "only {} definitions", pool.len());
    let differences = pool.audit();
    assert!(
        differences.is_empty(),
        "{} stored facts differ from `card/analysis.rs` (first 10):\n{}",
        differences.len(),
        differences
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    // The corpus does turn the pool-wide flags on: all-false would agree
    // with itself.
    let on = pool.caps().named().iter().filter(|(_, v)| *v).count();
    assert!(on >= 20, "only {on} pool-wide flags are on");
}

/// `Effect::adds_mana` looks for mana inside four kinds of holder only
/// (see it for why). These are the cards in the corpus with an activated
/// ability that could be a mana ability (CR 605.1a: no target, not a
/// loyalty ability) and adds mana somewhere else inside it, which is
/// therefore not treated as one. A card joining or leaving the list is a change in
/// which abilities use the stack: check it against CR 605.1a, then
/// record it here.
const MANA_DEEPER: &[&str] = &[];

/// Those that add mana where `Effect::adds_mana` does look, but whose
/// cost or effect moves a card to or from a library (CR 605.1a;
/// `Cost::moves_library_card`, `Effect::moves_library_card`).
const MANA_WITH_LIBRARY: &[&str] = &[
    "Chromatic Sphere",
    "Darkwater Egg",
    "Deranged Assistant",
    "Millikin",
    "Mossfire Egg",
    "Shadowblood Egg",
    "Skycloud Egg",
    "Sungrass Egg",
];

#[test]
fn mana_deeper_inside_an_ability_is_as_recorded() {
    let pool = antikythera_dsl::builtin_pool();
    let mut found = BTreeSet::new();
    let mut library = BTreeSet::new();
    for (name, a) in printed_on(&pool) {
        let AbilityDef::Activated(ab) = a else {
            continue;
        };
        let mut deep = false;
        a.visit(&mut |e| deep |= e.facts().has(EffectFacts::ADDS_MANA));
        // CR 605.1a: one with a target or a loyalty cost is never a mana
        // ability.
        if deep && ab.targets.is_empty() && !ab.is_loyalty() && !ab.is_mana_ability() {
            if ab.effects.iter().any(Effect::adds_mana) {
                library.insert(name);
            } else {
                found.insert(name);
            }
        }
    }
    assert_eq!(
        library,
        MANA_WITH_LIBRARY.iter().map(ToString::to_string).collect(),
        "cards whose activated ability adds mana and moves a library card"
    );
    let recorded: BTreeSet<String> = MANA_DEEPER.iter().map(ToString::to_string).collect();
    assert_eq!(
        found, recorded,
        "cards whose activated ability adds mana where `Effect::adds_mana` doesn't look"
    );
}

/// A compiled ability that mentions the granting permanent or its
/// trigger's batch is known to the pool as one that does: the two facts
/// are read from a list of effects (`Effect::facts`), and an effect not
/// on it would carry the reference and have it ignored.
#[test]
fn references_to_the_granter_and_the_batch_are_known() {
    let pool = antikythera_dsl::builtin_pool();
    let mut granters = 0;
    let mut batches = 0;
    for i in 0..pool.ability_count() {
        let id = AbilityId(i);
        let a = pool.ability(id);
        if walk::mentions(a, "Granter") {
            granters += 1;
            assert!(
                pool.ability_names_granter(id),
                "`Effect::facts` (card/analysis.rs) misses the granter in {a:?}"
            );
        }
        if walk::names(a, |n| {
            n == "BatchKept" || n == "BatchOne" || n == "FromBatch"
        }) {
            batches += 1;
            assert!(
                pool.ability_keeps_batch(id),
                "`Effect::facts` (card/analysis.rs) misses the batch in {a:?}"
            );
        }
    }
    assert!(granters > 5, "only {granters} abilities name a granter");
    assert!(batches >= 3, "only {batches} abilities name a batch");
}

/// The enum variants in `root`, as (type, variant), and whether any
/// filter in it asks about tapped state.
fn mentioned<T: serde::Serialize>(root: &T) -> (BTreeSet<(&'static str, &'static str)>, bool) {
    #[derive(Default)]
    struct Seen {
        variants: BTreeSet<(&'static str, &'static str)>,
        field: &'static str,
        tapped: bool,
    }
    impl Visitor for Seen {
        fn enter(&mut self, ty: &'static str, variant: &'static str, shape: Shape) {
            if shape != Shape::List {
                self.variants.insert((ty, variant));
                self.tapped |= self.field == "tapped" && variant == "Some";
            }
            self.field = "";
        }
        fn field(&mut self, name: &'static str) {
            self.field = name;
        }
        fn number(&mut self, _: i128) {
            self.field = "";
        }
        fn boolean(&mut self, _: bool) {
            self.field = "";
        }
        fn text(&mut self, _: &str) {
            self.field = "";
        }
    }
    let mut v = Seen::default();
    walk::walk(root, &mut v);
    (v.variants, v.tapped)
}

/// The counts and conditions that read something whose change doesn't by
/// itself mark the characteristics cache: the leaves of `CountExpr::
/// reads_*` and `StaticCondition::reads_*` (`card.rs`, `card/
/// conditions.rs`), by name.
const READS: &[(&str, &[(&str, &str)])] = &[
    (
        "life",
        &[
            ("CountExpr", "Life"),
            ("CountExpr", "LifeBelowStarting"),
            ("CountExpr", "HighestLife"),
            ("CountExpr", "HighestOpponentLife"),
            ("StaticCondition", "OpponentLifeAtMost"),
            ("StaticCondition", "YourLife"),
            ("StaticCondition", "YourLifeExactly"),
            ("StaticCondition", "LifeVsStarting"),
            ("StaticCondition", "LifeAtMostHalfStarting"),
            ("StaticCondition", "MoreLifeThanOpponent"),
            ("StaticCondition", "AnyPlayerLifeAtMost"),
            ("StaticCondition", "EachPlayerLifeAtMost"),
            ("StaticCondition", "OpponentPoison"),
        ],
    ),
    (
        "exile",
        &[
            ("CountExpr", "CardsInExile"),
            ("CountExpr", "ExiledWith"),
            ("CountExpr", "ExiledStat"),
            ("CountExpr", "ExiledColors"),
            ("CountExpr", "ExiledCardManaValue"),
            ("CountExpr", "LastChosen"),
            ("CountExpr", "ThoseStillExiled"),
            ("StaticCondition", "OwnCardInExile"),
            ("StaticCondition", "OpponentOwnsCardInExile"),
            ("StaticCondition", "OwnInExile"),
            ("StaticCondition", "ExiledWith"),
            ("StaticCondition", "EverExiledWith"),
            ("StaticCondition", "TypesExiledWith"),
            ("StaticCondition", "ManaValuesExiledWith"),
            ("StaticCondition", "ExiledWithShareType"),
            ("Modification", "ExiledKeywords"),
            ("Modification", "ExiledCreatureKeywords"),
            ("Modification", "ProtectionFromExiledTypes"),
            ("Modification", "LastExiledTypes"),
            ("Modification", "LastExiledPt"),
        ],
    ),
    (
        "library",
        &[
            ("StaticCondition", "LibraryAtMost"),
            ("StaticCondition", "YourLibraryAtLeast"),
            ("StaticCondition", "LibraryEmpty"),
        ],
    ),
    (
        "hand",
        &[
            ("CountExpr", "CardsInHand"),
            ("CountExpr", "CardsInOpponentsHands"),
            ("CountExpr", "OpponentMostCards"),
            ("CountExpr", "ChosenHand"),
            ("CountExpr", "HostHand"),
            ("StaticCondition", "CardsInHand"),
            ("StaticCondition", "HandExactly"),
            ("StaticCondition", "MoreCardsInHand"),
            ("StaticCondition", "PlayerHand"),
            ("StaticCondition", "PlayerMoreHand"),
        ],
    ),
    (
        "history",
        &[
            ("CountExpr", "Happened"),
            ("CountExpr", "HappenedTo"),
            ("CountExpr", "HappenedToEnchanted"),
        ],
    ),
];

/// Static abilities in the corpus that hold one of `READS` (or a filter
/// on tapped state) where the flag's own walk doesn't look, as "card:
/// what". Each is a static ability whose result can go stale. An entry
/// here is a known gap, not an approval: fix the walk, or the card, and
/// delete it.
const READS_UNSEEN: &[&str] = &[];

/// A static ability that reads a life total, a hand, a library, exile,
/// the turn's history or tapped state has the flag that makes a change
/// there refresh it. The flags are set by walks that each look in a
/// list of places (`DefFlags::of`, `CardPool::def_facts`); this looks
/// everywhere in the ability, so a read under a wrapper one of them
/// doesn't know shows up.
#[test]
fn a_static_ability_that_reads_changing_state_is_flagged() {
    let pool = antikythera_dsl::builtin_pool();
    let mut unseen = BTreeSet::new();
    let mut statics = 0;
    // How many static abilities read each thing: a check that finds no
    // reader finds no gap either.
    let mut readers = std::collections::BTreeMap::new();
    for (_, def) in pool.iter() {
        let flags = def.flags();
        for a in &def.abilities {
            if !matches!(a, AbilityDef::Static(_)) {
                continue;
            }
            statics += 1;
            let (variants, tapped) = mentioned(a);
            for (what, leaves) in READS {
                let flagged = match *what {
                    "life" => flags.has_life_cda(),
                    "exile" => flags.has_exile_static(),
                    "library" => flags.has_library_static(),
                    "hand" => def.hand_static,
                    "history" => def.history_static,
                    _ => unreachable!(),
                };
                if !leaves.iter().any(|l| variants.contains(l)) {
                    continue;
                }
                *readers.entry(*what).or_insert(0) += 1;
                if !flagged {
                    unseen.insert(format!("{}: {what}", def.name));
                }
            }
            if tapped {
                *readers.entry("tapped").or_insert(0) += 1;
                if !flags.has_tap_static() {
                    unseen.insert(format!("{}: tapped", def.name));
                }
            }
        }
    }
    assert!(statics > 3_000, "only {statics} static abilities");
    for what in ["life", "exile", "library", "hand", "history", "tapped"] {
        let n = readers.get(what).copied().unwrap_or(0);
        assert!(n > 0, "no static ability reads {what}");
    }
    let recorded: BTreeSet<String> = READS_UNSEEN.iter().map(ToString::to_string).collect();
    assert_eq!(
        unseen, recorded,
        "static abilities that read changing state without the flag for it"
    );
}
