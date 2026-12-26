//! The counter effects, defined once: putting counters on, taking them
//! off, moving, distributing and doubling them. `Effect::Counters` holds
//! one, so the family is this enum and nothing lists its members by hand.
//!
//! The table below gives each effect's fields and says how it becomes an
//! engine effect. From it `counter_effects!` writes:
//!
//! - [`CounterEffect`], the syntax tree's enum;
//! - [`CounterEffect::lower`], which builds the engine effect of the same
//!   name field for field, for the effects under `same`;
//! - [`ByHand`], the effects under `by_hand` with their fields borrowed,
//!   which `compile/counters.rs` must match in full.
//!
//! The parser (`parse/counters.rs`), the card-file text
//! (`format/counters.rs`) and the Oracle wording (`render/counters.rs`)
//! are written by hand: a grammar with its precedence and English with
//! its exceptions are not the same thing said again. Each of them matches
//! `CounterEffect` without a catch-all arm, so an effect added here stops
//! the build until all three have it.
//! docs/development/adding-a-mechanic.md follows `RemoveCounters` through
//! every stage.

use antikythera_core::card::{
    CounterKind, Effect as CoreEffect, Num, ObjFilter, Recipient as CoreRecipient,
};
use serde::Serialize;

use super::{Filter, Recipient};

