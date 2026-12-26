//! Counter effects in card-file text: what `parse/counters.rs` reads,
//! written back. `Fmt::effect` (format.rs) sends `Effect::Counters` here.
//! The match has no catch-all: an effect added to the family
//! (`ast/counters.rs`) stops the build until it is written here.
//! docs/development/adding-a-mechanic.md follows `RemoveCounters` through
//! every stage.

use antikythera_core::card::Num;

use super::{Fmt, counter, equal_before, filter, num};
use crate::ast::{CounterEffect, Recipient, Target};

impl Fmt {
    /// The card-file text of a counter effect.
    #[allow(clippy::too_many_lines)] // one arm per form
    pub(super) fn counter_effect(&mut self, effect: &CounterEffect, t: &[Target]) -> String {
        match effect {
            CounterEffect::Proliferate { times, again } => match times {
                Some(Num::N(2)) if *again => "proliferate twice again".to_string(),
                Some(Num::N(2)) => "proliferate twice".to_string(),
                Some(n) => format!("proliferate {} times", num(*n)),
                None => "proliferate".to_string(),
            },
            CounterEffect::AddCounterByType {
                creature,
                other,
                to,
            } => format!(
                "put 1 {} counter or {} counter on {}",
                creature.name(),
                other.name(),
                self.recipient(*to, t)
            ),
            CounterEffect::MoveCounters {
                from,
                to,
                moved: true,
                ..
            } => format!(
                "move all counters from {} onto {}",
                self.recipient(*from, t),
                self.recipient(*to, t)
            ),
            CounterEffect::MoveCounters {
                from,
                to,
                kind,
                count,
                ..
            } => match (kind, count) {
                (None, None) if *from == Recipient::SourceNamed => {
                    format!("put this creature counters on {}", self.recipient(*to, t))
                }
                (None, None) if matches!(from, Recipient::Source | Recipient::TriggeringIt) => {
                    format!("put its counters on {}", self.recipient(*to, t))
                }
                (None, None) if *from == Recipient::TriggeringObject => {
                    format!("put those counters on {}", self.recipient(*to, t))
                }
                (Some(k), None) if *from == Recipient::Source => format!(
                    "put its {} on {}",
                    counter(*k, Num::N(2)),
                    self.recipient(*to, t)
                ),
                (Some(k), Some(antikythera_core::card::MOVE_X)) => format!(
                    "move X {} from {} onto {}",
                    counter(*k, Num::N(2)),
                    self.recipient(*from, t),
                    self.recipient(*to, t)
                ),
                (Some(k), Some(antikythera_core::card::MOVE_ANY_NUMBER)) => format!(
                    "move any number {} from {} onto {}",
                    counter(*k, Num::N(2)),
                    self.recipient(*from, t),
                    self.recipient(*to, t)
                ),
                (Some(k), Some(n)) => format!(
                    "move {n} {} from {} onto {}",
                    counter(*k, Num::N(*n)),
                    self.recipient(*from, t),
                    self.recipient(*to, t)
                ),
                (None, Some(n)) => format!(
                    "move {n} {} from {} onto {}",
                    if *n == 1 { "counter" } else { "counters" },
                    self.recipient(*from, t),
                    self.recipient(*to, t)
                ),
                _ => format!(
                    "move all counters from {} onto {}",
                    self.recipient(*from, t),
                    self.recipient(*to, t)
                ),
            },
            CounterEffect::AddCounters { kind, count, to } if equal_before(*count).is_some() => {
                format!(
                    "put {} equal {} on {}",
                    counter(*kind, *count),
                    equal_before(*count).unwrap_or_default(),
                    self.recipient(*to, t)
                )
            }
            CounterEffect::AddCounters { kind, count, to } => format!(
                "put {} {} on {}",
                num(*count),
                counter(*kind, *count),
                self.recipient(*to, t)
            ),
            CounterEffect::AddCountersChosen {
                kind,
                count,
                filter: f,
            } => format!(
                "put {} {} on 1 chosen {}",
                num(*count),
                counter(*kind, *count),
                filter(f)
            ),
            CounterEffect::CountersEachColor {
                kind,
                count,
                filter: f,
                win_at,
            } => {
                let win = if *win_at > 0 {
                    format!(" win {win_at}")
                } else {
                    String::new()
                };
                format!(
                    "for each color put {} {} on chosen {} of that color{win}",
                    num(*count),
                    counter(*kind, *count),
                    filter(f)
                )
            }
            CounterEffect::AddCountersOneOf {
                kind,
                count,
                either,
                ..
            } => format!(
                "put {} {} on {} of them",
                num(*count),
                counter(*kind, *count),
                if *either { "either" } else { "one" }
            ),
            CounterEffect::AddCountersCapped {
                kind,
                count,
                to,
                cap: u32::MAX,
            } => format!(
                "put up to {} {} on {}",
                num(*count),
                counter(*kind, Num::N(2)),
                self.recipient(*to, t)
            ),
            CounterEffect::AddCountersCapped {
                kind,
                count,
                to,
                cap,
            } => format!(
                "put up to {} {} on {} capped {cap}",
                num(*count),
                counter(*kind, Num::N(2)),
                self.recipient(*to, t)
            ),
            CounterEffect::AddCounterList { counters, to } => format!(
                "put {} on {}",
                counters
                    .iter()
                    .map(|(k, n)| format!("{} {}", num(*n), counter(*k, *n)))
                    .collect::<Vec<_>>()
                    .join(" and "),
                self.recipient(*to, t)
            ),
            CounterEffect::DistributeCountersChosen {
                kind,
                count,
                filter: f,
            } => format!(
                "distribute {} {} among any number of {}",
                num(*count),
                counter(*kind, *count),
                filter(f)
            ),
            CounterEffect::DistributeCounters { kind, count, to } => format!(
                "distribute {} {} among {}",
                num(*count),
                counter(*kind, *count),
                self.recipient(*to, t)
            ),
            CounterEffect::RemoveAllWorded {
                kind,
                to,
                all,
                them_all,
            } => format!(
                "remove all {} from {} worded {}them{}",
                counter(*kind, Num::N(2)),
                self.recipient(*to, t),
                if *all { "all of " } else { "" },
                if *them_all { " all" } else { "" }
            ),
            CounterEffect::RemoveCountersAmong {
                kind,
                count,
                up_to,
                filter: f,
            } => {
                let n = if *count == Num::N(antikythera_core::card::REMOVE_ALL) {
                    "any number".to_string()
                } else if *up_to {
                    format!("up to {}", num(*count))
                } else {
                    num(*count)
                };
                format!(
                    "remove {n} {} from among {}",
                    counter(*kind, *count),
                    filter(f)
                )
            }
            CounterEffect::RemoveCounters { kind, count, to } => format!(
                "remove {} {} from {}",
                if *count == Num::N(antikythera_core::card::REMOVE_ALL) {
                    "all".to_string()
                } else {
                    num(*count)
                },
                counter(*kind, *count),
                self.recipient(*to, t)
            ),
            CounterEffect::ChosenCounterKind {
                kinds, to, count, ..
            } if *count != Num::N(1) => format!(
                "put either {} {} counters on {}",
                num(*count),
                kinds
                    .iter()
                    .map(|k| k.name())
                    .collect::<Vec<_>>()
                    .join(", "),
                self.recipient(*to, t)
            ),
            CounterEffect::ChosenCounterKind {
                kinds,
                to,
                plus_one,
                short,
                among,
                ..
            } => format!(
                "put {}choice {}{}{} counter on {}",
                if *plus_one { "plus " } else { "" },
                if *short { "short " } else { "" },
                if *among { "among " } else { "" },
                kinds
                    .iter()
                    .map(|k| k.name())
                    .collect::<Vec<_>>()
                    .join(", "),
                self.recipient(*to, t)
            ),
            CounterEffect::RandomCounterKind { kinds, to } => format!(
                "random counter kind on {} from {}",
                self.recipient(*to, t),
                kinds
                    .iter()
                    .map(|k| k.name())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            CounterEffect::AddOrRemoveEachKind { to } => {
                format!(
                    "add or remove counter of each kind on {}",
                    self.recipient(*to, t)
                )
            }
            CounterEffect::AddCounterChosen { to, give: true, .. } => format!(
                "give another counter of chosen kind to {}",
                self.recipient(*to, t)
            ),
            CounterEffect::AddCounterChosen { to, additional, .. } => {
                format!(
                    "put {} counter of chosen kind on {}",
                    if *additional { "additional" } else { "another" },
                    self.recipient(*to, t)
                )
            }
            CounterEffect::RemoveCounterChosen {
                to, up_to_x: true, ..
            } => format!("remove up to X counters from {}", self.recipient(*to, t)),
            CounterEffect::RemoveCounterChosen {
                to,
                up_to,
                kind: Some(k),
                ..
            } => format!(
                "remove up to {up_to} {} from {}",
                counter(*k, Num::N(2)),
                self.recipient(*to, t)
            ),
            CounterEffect::RemoveCounterChosen { to, up_to: 0, .. } => {
                format!("remove 1 counter from {}", self.recipient(*to, t))
            }
            CounterEffect::RemoveCounterChosen {
                to, up_to: u8::MAX, ..
            } => {
                format!("remove any number counters from {}", self.recipient(*to, t))
            }
            CounterEffect::RemoveCounterChosen { to, up_to, .. } => {
                format!(
                    "remove up to {up_to} counters from {}",
                    self.recipient(*to, t)
                )
            }
            CounterEffect::KeywordCountersFrom { from, kinds } => format!(
                "keyword counters {} from {}",
                kinds
                    .iter()
                    .map(|k| k.name())
                    .collect::<Vec<_>>()
                    .join(", "),
                self.recipient(*from, t)
            ),
            CounterEffect::RemoveAllCounters { to } => {
                format!("remove all counters from {}", self.recipient(*to, t))
            }
            CounterEffect::DoubleCounters {
                kind: Some(antikythera_core::card::CounterKind::Any),
                to,
            } => format!(
                "give another counter of each kind to {}",
                self.recipient(*to, t)
            ),
            CounterEffect::DoubleCounters { kind, to } => format!(
                "double the number of {} on {}",
                kind.map_or("each kind of counter".to_string(), |k| counter(
                    k,
                    Num::N(2)
                )),
                self.recipient(*to, t)
            ),
        }
    }
}
