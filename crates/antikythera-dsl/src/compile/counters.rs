//! Counter effects compiled to the engine's: the handlers are in
//! `antikythera-core`'s `engine/casting/resolution/effects/counters.rs`.
//! `Compiler::effect_match` (compile.rs) sends `Effect::Counters` here.
//!
//! An effect the engine has under the same name with the same fields is
//! not written out here: `CounterEffect::lower` builds it from the
//! family's table in `ast/counters.rs`. The arms below are the effects
//! that table lists under `by_hand`, and the match has no catch-all, so
//! an effect added there stops the build until it has an arm.
//! docs/development/adding-a-mechanic.md follows `RemoveCounters` through
//! every stage.

use antikythera_core::card::{Effect as CoreEffect, Num, Recipient as CoreRecipient};

use super::Compiler;
use crate::ast::{ByHand, CounterEffect, Recipient};

impl Compiler<'_> {
    /// Push the engine effects of a counter effect onto `out`; `r`
    /// resolves a recipient. No form of the family is refused here.
    #[allow(clippy::too_many_lines)] // one arm per effect lowered by hand
    pub(super) fn counter_effect(
        &mut self,
        e: &CounterEffect,
        out: &mut Vec<CoreEffect>,
        r: &dyn Fn(Recipient) -> CoreRecipient,
    ) {
        let by_hand = match e.lower(r, &mut |f| self.filter(f)) {
            Ok(same) => return out.push(same),
            Err(by_hand) => by_hand,
        };
        match by_hand {
            // Every kind put in one event (CR 603.2c), in printed order.
            ByHand::AddCounterList { counters, to } => {
                let each = counters
                    .iter()
                    .map(|(kind, count)| CoreEffect::AddCounters {
                        kind: *kind,
                        count: *count,
                        to: r(*to),
                    });
                out.push(CoreEffect::AtOnce(each.collect()));
            }
            // CR 608.2d: divided as it resolves, a counter at a time on a
            // permanent the controller chooses.
            ByHand::DistributeCountersChosen {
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
            ByHand::RemoveAllWorded { kind, to, .. } => out.push(CoreEffect::RemoveCounters {
                kind: *kind,
                count: Num::N(antikythera_core::card::REMOVE_ALL),
                to: r(*to),
            }),
            ByHand::ChosenCounterKind {
                kinds,
                to,
                count,
                plus_one,
                short: _,
                among: _,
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
            // "Otherwise, put a +1/+1 counter on a Snail you control." (Wick,
            // the Whorled Mind): chosen as it resolves (CR 608.2d), then
            // the counters on it.
            ByHand::AddCountersChosen {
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
            ByHand::Proliferate { times, .. } => out.push(CoreEffect::Proliferate {
                times: times.unwrap_or(Num::N(1)),
            }),
        }
    }
}
