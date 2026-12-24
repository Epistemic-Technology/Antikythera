//! Counter effects compiled to the engine's: the handlers are in
//! `antikythera-core`'s `engine/casting/resolution/effects/counters.rs`.
//! `Compiler::effect_match` (compile.rs) matches the effect and sends this
//! family here.
//! docs/development/adding-a-mechanic.md follows `RemoveCounters` through
//! every stage.

use antikythera_core::card::{Effect as CoreEffect, Num, Recipient as CoreRecipient};

use super::Compiler;
use crate::ast::{Effect, Recipient};

impl Compiler<'_> {
    /// Push the engine effects of a counter effect onto `out`. `e` is one
    /// of the family `effect_match` lists; `r` resolves a recipient. No
    /// form of the family is refused here.
    #[allow(clippy::too_many_lines)] // one arm per effect
    pub(super) fn counter_effect(
        &mut self,
        e: &Effect,
        out: &mut Vec<CoreEffect>,
        r: &dyn Fn(Recipient) -> CoreRecipient,
    ) {
        match e {
            Effect::AddCountersCapped {
                kind,
                count,
                to,
                cap,
            } => out.push(CoreEffect::AddCountersCapped {
                kind: *kind,
                count: *count,
                to: r(*to),
                cap: *cap,
            }),
            Effect::AddCounters { kind, count, to } => out.push(CoreEffect::AddCounters {
                kind: *kind,
                count: *count,
                to: r(*to),
            }),
            Effect::AddCountersOneOf {
                kind, count, of, ..
            } => {
                out.push(CoreEffect::AddCountersOneOf {
                    kind: *kind,
                    count: *count,
                    of: r(*of),
                });
            }
            // One instruction per kind, in printed order (CR 122.6: each is
            // its own event).
            Effect::AddCounterList { counters, to } => {
                for (kind, count) in counters {
                    out.push(CoreEffect::AddCounters {
                        kind: *kind,
                        count: *count,
                        to: r(*to),
                    });
                }
            }
            // CR 608.2d: divided as it resolves, a counter at a time on a
            // permanent the controller chooses.
            Effect::DistributeCountersChosen {
                kind,
                count,
                filter,
            } => {
                let filter = self.filter(filter);
                // "among any number of creatures and/or Vehicles target
                // player controls" (Invoke Justice): that player's.
                // (`andor creature or Vehicle target player controls`: on
                // the last alternative.)
                let that = filter
                    .that_player
                    .or_else(|| filter.or.as_ref().and_then(|o| o.that_player));
                let who = match that {
                    Some(antikythera_core::card::ThatPlayer::Target(n)) => {
                        Some(CoreRecipient::Target(usize::from(n)))
                    }
                    _ => None,
                };
                let (times, repeat) = match count {
                    Num::N(n) => (*n, None),
                    // A count: a counter at a time, that many times
                    // (evaluated once, as the effect begins).
                    other => (1, Some(*other)),
                };
                let start = out.len();
                for _ in 0..times {
                    // Among every permanent matching (anyone's unless the
                    // filter names a controller).
                    out.push(CoreEffect::ChooseFor(Box::new(
                        antikythera_core::card::ChooseFor {
                            who,
                            by_you: true,
                            slots: vec![antikythera_core::card::ChooseSlot {
                                filter: filter.clone(),
                                count: 1,
                            }],
                            among: None,
                            up_to: false,
                            total_power: None,
                            starting_with_you: false,
                            distinct: false,
                            life_each: false,
                        },
                    )));
                    // Held back, then put as one division (CR 608.2d).
                    out.push(CoreEffect::DistributeOne(*kind));
                }
                if let Some(extra) = repeat {
                    let effects = out.split_off(start);
                    out.push(CoreEffect::Repeat {
                        extra,
                        effects,
                        exact: true,
                    });
                }
                out.push(CoreEffect::DistributeFlush);
            }
            Effect::DistributeCounters { kind, count, to } => {
                out.push(CoreEffect::DistributeCounters {
                    kind: *kind,
                    count: *count,
                    to: r(*to),
                });
            }
            Effect::RemoveCounters { kind, count, to } => out.push(CoreEffect::RemoveCounters {
                kind: *kind,
                count: *count,
                to: r(*to),
            }),
            Effect::RemoveAllWorded { kind, to, .. } => out.push(CoreEffect::RemoveCounters {
                kind: *kind,
                count: Num::N(antikythera_core::card::REMOVE_ALL),
                to: r(*to),
            }),
            Effect::ChosenCounterKind {
                kinds,
                to,
                count,
                plus_one,
            } => {
                // "on an artifact you control": chosen as it resolves.
                if let Recipient::ChosenOne(i) = to {
                    let f = self.card.groups[usize::from(*i)].clone();
                    let filter = self.filter(&f);
                    out.push(CoreEffect::PlayerChooses {
                        who: CoreRecipient::You,
                        filter,
                    });
                }
                out.push(CoreEffect::ChosenCounterKind {
                    kinds: kinds.clone(),
                    to: r(*to),
                    count: *count,
                    plus_one: *plus_one,
                });
            }
            Effect::RandomCounterKind { kinds, to } => {
                out.push(CoreEffect::RandomCounterKind {
                    kinds: kinds.clone(),
                    to: r(*to),
                });
            }
            Effect::AddOrRemoveEachKind { to } => {
                out.push(CoreEffect::AddOrRemoveEachKind { to: r(*to) });
            }
            Effect::AddCounterChosen { to, .. } => {
                out.push(CoreEffect::AddCounterChosen { to: r(*to) });
            }
            Effect::RemoveCounterChosen {
                to,
                up_to,
                up_to_x,
                kind,
            } => {
                out.push(CoreEffect::RemoveCounterChosen {
                    to: r(*to),
                    up_to: *up_to,
                    up_to_x: *up_to_x,
                    kind: *kind,
                });
            }
            Effect::KeywordCountersFrom { from, kinds } => {
                out.push(CoreEffect::KeywordCountersFrom {
                    from: r(*from),
                    kinds: kinds.clone(),
                });
            }
            Effect::RemoveAllCounters { to } => {
                out.push(CoreEffect::RemoveAllCounters { to: r(*to) });
            }
            // "You may turn a creature you control face up.": the
            // controller chooses one (CR 608.2d), then it turns face up.
            // "Otherwise, put a +1/+1 counter on a Snail you control." (Wick,
            // the Whorled Mind): chosen as it resolves (CR 608.2d), then
            // the counters on it.
            Effect::CountersEachColor {
                kind,
                count,
                filter,
                win_at,
            } => out.push(CoreEffect::CountersEachColor {
                kind: *kind,
                count: *count,
                filter: self.filter(filter),
                win_at: *win_at,
            }),
            Effect::AddCountersChosen {
                kind,
                count,
                filter,
            } => {
                let filter = self.filter(filter);
                out.push(CoreEffect::PlayerChooses {
                    who: CoreRecipient::You,
                    filter,
                });
                out.push(CoreEffect::AddCounters {
                    kind: *kind,
                    count: *count,
                    to: CoreRecipient::CreatedObject,
                });
            }
            Effect::DoubleCounters { kind, to } => out.push(CoreEffect::DoubleCounters {
                kind: *kind,
                to: r(*to),
            }),
            Effect::Proliferate { times, .. } => out.push(CoreEffect::Proliferate {
                times: times.unwrap_or(Num::N(1)),
            }),
            Effect::AddCounterByType {
                creature,
                other,
                to,
            } => out.push(CoreEffect::AddCounterByType {
                to: r(*to),
                creature: *creature,
                other: *other,
            }),
            Effect::MoveCounters {
                from,
                to,
                kind,
                count,
                ..
            } => out.push(CoreEffect::MoveCounters {
                from: r(*from),
                to: r(*to),
                kind: *kind,
                count: *count,
            }),
            _ => unreachable!("not a counter effect: {e:?}"),
        }
    }
}
