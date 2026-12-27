//! Effects inside effects: the one place that says which effects and
//! abilities hold other effects, and the walks built on it.
//!
//! [`Effect::held`] and [`AbilityDef::held`] name every list of effects a
//! value holds directly. Nothing else in the workspace should match on
//! effects to find the ones inside them: use [`Effect::with_nested`] and
//! [`AbilityDef::all_effects`] for what happens as the holder does, or
//! [`Effect::visit`] and [`AbilityDef::visit`] for every effect there is.
//!
//! The two `held` matches end in a catch-all, since most effects hold
//! none. What keeps them complete is `antikythera-dsl`'s
//! `tests/nested_effects.rs`: it builds a value of every variant from the
//! types' own structure, and walks every compiled card, and fails if the
//! structure holds an effect that `visit` doesn't reach. A variant added
//! with effects inside it fails that test until it is listed here.

use super::{AbilityDef, Effect};

/// When the effects a holder holds happen.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum Held {
    /// With the holder: as the effect is applied or the ability resolves,
    /// if its condition holds, its choice is made or its row is rolled.
    With,
    /// Apart from it: when a replacement effect the holder is or creates
    /// applies (CR 615.5), or as an attack cost is paid (CR 508.1g).
    Apart,
}

impl Effect {
    /// Calls `f` with each list of effects this effect holds directly, in
    /// printed order.
    pub fn held<'a>(&'a self, f: &mut dyn FnMut(Held, &'a [Effect])) {
        match self {
            Effect::YouMay(inner)
            | Effect::Together(inner)
            | Effect::PlayerMay { effects: inner, .. }
            | Effect::PlayerDoes { effects: inner, .. }
            | Effect::AnyPlayerMay { effects: inner, .. }
            | Effect::IfKicked(inner)
            | Effect::IfYouDo(inner)
            | Effect::IfYouDoOr(_, inner)
            | Effect::Otherwise(inner)
            | Effect::IfCondition(_, inner)
            | Effect::IfTarget { then: inner, .. }
            | Effect::IfCard { then: inner, .. }
            | Effect::IfThisWay { then: inner, .. }
            | Effect::IfExcessDamage(inner)
            | Effect::FixAmount { then: inner, .. }
            | Effect::IfAny { then: inner, .. }
            | Effect::OneOf(inner)
            | Effect::Lasting { effects: inner, .. }
            | Effect::RepeatEach { effects: inner, .. }
            | Effect::ForEachTargetController(inner)
            | Effect::ForEachMovedController { effects: inner, .. }
            | Effect::ForEachCouldnt(inner)
            | Effect::UnlessPays { effects: inner, .. }
            | Effect::UnlessPaysCost { effects: inner, .. }
            | Effect::UnlessSacrifices { effects: inner, .. }
            | Effect::KeepMana(inner)
            | Effect::SpendOnly { effects: inner, .. }
            | Effect::SpendRider { effects: inner, .. }
            | Effect::Repeat { effects: inner, .. }
            | Effect::OneByOne { effects: inner, .. }
            | Effect::AtOnce(inner)
            | Effect::CumulativeUpkeepDo(inner)
            | Effect::WithX { then: inner, .. }
            | Effect::RepeatProcessWhile(inner)
            | Effect::IfRolledAtLeast(_, inner)
            | Effect::Clash { won: inner } => f(Held::With, inner),
            Effect::FlipUntilLoseOrStop { tiers } => {
                for tier in tiers {
                    f(Held::With, tier);
                }
            }
            Effect::FlipCoin { won, lost, .. } => {
                f(Held::With, won);
                f(Held::With, lost);
            }
            Effect::UnlessYou { act, effects } => {
                f(Held::With, act);
                f(Held::With, effects);
            }
            Effect::RollDie { rows, .. } => {
                for row in rows {
                    f(Held::With, &row.effects);
                }
            }
            Effect::Instead { base, alt, .. } => {
                f(Held::With, base);
                f(Held::With, alt);
            }
            Effect::Modes(modes) => {
                for mode in modes {
                    f(Held::With, &mode.effects);
                }
            }
            Effect::CreateReplacement(r) | Effect::CreateReplacementNext(r) => {
                f(Held::Apart, &r.then);
            }
            _ => {}
        }
    }

    /// This effect and every effect that happens with it ([`Held::With`]),
    /// itself first, then those inside it in printed order.
    pub fn with_nested(&self) -> Vec<&Effect> {
        let mut out = Vec::new();
        collect(self, &mut out);
        out
    }

    /// Calls `f` with this effect and every effect inside it, however it
    /// is held: itself first, then those inside it in printed order.
    pub fn visit<'a>(&'a self, f: &mut dyn FnMut(&'a Effect)) {
        f(self);
        self.held(&mut |_, list| {
            for e in list {
                e.visit(f);
            }
        });
    }
}

/// `e` and the effects that happen with it, onto `out`.
fn collect<'a>(e: &'a Effect, out: &mut Vec<&'a Effect>) {
    out.push(e);
    e.held(&mut |held, list| {
        if held == Held::With {
            for inner in list {
                collect(inner, out);
            }
        }
    });
}

impl AbilityDef {
    /// Calls `f` with each list of effects this ability holds directly: a
    /// mode's, a spell's or an ability's as it resolves ([`Held::With`]),
    /// a replacement's follow-up or an attack cost's ([`Held::Apart`]).
    pub fn held<'a>(&'a self, f: &mut dyn FnMut(Held, &'a [Effect])) {
        match self {
            AbilityDef::Spell { effects, .. } | AbilityDef::ManaTrigger { effects, .. } => {
                f(Held::With, effects);
            }
            AbilityDef::Triggered(t) => f(Held::With, &t.effects),
            AbilityDef::Activated(a) => f(Held::With, &a.effects),
            AbilityDef::Modal(modes) => {
                for mode in modes {
                    f(Held::With, &mode.effects);
                }
            }
            AbilityDef::Replacement(r) => f(Held::Apart, &r.then),
            AbilityDef::AttackCost(effects) | AbilityDef::AttackOption(effects) => {
                f(Held::Apart, effects);
            }
            _ => {}
        }
    }

    /// Every effect this ability can apply as it resolves, across modes
    /// and "you may" clauses, for static inspection: its [`Held::With`]
    /// effects, each followed by those nested in it
    /// ([`Effect::with_nested`]).
    pub fn all_effects(&self) -> Vec<&Effect> {
        let mut out = Vec::new();
        self.held(&mut |held, list| {
            if held == Held::With {
                for e in list {
                    collect(e, &mut out);
                }
            }
        });
        out
    }

    /// Calls `f` with every effect in this ability, however it is held.
    pub fn visit<'a>(&'a self, f: &mut dyn FnMut(&'a Effect)) {
        self.held(&mut |_, list| {
            for e in list {
                e.visit(f);
            }
        });
    }
}
