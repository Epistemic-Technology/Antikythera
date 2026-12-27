//! Targets in the syntax tree: what a spell or ability targets (`Target`),
//! what an object is said to target (`Targeting`, `CostTarget`,
//! `TargetNoun`), and how a check of a target is worded (`TargetCheck`).
//! `Filter`, which most of these hold, stays in `ast.rs`: costs,
//! conditions and counts use it too. Everything here is re-exported from
//! `ast`, which is the path the other modules use.

use antikythera_core::card::{Num, TargetSpec, Who};
use serde::Serialize;

use super::Filter;

/// How `Effect::IfTarget` words its check.
#[derive(Copy, Clone, Eq, PartialEq, Debug, Default, Serialize)]
#[allow(clippy::struct_excessive_bools)] // each is one printed wording
pub struct TargetCheck {
    pub tense: TargetTense,
    /// `also` after the comma: "it also gains lifelink".
    pub also: bool,
    /// Written after the sentence: `put 1 +1/+1 counter on target creature
    /// you control if target 1 is legendary` ("... if it's legendary").
    pub after: bool,
    /// `... then destroy the chosen target 1 if target 1 last is ...`:
    /// with `after`, the check covers only the sentence's last clause
    /// ("Mill two cards, then destroy the chosen permanent if its mana
    /// value is ...", Quag Feast).
    pub last: bool,
    /// `if target 1 isnt creature` ("If it isn't a creature") and `if
    /// target 1 is not creature` ("If it's not a creature"): the check is
    /// the filter with those types negated (`noncreature`). Wording only.
    pub not: Option<NotWording>,
    /// `if target 1 wasnt attacking` ("If it wasn't attacking"), `if that
    /// target 1 wasnt damaged` ("If that creature wasn't dealt damage this
    /// turn"): the sentence happens if the target doesn't match.
    pub negated: bool,
    /// `if that land is Mountain` about the triggering object
    /// (`IT_TRIGGER`): the noun printed after "that".
    pub noun: Option<&'static str>,
    /// `if the creature had with power 4 or greater` about the triggering
    /// object: "the" before the noun in place of "that" ("If the creature
    /// had power 4 or greater, ...", Anax). Wording only.
    pub the: bool,
    /// `if it was Soldier` after a target: "If it was a Soldier" (Zephyr
    /// Sentinel) for `if target 1 was`'s "If that creature was". Wording
    /// only; the check is `Was` on the last object target.
    pub it: bool,
    /// `... if target 1 is artifact creature card`: "if it's an artifact
    /// creature card" (Brilliance Unleashed, a card in a graveyard).
    /// Wording only.
    pub card: bool,
    /// `if target attacking creature token is of chosen type, ...`: the
    /// check declares its target ("If target attacking creature token is
    /// the chosen type, ...", A Killer Among Us).
    pub declared: bool,
    /// `if it is Saga spell, ...`: "If it's a Saga spell, ..." (Dathon,
    /// His Heart Open: the triggering spell). Wording only.
    pub spell: bool,
}

/// `Effect::IfTarget`'s index for a check of the triggering object, not a
/// target: `if it is Spider, ...` ("If it's a Spider, ..."), `if that land
/// is Mountain, ...`, `draw 1 card if it was attacking`.
pub const IT_TRIGGER: usize = usize::MAX;

/// How a negated target check prints its "not".
#[derive(Copy, Clone, Eq, PartialEq, Debug, Serialize)]
pub enum NotWording {
    /// `isnt`: "isn't".
    Isnt,
    /// `is not`: "'s not".
    IsNot,
}

#[derive(Copy, Clone, Eq, PartialEq, Debug, Default, Serialize)]
pub enum TargetTense {
    /// `if target 1 was`: "If that creature was ...".
    #[default]
    Was,
    /// `if target 1 is`: "If it's ...".
    Is,
    /// `if that target 1 is`: "If that creature is ...".
    ThatIs,
    /// `if that target 1 was with mana value 2 or less`: "If that spell's
    /// mana value was 2 or less", as it last existed, like `Was`.
    ThatWas,
    /// `if target 1 had with mana value 3 or less`: "If it had mana value 3
    /// or less", as it last existed, like `Was`.
    Had,
    /// `if that target 1 had with mana value 3 or less`: "If that
    /// permanent had mana value 3 or less" (Serum Snare), as `Had`.
    ThatHad,
    /// `if the full target 1 is that entered this turn`: "If the creature
    /// you control entered this turn", as it is now, like `Is`.
    TheFullIs,
}

/// What a target-dependent cost's filter names: a permanent, a spell, or a
/// card (in a graveyard).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum TargetNoun {
    #[default]
    Permanent,
    Spell,
    Card,
    /// `spell or ability that targets ...`: "a spell or ability that
    /// targets a creature you control with power 7 or greater" (Not of
    /// This World); the filter has only its `targeting`.
    SpellOrAbility,
}

