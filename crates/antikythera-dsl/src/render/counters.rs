//! Counter effects in Oracle text: the clause for each effect that puts
//! counters on, takes them off, moves, distributes or doubles them.
//! `clause_inner` (render.rs) sends `Effect::Counters` here; the match has
//! no catch-all, so an effect added to the family (`ast/counters.rs`)
//! stops the build until it has its wording. Number words, plurals, articles and the names of counters and
//! objects are the shared conventions in render.rs, used from here.
//! docs/development/adding-a-mechanic.md follows `RemoveCounters` through
//! every stage.

use std::fmt::Write as _;

use antikythera_core::card::{CardType, CounterKind, Num, TargetSpec};

use super::{
    Clause, Ctx, count_words, counter_name, counters, digits, filter_phrase, list, number_word,
    or_list, pluralize, possessive, self_noun, this_ref, with_article,
};
use crate::ast::{CounterEffect, Recipient, Target, Trigger, TriggerObj};
use crate::text::Text;

/// The clause for a counter effect.
#[allow(clippy::too_many_lines)] // one arm per wording
pub(super) fn clause(e: &CounterEffect, ctx: &mut Ctx) -> Clause {
    match e {
        CounterEffect::Proliferate { times, again } => Clause::imperative(match times {
            Some(Num::N(2)) if *again => "proliferate, then proliferate again".to_string(),
            Some(Num::N(2)) => "proliferate twice".to_string(),
            // "proliferate a number of times equal to the difference"
            // (Expand the Sphere): the count after `times`.
            Some(Num::Count(i))
                if ctx
                    .card
                    .counts
                    .get(usize::from(*i))
                    .is_some_and(|c| c.style == crate::ast::CountStyle::Equal) =>
            {
                "proliferate a number of X times".to_string()
            }
            Some(n) => format!("proliferate {} times", digits(*n)),
            None => "proliferate".to_string(),
        }),
        // "move all counters from The Ozolith onto target creature".
        CounterEffect::MoveCounters {
            from,
            to,
            moved: true,
            ..
        } => {
            let src = if *from == Recipient::Source {
                ctx.source_name()
            } else {
                ctx.obj(*from)
            };
            let dst = ctx.obj(*to);
            Clause::imperative(format!("move all counters from {src} onto {dst}"))
        }
        CounterEffect::MoveCounters {
            from,
            to,
            kind,
            count,
            ..
        } => match (kind, count) {
            // `put its counters on that token` after a create: "then put
            // this creature's counters on that token" (Ambitious
            // Augmenter).
            (None, None) if *from == Recipient::Source && *to == Recipient::CreatedObject => {
                let src = ctx.source_name();
                Clause::imperative(format!("put {} counters on that token", possessive(&src)))
            }
            // "Put Zack Fair's counters on that creature." (the source not
            // yet named in the ability).
            (None, None) if *from == Recipient::SourceNamed => {
                let src = ctx.source_name();
                ctx.source_mentioned = true;
                let o = ctx.obj(*to);
                Clause::imperative(format!("put {} counters on {o}", possessive(&src)))
            }
            (None, None)
                if matches!(
                    from,
                    Recipient::Source | Recipient::TriggeringObject | Recipient::TriggeringIt
                ) =>
            {
                let o = ctx.obj(*to);
                // `put those counters on up to 1 target ...`: "put those
                // counters on up to one target artifact or creature you
                // control", the triggering object's (Donatello).
                // "put those counters on The Ozolith" too: `put its
                // counters on this` is `TriggeringIt` (Buzzard-Wasp Colony).
                let its = if *from == Recipient::TriggeringObject {
                    "those"
                } else {
                    "its"
                };
                Clause::imperative(format!("put {its} counters on {o}"))
            }
            (Some(kind), None)
                if matches!(from, Recipient::Source | Recipient::TriggeringObject) =>
            {
                let o = ctx.obj(*to);
                Clause::imperative(format!("put its {} counters on {o}", counter_name(*kind)))
            }
            // "move X +1/+1 counters from this creature onto another
            // target creature" (Tester of the Tangential).
            (Some(kind), Some(antikythera_core::card::MOVE_X)) => {
                let src = ctx.obj(*from);
                let dst = ctx.obj(*to);
                Clause::imperative(format!(
                    "move X {} counters from {src} onto {dst}",
                    counter_name(*kind)
                ))
            }
            // "move any number of +1/+1 counters from this creature onto
            // another target creature" (Scrounging Bandar).
            // "move any number of +1/+1 counters from other permanents you
            // control onto this creature" (Aetherborn Marauder): `from all
            // other permanent you control`, from each of them.
            (Some(kind), Some(antikythera_core::card::MOVE_ANY_NUMBER))
                if matches!(from, Recipient::Group(i)
                    if ctx.card.groups.get(usize::from(*i)).is_some_and(|f| f.all))
                    && *to == Recipient::Source =>
            {
                let Recipient::Group(i) = *from else {
                    unreachable!("matched")
                };
                let src = ctx.group_phrase(i, true);
                Clause::imperative(format!(
                    "move any number of {} counters from {src} onto {}",
                    counter_name(*kind),
                    this_ref(ctx.card)
                ))
            }
            (Some(kind), Some(antikythera_core::card::MOVE_ANY_NUMBER)) => {
                let src = ctx.obj(*from);
                let dst = ctx.obj(*to);
                Clause::imperative(format!(
                    "move any number of {} counters from {src} onto {dst}",
                    counter_name(*kind)
                ))
            }
            (Some(kind), Some(n)) => {
                let what = counters(Num::N(*n), *kind);
                let src = ctx.obj(*from);
                let mut dst = ctx.obj(*to);
                // "Move a +1/+1 counter from target creature onto a second
                // target creature." (Daghatar the Adamant): as Leech
                // Bonder's below.
                if let (Recipient::Target(f), Recipient::Target(t)) = (from, to)
                    && f < t
                    && dst == "target creature"
                    && src == "target creature"
                {
                    dst = format!("a second {dst}");
                }
                Clause::imperative(format!("move {what} from {src} onto {dst}"))
            }
            // "Move a counter from target creature onto a second target
            // creature." (Leech Bonder): any kind.
            (None, Some(n)) => {
                let what = if *n == 1 {
                    "a counter".to_string()
                } else {
                    format!("{} counters", count_words(Num::N(*n), "one"))
                };
                let src = ctx.obj(*from);
                let mut dst = ctx.obj(*to);
                // "... onto a second target creature": the same kind of
                // target twice (Leech Bonder, Nesting Grounds).
                if let (Recipient::Target(f), Recipient::Target(t)) = (from, to)
                    && f < t
                    && dst.starts_with("target ")
                    && src.starts_with("target ")
                    && dst.len() <= src.len()
                    && src.starts_with(&dst)
                {
                    dst = format!("a second {dst}");
                }
                Clause::imperative(format!("move {what} from {src} onto {dst}"))
            }
            _ => {
                let src = ctx.obj(*from);
                let dst = ctx.obj(*to);
                Clause::imperative(format!("move all counters from {src} onto {dst}"))
            }
        },
        CounterEffect::AddCounterByType {
            creature,
            other,
            to,
        } => Clause::imperative(format!(
            "put {} counter or {} counter on {}",
            with_article(creature.name()),
            with_article(other.name()),
            ctx.obj(*to)
        )),
        CounterEffect::AddCounters { kind, count, to } => {
            let mut c = counters(*count, *kind);
            // "Earthbend 1. If that spell is a Lesson, put an additional
            // +1/+1 counter on that land."
            // "Whenever one or more +1/+1 counters are put on this
            // permanent, put an additional +1/+1 counter on it." (Cursed
            // Wombat): more of the triggering kind on the source.
            let more_here = *to == Recipient::Source
                && matches!(ctx.trigger, Some(Trigger::CountersPut {
                    obj: TriggerObj::This,
                    kind: k,
                }) if k == kind);
            if more_here
                || *kind == CounterKind::PlusOnePlusOne
                    && matches!(to, Recipient::ThatTarget(i) if ctx.earthbent == Some(*i))
            {
                c = match c.split_once(' ') {
                    Some(("a", rest)) => format!("an additional {rest}"),
                    Some((n, rest)) => format!("{n} additional {rest}"),
                    None => c,
                };
            }
            let each = ctx.each_of(*to);
            let o = ctx.obj(*to);
            Clause::imperative(format!("put {c} on {each}{o}"))
        }
        // "put a +1/+1 counter on a Snail you control".
        CounterEffect::AddCountersChosen {
            kind,
            count,
            filter,
        } => {
            let c = counters(*count, *kind);
            ctx.chosen_land = filter.types.contains(&CardType::Land)
                || filter.subtypes.iter().any(|s| {
                    matches!(
                        s.as_str(),
                        "Plains"
                            | "Island"
                            | "Swamp"
                            | "Mountain"
                            | "Forest"
                            | "Cave"
                            | "Desert"
                            | "Gate"
                            | "Lair"
                            | "Locus"
                            | "Sphere"
                            | "Town"
                    )
                });
            Clause::imperative(format!(
                "put {c} on {}",
                with_article(&filter_phrase(filter, ctx.card, false))
            ))
        }
        // "For each color, put a +1/+1 counter on a Dragon you control of
        // that color. If you put +1/+1 counters on five Dragons this way,
        // you win the game."
        CounterEffect::CountersEachColor {
            kind,
            count,
            filter,
            win_at,
        } => {
            let mut s = format!(
                "for each color, put {} on {} of that color",
                counters(*count, *kind),
                with_article(&filter_phrase(filter, ctx.card, false))
            );
            if *win_at > 0 {
                let mut each = filter.clone();
                each.who = None;
                let _ = write!(
                    s,
                    ". If you put {} on {} {} this way, you win the game",
                    counters(Num::N(2), *kind).trim_start_matches("two "),
                    number_word(u32::from(*win_at)),
                    filter_phrase(&each, ctx.card, true)
                );
            }
            Clause::imperative(s)
        }
        // "Put a stun counter on one of them."
        // "Put a deathtouch counter on either of them." (Call of the
        // Death-Dweller).
        CounterEffect::AddCountersOneOf {
            kind,
            count,
            either,
            ..
        } => Clause::imperative(format!(
            "put {} on {} of them",
            counters(*count, *kind),
            if *either { "either" } else { "one" }
        )),
        // "This ability can't cause the total number of +1/+0 counters on
        // this creature to be greater than four." (the Clockwork cap).
        // "If it's a Saga, put up to three lore counters on it." (Esper
        // Terra).
        CounterEffect::AddCountersCapped {
            kind,
            count,
            to,
            cap: u32::MAX,
        } => Clause::imperative(format!(
            "put up to {} on {}",
            counters(*count, *kind),
            ctx.obj(*to)
        )),
        CounterEffect::AddCountersCapped {
            kind,
            count,
            to,
            cap,
        } => {
            let c = counters(*count, *kind);
            let o = ctx.obj(*to);
            let all = counters(Num::N(2), *kind);
            let all = all.trim_start_matches("two ");
            Clause::imperative(format!(
                "put up to {c} on {o}. This ability can't cause the total number of {all} on {o} to be greater than {}",
                count_words(Num::N(*cap), "one")
            ))
        }
        CounterEffect::AddCounterList { counters: cs, to } => {
            let c: Vec<String> = cs.iter().map(|(k, n)| counters(*n, *k)).collect();
            let each = ctx.each_of(*to);
            let o = ctx.obj(*to);
            Clause::imperative(format!("put {} on {each}{o}", list(&c)))
        }
        // `remove count where time counters on this time counters from
        // this` after "Then if there are seven or more time counters on
        // it": "remove those counters" (Cursed Recording).
        CounterEffect::RemoveCounters {
            kind,
            count: Num::Count(i),
            to: Recipient::Source,
        } if matches!(
            ctx.card.counts.get(usize::from(*i)).map(|c| &c.expr),
            Some(crate::ast::CountExpr::SourceCounters { kind: k, .. }) if k == kind
        ) =>
        {
            Clause::imperative("remove those counters".to_string())
        }
        CounterEffect::RemoveCounters { kind, count, to } => {
            let c = if *count == Num::N(antikythera_core::card::REMOVE_ALL) {
                format!("all {}", counters(Num::X, *kind).sub_n("X ", "", 1))
            } else {
                counters(*count, *kind)
            };
            // "remove that many +1/+1 counters from it" (a prevention's
            // follow-up, Magma Pummeler), not "you may remove two oil
            // counters from it. When you do, ...".
            ctx.removed_from_source = *to == Recipient::Source && *count == Num::ThatMuch;
            // "remove all fate counters from all permanents" (Oblivion
            // Stone): as written, like `remove all counters from`.
            // "... from permanents that player controls" (Temporal Distortion).
            let o = if *count == Num::N(antikythera_core::card::REMOVE_ALL) {
                let o = ctx.obj_written(*to);
                if o == "each permanent that player controls" {
                    "permanents that player controls".to_string()
                } else {
                    o
                }
            } else {
                ctx.obj(*to)
            };
            Clause::imperative(format!("remove {c} from {o}"))
        }
        // "Remove any number of +1/+1 counters from among creatures you
        // control." (Galloping Lizrog); "remove three quest counters from
        // among permanents you control" (Overseer of Vault 76).
        CounterEffect::RemoveCountersAmong {
            kind,
            count,
            up_to,
            filter,
        } => {
            let c = if *count == Num::N(antikythera_core::card::REMOVE_ALL) {
                counters(Num::X, *kind).sub_n("X ", "any number of ", 1)
            } else if *up_to {
                format!("up to {}", counters(*count, *kind))
            } else {
                counters(*count, *kind)
            };
            // "from among all permanents" (Sensational Spider-Man): with
            // nothing said about them.
            let mut among = filter_phrase(filter, ctx.card, true);
            if among == "permanents" {
                among.insert_str(0, "all ");
            }
            Clause::imperative(format!("remove {c} from among {among}"))
        }
        CounterEffect::DistributeCountersChosen {
            kind,
            count,
            filter,
        } => {
            let c = counters(*count, *kind);
            Clause::imperative(format!(
                "distribute {c} among any number of {}",
                filter_phrase(filter, ctx.card, true)
            ))
        }
        CounterEffect::DistributeCounters { kind, count, to } => {
            let c = counters(*count, *kind);
            let o = ctx.obj(*to);
            Clause::imperative(format!("distribute {c} among {o}"))
        }
        // "Remove any number of counters from target creature you
        // control." (Rhys, the Evermore).
        // "Remove up to X counters from target permanent." (Hex Parasite).
        CounterEffect::RemoveCounterChosen {
            to, up_to_x: true, ..
        } => {
            let o = ctx.obj(*to);
            Clause::imperative(format!("remove up to X counters from {o}"))
        }
        // "Remove up to four charge counters from target noncreature
        // artifact." (Gremlin Mine).
        CounterEffect::RemoveCounterChosen {
            to,
            up_to,
            kind: Some(k),
            ..
        } => {
            let o = ctx.obj(*to);
            Clause::imperative(format!(
                "remove up to {} from {o}",
                counters(Num::N(u32::from(*up_to)), *k)
            ))
        }
        CounterEffect::RemoveCounterChosen {
            to, up_to: u8::MAX, ..
        } => {
            let o = ctx.obj(*to);
            Clause::imperative(format!("remove any number of counters from {o}"))
        }
        CounterEffect::RemoveCounterChosen { to, up_to, .. } if *up_to > 0 => {
            let o = ctx.obj(*to);
            Clause::imperative(format!(
                "remove up to {} counters from {o}",
                count_words(Num::N(u32::from(*up_to)), "one")
            ))
        }
        CounterEffect::RemoveCounterChosen { to, .. } => {
            let o = ctx.obj(*to);
            Clause::imperative(format!("remove a counter from {o}"))
        }
        // Crystalline Giant.
        // "For each of them, put your choice of a reach counter, a
        // vigilance counter, or a trample counter on it." (Invoke the
        // Ancients).
        // "If that artifact had counters on it, put that many +1/+1
        // counters or charge counters on an artifact you control."
        // (Dismantle).
        CounterEffect::ChosenCounterKind {
            kinds, to, count, ..
        } if *count != Num::N(1) => {
            let o = ctx.obj(*to);
            let had = match count {
                Num::Count(i) => ctx
                    .card
                    .counts
                    .get(usize::from(*i))
                    .and_then(|c| match c.expr {
                        crate::ast::CountExpr::TargetCounters(n)
                            if c.style == crate::ast::CountStyle::ThatMany =>
                        {
                            Some(n)
                        }
                        _ => None,
                    }),
                _ => None,
            };
            let names: Vec<String> = kinds
                .iter()
                .enumerate()
                .map(|(i, k)| match (i, had) {
                    (0, Some(_)) => format!("that many {} counters", counter_name(*k)),
                    (0, None) => counters(*count, *k),
                    _ => format!("{} counters", counter_name(*k)),
                })
                .collect();
            let items = or_list(&names);
            match had {
                Some(n) => {
                    let that = format!("that {}", ctx.target_noun[n]);
                    Clause::imperative(format!("if {that} had counters on it, put {items} on {o}"))
                }
                None => Clause::imperative(format!("put {items} on {o}")),
            }
        }
        CounterEffect::ChosenCounterKind {
            kinds,
            to,
            plus_one: true,
            ..
        } => {
            // "Put a +1/+1 counter and a counter from among flying, first
            // strike, lifelink, or vigilance on it." (Elspeth Resplendent).
            let names: Vec<String> = kinds.iter().map(|k| counter_name(*k).to_string()).collect();
            Clause::imperative(format!(
                "put a +1/+1 counter and a counter from among {} on {}",
                or_list(&names),
                ctx.obj(*to)
            ))
        }
        // "Put your choice of a reach, menace, trample, or haste counter
        // on target Dinosaur." (Owen Grady, Raptor Trainer).
        CounterEffect::ChosenCounterKind {
            kinds,
            to,
            short: true,
            ..
        } => {
            let names: Vec<String> = kinds.iter().map(|k| counter_name(*k).to_string()).collect();
            Clause::imperative(format!(
                "put your choice of {} counter on {}",
                with_article(&or_list(&names)),
                ctx.obj(*to)
            ))
        }
        CounterEffect::ChosenCounterKind {
            kinds,
            to,
            among: true,
            ..
        } => {
            let names: Vec<String> = kinds.iter().map(|k| counter_name(*k).to_string()).collect();
            // "... as your Ring-bearer, put your choice of a counter from
            // among ... on Aragorn": the source by name again.
            if *to == Recipient::Source {
                ctx.source_mentioned = false;
            }
            Clause::imperative(format!(
                "put your choice of a counter from among {} on {}",
                list(&names),
                ctx.obj(*to)
            ))
        }
        CounterEffect::ChosenCounterKind { kinds, to, .. } => {
            let names: Vec<String> = kinds
                .iter()
                .map(|k| format!("{} counter", with_article(counter_name(*k))))
                .collect();
            let items = or_list(&names);
            let o = ctx.obj(*to);
            if o == "them" || o == "those tokens" {
                Clause::imperative(format!(
                    "for each of them, put your choice of {items} on it"
                ))
            } else {
                Clause::imperative(format!("put your choice of {items} on {o}"))
            }
        }
        CounterEffect::RandomCounterKind { kinds, to } => {
            let names: Vec<String> = kinds.iter().map(|k| counter_name(*k).to_string()).collect();
            let items = list(&names);
            let noun = self_noun(ctx.card);
            let o = ctx.obj(*to);
            let has = if o == "it" {
                "it doesn't".to_string()
            } else {
                format!("{o} doesn't")
            };
            Clause::imperative(format!(
                "choose a kind of counter at random that {has} have on it from among {items}. Put a counter of that kind on this {noun}"
            ))
        }
        // Quarry Hauler.
        CounterEffect::AddOrRemoveEachKind { to } => {
            let o = ctx.obj(*to);
            Clause::imperative(format!(
                "for each kind of counter on {o}, put another counter of that kind on it or remove one from it"
            ))
        }
        // Dathon, His Heart Open.
        CounterEffect::AddCounterChosen {
            to,
            additional,
            give,
        } => {
            let o = ctx.obj(*to);
            // "Choose a counter on target permanent or player. Give that
            // permanent or player another counter of that kind."
            // (Animation Module).
            if *give {
                let that = o.sub_n("target ", "that ", 1);
                return Clause::imperative(format!(
                    "choose a counter on {o}. Give {that} another counter of that kind"
                ));
            }
            // "Put an additional counter of that kind on that permanent."
            // (Ichormoon Gauntlet).
            if *additional {
                let that = o.strip_prefix("target ").map_or_else(
                    || "it".to_string(),
                    |rest| format!("that {}", rest.split(' ').next().unwrap_or(rest)),
                );
                return Clause::imperative(format!(
                    "choose a counter on {o}. Put an additional counter of that kind on {that}"
                ));
            }
            Clause::imperative(format!(
                "choose a counter on {o}. Put another counter of that kind on it"
            ))
        }
        // "If that creature has haste and Super-Adaptoid doesn't, put a
        // haste counter on Super-Adaptoid. Do the same for flying, first
        // strike, ... and vigilance."
        CounterEffect::KeywordCountersFrom { from, kinds } => {
            let that = ctx.obj(*from);
            let this = this_ref(ctx.card);
            let Some((first, rest)) = kinds.split_first() else {
                return Clause::imperative(String::new());
            };
            let mut s = format!(
                "if {that} has {} and {this} doesn't, put {} on {this}",
                counter_name(*first),
                counters(Num::N(1), *first)
            );
            if !rest.is_empty() {
                let names: Vec<String> =
                    rest.iter().map(|k| counter_name(*k).to_string()).collect();
                let _ = write!(s, ". Do the same for {}", list(&names));
            }
            Clause::imperative(s)
        }
        CounterEffect::RemoveAllWorded { all, them_all, .. } => Clause::imperative(
            if *all {
                "remove all of them"
            } else if *them_all {
                "remove them all"
            } else {
                "remove them"
            }
            .to_string(),
        ),
        // "Target opponent loses all counters." (Suncleanser).
        CounterEffect::RemoveAllCounters { to }
            if matches!(to, Recipient::Target(i) if *i < 64
                && matches!(ctx.targets[*i].base(),
                    Target::Spec(TargetSpec::Player | TargetSpec::Opponent))) =>
        {
            let s = ctx.subj(*to);
            Clause::with_subject(*to, s, "loses all counters".to_string())
        }
        // "Each opponent loses all counters." (Final Act).
        CounterEffect::RemoveAllCounters {
            to: to @ (Recipient::EachOpponent | Recipient::EachPlayer),
        } => {
            let s = ctx.subj(*to);
            Clause::with_subject(*to, s, "loses all counters".to_string())
        }
        CounterEffect::RemoveAllCounters { to } => {
            let o = ctx.obj_written(*to);
            Clause::imperative(format!("remove all counters from {o}"))
        }
        // "For each kind of counter on target permanent or player, give
        // that permanent or player another counter of that kind."
        // (Powerful Broker).
        CounterEffect::DoubleCounters {
            kind: Some(CounterKind::Any),
            to,
        } => {
            let o = ctx.obj(*to);
            let that = o.sub_n("target ", "that ", 1);
            Clause::imperative(format!(
                "for each kind of counter on {o}, give {that} another counter of that kind"
            ))
        }
        CounterEffect::DoubleCounters { kind, to } => {
            let what = kind.map_or("each kind of counter".to_string(), |k| {
                format!("{} counters", counter_name(k))
            });
            // `that target 1` after "one or two target creatures": "on those
            // creatures" (Omnivorous Flytrap).
            if let Recipient::ThatTarget(i) = to
                && ctx.target_mentioned[*i]
                && ctx.is_many(Recipient::Target(*i))
            {
                let noun = pluralize(&ctx.target_noun[*i].clone());
                return Clause::imperative(format!("double the number of {what} on those {noun}"));
            }
            let o = ctx.obj(*to);
            // "on each of those creatures" (Biogenic Upgrade).
            let o = if o.starts_with("those ") && ctx.chose_targets {
                "each of them".to_string()
            } else if o.starts_with("those ") {
                format!("each of {o}")
            } else {
                o
            };
            Clause::imperative(format!("double the number of {what} on {o}"))
        }
    }
}