/// Defines the family from one table. Each field of an effect under
/// `same` says how the engine's field of the same name is made from it:
///
/// | Word | The engine's field is |
/// |---|---|
/// | `copy` | the same value |
/// | `clone` | a clone of it |
/// | `recipient` | the recipient resolved against the ability's targets |
/// | `filter` | the filter compiled into the pool |
/// | `wording` | absent: the field only chooses printed words |
///
/// The engine's variant must have exactly the fields that are not
/// `wording`; a field missing from either side is a compile error.
macro_rules! counter_effects {
    (
        same {
            $(
                $(#[$same_doc:meta])*
                $Same:ident {
                    $( $(#[$sf_doc:meta])* $sf:ident : $sty:ty = $how:ident ),* $(,)?
                }
            )*
        }
        by_hand {
            $(
                $(#[$hand_doc:meta])*
                $Hand:ident {
                    $( $(#[$hf_doc:meta])* $hf:ident : $hty:ty ),* $(,)?
                }
            )*
        }
    ) => {
        /// An effect on counters (CR 122). See the module's table for
        /// which of these the engine has under the same name.
        #[derive(Clone, Eq, PartialEq, Debug, Serialize)]
        pub enum CounterEffect {
            $(
                $(#[$same_doc])*
                $Same { $( $(#[$sf_doc])* $sf: $sty ),* },
            )*
            $(
                $(#[$hand_doc])*
                $Hand { $( $(#[$hf_doc])* $hf: $hty ),* },
            )*
        }

        /// A counter effect the compiler lowers by hand, its fields
        /// borrowed: what [`CounterEffect::lower`] gives back for the
        /// effects under `by_hand`.
        #[derive(Debug)]
        pub enum ByHand<'a> {
            $( $Hand { $( $hf: &'a $hty ),* }, )*
        }

        impl CounterEffect {
            /// The engine effect with the same name and fields, or the
            /// effect back as a [`ByHand`] for the compiler to lower.
            /// `recipient` resolves a recipient against the ability's
            /// targets; `filter` compiles a filter into the pool.
            pub fn lower<'a>(
                &'a self,
                recipient: &dyn Fn(Recipient) -> CoreRecipient,
                filter: &mut dyn FnMut(&Filter) -> ObjFilter,
            ) -> Result<CoreEffect, ByHand<'a>> {
                match self {
                    $(
                        CounterEffect::$Same { $($sf),* } => Ok(counter_effects!(
                            @engine $Same (recipient filter) [] $($sf = $how,)*
                        )),
                    )*
                    $(
                        CounterEffect::$Hand { $($hf),* } => Err(ByHand::$Hand { $($hf),* }),
                    )*
                }
            }
        }
    };
    // The engine variant, a field at a time.
    (@engine $V:ident ($r:ident $f:ident) [$($done:tt)*]) => {
        CoreEffect::$V { $($done)* }
    };
    (@engine $V:ident ($r:ident $f:ident) [$($done:tt)*] $x:ident = copy, $($rest:tt)*) => {
        counter_effects!(@engine $V ($r $f) [$($done)* $x: *$x,] $($rest)*)
    };
    (@engine $V:ident ($r:ident $f:ident) [$($done:tt)*] $x:ident = clone, $($rest:tt)*) => {
        counter_effects!(@engine $V ($r $f) [$($done)* $x: $x.clone(),] $($rest)*)
    };
    (@engine $V:ident ($r:ident $f:ident) [$($done:tt)*] $x:ident = recipient, $($rest:tt)*) => {
        counter_effects!(@engine $V ($r $f) [$($done)* $x: $r(*$x),] $($rest)*)
    };
    (@engine $V:ident ($r:ident $f:ident) [$($done:tt)*] $x:ident = filter, $($rest:tt)*) => {
        counter_effects!(@engine $V ($r $f) [$($done)* $x: $f($x),] $($rest)*)
    };
    (@engine $V:ident ($r:ident $f:ident) [$($done:tt)*] $x:ident = wording, $($rest:tt)*) => {{
        let _ = $x;
        counter_effects!(@engine $V ($r $f) [$($done)*] $($rest)*)
    }};
}

counter_effects! {
    same {
        /// `put 2 +1/+1 counters on target creature`.
        AddCounters {
            kind: CounterKind = copy,
            count: Num = copy,
            to: Recipient = recipient,
        }
        /// `put 1 stun counter on one of them`: "Put a stun counter on one of
        /// them." (Aerith Rescue Mission): on one of the targets so far
        /// (`of`, all of them), chosen by the controller as it resolves.
        AddCountersOneOf {
            kind: CounterKind = copy,
            count: Num = copy,
            of: Recipient = recipient,
            /// `on either of them`: "either of them".
            either: bool = wording,
        }
        /// `put up to x +1/+0 counters on this capped 4`: "Put up to X +1/+0
        /// counters on this creature. This ability can't cause the total
        /// number of +1/+0 counters on this creature to be greater than
        /// four."
        AddCountersCapped {
            kind: CounterKind = copy,
            count: Num = copy,
            to: Recipient = recipient,
            cap: u32 = copy,
        }
        /// `put 1 +1/+1 counter or loyalty counter on it`: "Put a +1/+1
        /// counter or a loyalty counter on it." (Elspeth Conquers Death): the
        /// first kind on a creature, the second on a planeswalker.
        AddCounterByType {
            creature: CounterKind = copy,
            other: CounterKind = copy,
            to: Recipient = recipient,
        }
        /// `put another counter of chosen kind on target enchantment you
        /// control`: "Choose a counter on target enchantment you control. Put
        /// another counter of that kind on it." (Dathon, His Heart Open).
        AddCounterChosen {
            to: Recipient = recipient,
            /// `put additional counter of chosen kind on target permanent`:
            /// "Choose a counter on target permanent. Put an additional
            /// counter of that kind on that permanent." (Ichormoon Gauntlet).
            additional: bool = wording,
            /// `give another counter of chosen kind to target permanent or
            /// player`: "Choose a counter on target permanent or player. Give
            /// that permanent or player another counter of that kind."
            /// (Animation Module).
            give: bool = wording,
        }
        /// `add or remove counter of each kind on target permanent`: "for each
        /// kind of counter on target permanent, put another counter of that
        /// kind on it or remove one from it" (Quarry Hauler).
        AddOrRemoveEachKind {
            to: Recipient = recipient,
        }
        /// `random counter kind on this from flying, first strike, +1/+1`:
        /// "choose a kind of counter at random that this creature doesn't
        /// have on it from among flying, first strike, and +1/+1. Put a
        /// counter of that kind on this creature." (Crystalline Giant).
        RandomCounterKind {
            kinds: Vec<CounterKind> = clone,
            to: Recipient = recipient,
        }
        /// `for each color put 1 +1/+1 counter on chosen Dragon you control of
        /// that color win 5`: "for each color, put a +1/+1 counter on a Dragon
        /// you control of that color. If you put +1/+1 counters on five
        /// Dragons this way, you win the game." (Call the Spirit Dragons; no
        /// `win`, `win_at` 0).
        CountersEachColor {
            kind: CounterKind = copy,
            count: Num = copy,
            filter: Filter = filter,
            win_at: u8 = copy,
        }
        /// `distribute 2 +1/+1 counters among 1 to 2 target creatures`.
        DistributeCounters {
            kind: CounterKind = copy,
            count: Num = copy,
            to: Recipient = recipient,
        }
        /// `remove 2 time counters from target permanent`; `remove all ...`
        /// is a count of `REMOVE_ALL`.
        RemoveCounters {
            kind: CounterKind = copy,
            count: Num = copy,
            to: Recipient = recipient,
        }
        /// `remove 1 counter from target permanent`: "remove a counter from
        /// target permanent" (of a kind the controller chooses); `remove up to
        /// 3 counters from target creature` (`up_to` 3).
        RemoveCounterChosen {
            to: Recipient = recipient,
            up_to: u8 = copy,
            /// `remove up to X counters from target permanent` (Hex
            /// Parasite): the limit is X; X is then the number removed.
            up_to_x: bool = copy,
            /// `remove up to 4 charge counters from target noncreature
            /// artifact` (Gremlin Mine): that kind only.
            kind: Option<CounterKind> = copy,
        }
        /// `remove any number +1/+1 counters from among creature you control`:
        /// "remove any number of +1/+1 counters from among creatures you
        /// control" (Galloping Lizrog): the controller takes them from the
        /// matching permanents as they choose, a counter at a time (CR
        /// 608.2d). `remove 3 quest counters from among ...` is exactly
        /// that many, `remove up to 3 stun counters from among ...` no more
        /// than that, and `counters` with no kind any kind. "Any number" is
        /// `up_to` a count of `REMOVE_ALL`.
        RemoveCountersAmong {
            kind: CounterKind = copy,
            count: Num = copy,
            up_to: bool = copy,
            filter: Filter = filter,
        }
        /// `remove all counters from target permanent`.
        RemoveAllCounters {
            to: Recipient = recipient,
        }
        /// `keyword counters haste, flying from target 1`: "If that creature
        /// has haste and Super-Adaptoid doesn't, put a haste counter on
        /// Super-Adaptoid. Do the same for flying."
        KeywordCountersFrom {
            from: Recipient = recipient,
            kinds: Vec<CounterKind> = clone,
        }
        /// `put its counters on <what>` ("put its counters on target creature
        /// you control": the source's, as it last existed), `move all counters
        /// from <what> onto <what>`, `move 1 +1/+1 counter from this onto
        /// <what>` (CR 122.5).
        MoveCounters {
            from: Recipient = recipient,
            to: Recipient = recipient,
            kind: Option<CounterKind> = copy,
            count: Option<u32> = copy,
            /// `move all counters from this onto ...` written so: "move all
            /// counters from The Ozolith onto target creature" where `put its
            /// counters on` prints "put its counters on".
            moved: bool = wording,
        }
        /// `double the number of +1/+1 counters on this`, `double the number
        /// of each kind of counter on target permanent` (`kind` None) (CR
        /// 701.10e).
        DoubleCounters {
            kind: Option<CounterKind> = copy,
            to: Recipient = recipient,
        }
    }
    by_hand {
        /// `put 1 +1/+1 counter on 1 chosen Snail you control`: "put a +1/+1
        /// counter on a Snail you control" (Wick, the Whorled Mind): the
        /// controller chooses one of their permanents matching the filter as
        /// it resolves, not targeted (CR 608.2d); with none, nothing happens.
        /// The engine has a choice, then `AddCounters`.
        AddCountersChosen {
            kind: CounterKind,
            count: Num,
            filter: Filter,
        }
        /// `put 1 +1/+1 counter and 1 reach counter on target creature`:
        /// several kinds at once ("Put a +1/+1 counter, a reach counter, and a
        /// deathtouch counter on target creature"), at least two. The engine
        /// has one `AddCounters` for each kind.
        AddCounterList {
            counters: Vec<(CounterKind, Num)>,
            to: Recipient,
        }
        /// `put choice reach, vigilance, trample counter on them`: "For each
        /// of them, put your choice of a reach counter, a vigilance counter,
        /// or a trample counter on it." (Invoke the Ancients); on `it`, "Put
        /// your choice of ... on it." (Vivien, Monsters' Advocate).
        /// `put either count that many counters on target 1 +1/+1, charge
        /// counters on 1 chosen artifact you control`: "If that artifact had
        /// counters on it, put that many +1/+1 counters or charge counters on
        /// an artifact you control." (Dismantle): `count` of the chosen kind.
        /// A recipient chosen as it resolves is a choice first.
        ChosenCounterKind {
            kinds: Vec<CounterKind>,
            to: Recipient,
            count: Num,
            /// `put plus choice flying, first strike, lifelink, vigilance
            /// counter on it`: "Put a +1/+1 counter and a counter from among
            /// flying, first strike, lifelink, or vigilance on it." (Elspeth
            /// Resplendent).
            plus_one: bool,
            /// `put choice short reach, menace, trample, haste counter on
            /// target Dinosaur`: "put your choice of a reach, menace,
            /// trample, or haste counter on ..." (Owen Grady). Wording only.
            short: bool,
            /// `put choice among first strike, vigilance counter on this`:
            /// "put your choice of a counter from among first strike and
            /// vigilance on ..." (Aragorn, Company Leader). Wording only.
            among: bool,
        }
        /// `distribute 3 stun counters among any number of tapped creature
        /// your opponents control`: "distribute three stun counters among any
        /// number of tapped creatures your opponents control" (Crashing Wave):
        /// untargeted, divided as the effect happens (CR 608.2d), one counter
        /// at a time on a matching permanent the controller chooses.
        DistributeCountersChosen {
            kind: CounterKind,
            /// A number, or a count (`count that many creature died this
            /// turn`: "that many", Feast of the Victorious Dead; `count equal
            /// +1/+1 counters on this`: "a number of +1/+1 counters equal to
            /// ...", Vastwood Hydra), evaluated once as the effect begins.
            count: Num,
            filter: Filter,
        }
        /// `remove all hatchling counters from this worded all of them`:
        /// `RemoveCounters` of every counter of that kind, worded after a
        /// condition that counted them: `all of them` "remove all of them"
        /// (Ludevic's Test Subject), `them` "remove them" (Heirloom Mirror),
        /// `them all` "remove them all" (Strixhaven Stadium, `them_all`).
        /// Wording only: the engine has `RemoveCounters`.
        RemoveAllWorded {
            kind: CounterKind,
            to: Recipient,
            all: bool,
            them_all: bool,
        }
        /// `proliferate` (CR 701.27); `proliferate X times`: "Proliferate X
        /// times." (`count where ...` for X). The engine's count is never
        /// absent.
        Proliferate {
            times: Option<Num>,
            /// `proliferate twice again`: "proliferate, then proliferate
            /// again" (Roalesk, Apex Hybrid); wording only.
            again: bool,
        }
    }
}

impl From<CounterEffect> for super::Effect {
    fn from(e: CounterEffect) -> Self {
        super::Effect::Counters(e)
    }
}