/// What a spell targets ("that targets you or a creature").
#[derive(Clone, Eq, PartialEq, Debug, Default, Serialize)]
#[allow(clippy::struct_excessive_bools)] // each is one printed qualifier
pub struct Targeting {
    pub you: bool,
    pub player: bool,
    pub filter: Option<Filter>,
    /// `that targets an opponent [or ...]`: "an opponent".
    pub opponent: bool,
    /// `with single target`: "with a single target" (nothing else set);
    /// `that targets only single creature you control`: "that targets
    /// only a single creature you control".
    pub single: bool,
    /// `that targets one or more permanent`: "that targets one or more
    /// permanents" (Tiller of Flesh), the same as "a permanent". Wording
    /// only.
    pub one_or_more: bool,
    /// `spell if it has a single target`: "a spell, if it has a single
    /// target," (Captured by the Consulate): `single`, printed as an
    /// intervening "if" (the targets are fixed once cast). Wording only.
    pub if_has: bool,
}

/// What a spell or ability targets (one entry per "target").
#[derive(Clone, Eq, PartialEq, Debug, Serialize)]
#[allow(clippy::large_enum_variant)] // a syntax tree, not a hot structure
pub enum Target {
    Spec(TargetSpec),
    /// "target Assembly-Worker creature".
    CreatureOfSubtype(String),
    /// Any filter phrase: "target nonblack creature", "target creature an
    /// opponent controls".
    Filter(Filter),
    /// `target instant spell`: a spell matching the filter.
    Spell(Filter),
    /// `target spell or ability that targets permanent you control`: "target
    /// spell or ability that targets a permanent you control" (Not of This
    /// World); only the filter's `targeting` is set.
    SpellOrAbility(Filter),
    /// `target spell or creature`, `target spell or permanent`: one target
    /// that is a spell or a permanent matching the filter (CR 115.1).
    SpellOr(Filter),
    /// `target creature or spell`, `another target creature or spell`:
    /// the same target as `SpellOr`, printed with the permanent first
    /// ("up to one other target creature or spell", Aang, Swift Savior).
    OrSpell(Filter),
    /// `target card from a graveyard`, `target instant card from your
    /// graveyard`: a card in a graveyard (whose: `Any`, `You`, `Opponents`).
    /// `graveyards`: `from graveyards` ("up to two target cards from
    /// graveyards"), which need not share a graveyard.
    GraveyardCard {
        filter: Filter,
        who: Who,
        graveyards: bool,
    },
    /// `target creature card exiled with this` (`linked`, CR 607.2a),
    /// `target exiled card with warp`, `target card you own in exile that
    /// has adventure`: a face-up card in exile (whose owner: `Any`, `You`,
    /// `Opponents`).
    ExileCard {
        filter: Filter,
        who: Who,
        linked: bool,
    },
    /// `target suspended card or nonland permanent`: "target nonland
    /// permanent or suspended card" (CR 702.62b), a permanent matching
    /// the filter or a suspended card.
    PermanentOrSuspended(Filter),
    /// `target battlefield or graveyard creature`: "target creature on
    /// the battlefield or creature card in a graveyard" (the core
    /// `PermanentOrGraveyard`).
    PermanentOrGraveyard(Filter),
    /// `target instant or sorcery card from your graveyard or exiled card
    /// with flashback you own` (Sorceress's Schemes): one target, a card in
    /// your graveyard matching `grave` or a face-up card you own in exile
    /// matching `exile` (the core `GraveyardOrExile`).
    GraveyardOrExile {
        grave: Filter,
        exile: Filter,
    },
    /// `up to 2 target creatures`: an optional target (CR 601.2c); the
    /// optional targets of an ability come last.
    UpTo(Box<Target>),
    /// `any target at random`, `target creature an opponent controls at
    /// random`: "any target chosen at random" (Goblin Test Pilot), picked
    /// at random as the ability is put on the stack (the core `Random`).
    Random(Box<Target>),
    /// `X target creatures`, `1 to 2 target creatures`, `any number of
    /// target creatures`: one target word naming a variable number of
    /// objects (CR 601.2c), at least `min` and at most `max` (any number
    /// if `None`); the last of an ability's targets.
    Many {
        target: Box<Target>,
        min: Num,
        max: Option<Num>,
        /// `... with total mana value 3 or less`: "up to three target
        /// creature cards with total mana value 3 or less" (CR 601.2c).
        total: Option<Num>,
        /// `total` bounds the powers: `... with total power 10 or less`
        /// (Nethroi, Apex of Death).
        by_power: bool,
        /// `... with different names`: "up to six target creature cards
        /// with different names" (CR 201.2).
        different: bool,
        /// `up to 1 target nonland card from your graveyard per card
        /// type`: "up to one target nonland card of each card type from
        /// your graveyard" (Uldaros Theorix), `max` 1 for each type.
        each_type: bool,
        /// `up to 1 target card from your graveyard per color`: "For each
        /// color, ... up to one target card of that color from your
        /// graveyard" (All Suns' Dawn), `max` 1 for each color.
        each_color: bool,
    },
}

impl Target {
    /// The target without its "up to" or count.
    pub fn base(&self) -> &Target {
        match self {
            Target::UpTo(t) | Target::Random(t) | Target::Many { target: t, .. } => t.base(),
            t => t,
        }
    }
}

/// The targets a cost change looks for (`Ability::CostChange::target`):
/// `that target this`, `that target you or <filter>`, `that target
/// <filter>`, `for each target [<filter>]` (none of `this`, `you`,
/// `filter`: any target).
#[derive(Clone, Eq, PartialEq, Debug, Default, Serialize)]
pub struct CostTarget {
    pub this: bool,
    pub you: bool,
    pub filter: Option<Filter>,
    pub each: bool,
}
