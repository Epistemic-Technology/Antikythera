//! `Effect::held` and `AbilityDef::held` (`antikythera-core`'s
//! `card/nested.rs`) say by hand which effects hold other effects. These
//! tests check that list against the types' own structure, read through
//! their `serde` derives, so an effect added with effects inside it (in a
//! field, a `Vec`, a `Box`, an `Option`, a tuple or another type) fails
//! here until `held` names it.
//!
//! The first builds values of every variant (`common/mod.rs` makes them
//! up). The second walks every ability the corpus compiles to.
//! In both, the effects `visit` reaches must be as many as the structure
//! holds.

use antikythera_core::card::{AbilityDef, AbilityId, Effect};
use antikythera_dsl::walk::{self, Shape, Visitor};
use serde::Serialize;

mod common;
use common::each_variant;

/// The engine effects in `root`, counted from its structure.
fn structural<T: Serialize>(root: &T) -> usize {
    struct Effects(usize);
    impl Visitor for Effects {
        fn enter(&mut self, ty: &'static str, variant: &'static str, shape: Shape) {
            if ty == "Effect" && !variant.is_empty() && shape != Shape::List {
                self.0 += 1;
            }
        }
    }
    let mut v = Effects(0);
    walk::walk(root, &mut v);
    v.0
}

fn visited_effect(e: &Effect) -> usize {
    let mut n = 0;
    e.visit(&mut |_| n += 1);
    n
}

fn visited_ability(a: &AbilityDef) -> usize {
    let mut n = 0;
    a.visit(&mut |_| n += 1);
    n
}

#[test]
fn every_effect_variant_is_visited_through() {
    let mut holders = 0;
    let mut most = 0;
    let (variants, made) = each_variant::<Effect>("Effect", |e| {
        let held = structural(e);
        assert_eq!(
            visited_effect(e),
            held,
            "`Effect::held` (card/nested.rs) misses an effect inside {e:?}"
        );
        holders += usize::from(held > 1);
        most = most.max(held);
    });
    assert!(variants > 400, "only {variants} effects");
    // The made-up values do hold effects, in every list of one that has
    // two: a check of empty lists would pass whatever `held` said.
    assert!(made > variants, "only {made} values");
    assert!(holders > 40, "only {holders} made-up effects hold another");
    assert!(most >= 3, "no made-up effect holds two others");
}

#[test]
fn every_ability_variant_is_visited_through() {
    let mut holders = 0;
    let (variants, _) = each_variant::<AbilityDef>("AbilityDef", |a| {
        let held = structural(a);
        assert_eq!(
            visited_ability(a),
            held,
            "`AbilityDef::held` (card/nested.rs) misses an effect inside {a:?}"
        );
        holders += usize::from(held > 0);
    });
    assert!(variants > 30, "only {variants} kinds of ability");
    assert!(
        holders > 6,
        "only {holders} made-up abilities hold an effect"
    );
}

#[test]
fn every_compiled_ability_is_visited_through() {
    let pool = antikythera_dsl::builtin_pool();
    let mut effects = 0;
    for i in 0..pool.ability_count() {
        let a = pool.ability(AbilityId(i));
        let n = visited_ability(a);
        assert_eq!(
            n,
            structural(a),
            "`held` (card/nested.rs) misses an effect inside {a:?}"
        );
        effects += n;
    }
    assert!(effects > 30_000, "only {effects} effects in the corpus");
}
