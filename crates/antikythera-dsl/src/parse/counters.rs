//! Counter effects: the productions for putting counters on, taking them
//! off, moving, distributing and doubling them. Which production runs for
//! which words is decided in `parse.rs` (`P::verb_first` and `P::clause`,
//! where the order of the alternatives is the grammar's precedence); a
//! function here starts where the dispatching arm's guard left the cursor.
//! docs/development/adding-a-mechanic.md follows `RemoveCounters` through
//! every stage.

use antikythera_core::card::{CounterKind, Num};

use super::{P, R};
use crate::ast::{CounterEffect, Effect, Recipient, Target};
use crate::lex::Tok;

impl P {
    pub(super) fn counter_kind(&mut self) -> R<CounterKind> {
        let kind = match self.next() {
            // "+1/+1", "-0/-1": power/toughness counters (CR 122.1a).
            Some(Tok::Pt {
                power,
                toughness,
                signed: true,
            }) => match CounterKind::from_pt(power, toughness) {
                Some(k) => k,
                None => return self.fail(format!("unknown counter kind {power:+}/{toughness:+}")),
            },
            Some(Tok::Word(w)) if w == "loyalty" => CounterKind::Loyalty,
            Some(Tok::Word(w)) if w == "defense" => CounterKind::Defense,
            Some(Tok::Word(w)) => {
                // "stun", "first strike": the named kinds.
                let two = self.word_at(0).map(|n| format!("{w} {n}"));
                if let Some((_, k)) = two
                    .as_deref()
                    .and_then(|t| CounterKind::NAMED.iter().find(|(n, _)| *n == t))
                {
                    self.pos += 1;
                    *k
                } else if let Some((_, k)) = CounterKind::NAMED.iter().find(|(n, _)| *n == w) {
                    *k
                } else {
                    return self.fail(format!("unknown counter kind `{w}`"));
                }
            }
            _ => return self.fail("expected a counter kind (+1/+1, -1/-1, loyalty, stun, ...)"),
        };
        if !(self.eat_word("counter") || self.eat_word("counters")) {
            return self.unexpected("`counter` or `counters`");
        }
        Ok(kind)
    }

    /// After `put another counter of chosen kind on`, `give another counter of
    /// chosen kind to` (`give`) or `put additional counter of chosen kind on`
    /// (`additional`): the recipient.
    pub(super) fn add_counter_chosen(&mut self, additional: bool, give: bool) -> R<Effect> {
        let to = self.recipient()?;
        Ok(Effect::Counters(CounterEffect::AddCounterChosen {
            to,
            additional,
            give,
        }))
    }

    /// After `random counter kind on`: the recipient, then `from` and the
    /// kinds.
    pub(super) fn random_counter_kind(&mut self) -> R<Effect> {
        let to = self.recipient()?;
        self.expect_word("from")?;
        let mut kinds = Vec::new();
        loop {
            let k = if let Some(Tok::Pt {
                power,
                toughness,
                signed: true,
            }) = self.peek().cloned()
            {
                self.pos += 1;
                match CounterKind::from_pt(power, toughness) {
                    Some(k) => k,
                    None => return self.fail("unknown counter kind"),
                }
            } else {
                let mut words = Vec::new();
                while let Some(Tok::Word(w)) = self.peek().cloned() {
                    words.push(w);
                    self.pos += 1;
                }
                let name = words.join(" ");
                match CounterKind::by_name(&name) {
                    Some(k) => k,
                    None => return self.fail(format!("unknown counter kind `{name}`")),
                }
            };
            kinds.push(k);
            if self.peek() == Some(&Tok::Comma) {
                self.pos += 1;
            } else {
                break;
            }
        }
        if kinds.len() < 2 {
            return self.fail("`random counter kind` needs two kinds or more");
        }
        Ok(Effect::Counters(CounterEffect::RandomCounterKind {
            kinds,
            to,
        }))
    }

    /// `put [plus] choice [short] reach, vigilance, trample counter on <what>`: one of
    /// the kinds, the controller's choice; `plus`: a +1/+1 counter too.
    pub(super) fn put_choice_counter(&mut self, plus_one: bool) -> R<Effect> {
        self.pos += if plus_one { 3 } else { 2 };
        let short = self.eat_word("short");
        let among = !short && self.eat_word("among");
        let mut kinds = Vec::new();
        loop {
            let k = if let Some(Tok::Pt {
                power,
                toughness,
                signed: true,
            }) = self.peek().cloned()
            {
                self.pos += 1;
                match CounterKind::from_pt(power, toughness) {
                    Some(k) => k,
                    None => return self.fail("unknown counter kind"),
                }
            } else {
                let mut words = Vec::new();
                while let Some(Tok::Word(w)) = self.peek().cloned() {
                    if w == "counter" {
                        break;
                    }
                    words.push(w);
                    self.pos += 1;
                }
                let name = words.join(" ");
                match CounterKind::by_name(&name) {
                    Some(k) => k,
                    None => return self.fail(format!("unknown counter kind `{name}`")),
                }
            };
            kinds.push(k);
            if self.peek() == Some(&Tok::Comma) {
                self.pos += 1;
            } else {
                break;
            }
        }
        if kinds.len() < 2 {
            return self.fail("`put choice` needs two kinds or more");
        }
        self.expect_words(&["counter", "on"])?;
        let to = self.recipient()?;
        Ok(Effect::Counters(CounterEffect::ChosenCounterKind {
            kinds,
            to,
            count: Num::N(1),
            plus_one,
            short,
            among,
        }))
    }

    /// After `put either`: a count, two kinds, `counters on` and the
    /// recipient.
    pub(super) fn put_either_counters(&mut self) -> R<Effect> {
        let count = self.num()?;
        let mut kinds = Vec::new();
        loop {
            let k = if let Some(Tok::Pt {
                power,
                toughness,
                signed: true,
            }) = self.peek().cloned()
            {
                self.pos += 1;
                match CounterKind::from_pt(power, toughness) {
                    Some(k) => k,
                    None => return self.fail("unknown counter kind"),
                }
            } else {
                let mut words = Vec::new();
                while let Some(Tok::Word(w)) = self.peek().cloned() {
                    if w == "counters" {
                        break;
                    }
                    words.push(w);
                    self.pos += 1;
                }
                let name = words.join(" ");
                match CounterKind::by_name(&name) {
                    Some(k) => k,
                    None => return self.fail(format!("unknown counter kind `{name}`")),
                }
            };
            kinds.push(k);
            if self.peek() == Some(&Tok::Comma) {
                self.pos += 1;
            } else {
                break;
            }
        }
        if kinds.len() != 2 {
            return self.fail("`put either` takes two kinds");
        }
        self.expect_words(&["counters", "on"])?;
        // `on 1 chosen artifact you control`: one chosen as it resolves.
        let to = if matches!(self.peek(), Some(Tok::Num(1)))
            && self.word_at(1).as_deref() == Some("chosen")
        {
            self.pos += 2;
            let f = self.filter()?;
            let i = if let Some(i) = self.groups.iter().position(|g| *g == f) {
                i
            } else {
                self.groups.push(f);
                self.groups.len() - 1
            };
            let Ok(i) = u16::try_from(i) else {
                return self.fail("too many groups");
            };
            Recipient::ChosenOne(i)
        } else {
            self.recipient()?
        };
        Ok(Effect::Counters(CounterEffect::ChosenCounterKind {
            kinds,
            to,
            count,
            plus_one: false,
            short: false,
            among: false,
        }))
    }

    /// After `add or remove counter of each kind on`: the recipient.
    pub(super) fn add_or_remove_each_kind(&mut self) -> R<Effect> {
        let to = self.recipient()?;
        Ok(Effect::Counters(CounterEffect::AddOrRemoveEachKind { to }))
    }

    /// `for each color put N <kind> counters on chosen <filter> of that color
    /// [win N]`: `CounterEffect::CountersEachColor`.
    pub(super) fn counters_each_color(&mut self) -> R<Effect> {
        self.pos += 4;
        let count = self.num()?;
        let kind = self.counter_kind()?;
        self.expect_words(&["on", "chosen"])?;
        let mut filter = self.filter()?;
        // The filter reads `of that color` as its own words: here it
        // is each color in turn.
        if filter.chosen == Some(crate::ast::OfChosen::ThatColor) {
            filter.chosen = None;
        } else {
            self.expect_words(&["of", "that", "color"])?;
        }
        let win_at = if self.eat_word("win") {
            let n = self.number()?;
            match u8::try_from(n) {
                Ok(n) if n > 0 => n,
                _ => return self.fail("expected a number from 1 to 255 after `win`"),
            }
        } else {
            0
        };
        Ok(Effect::Counters(CounterEffect::CountersEachColor {
            kind,
            count,
            filter,
            win_at,
        }))
    }

    /// `put up to x +1/+0 counters on this capped 4`:
    /// `CounterEffect::AddCountersCapped`.
    pub(super) fn put_counters_capped(&mut self) -> R<Effect> {
        self.pos += 2;
        let count = self.num()?;
        let kind = self.counter_kind()?;
        self.expect_word("on")?;
        let to = self.recipient()?;
        // `put up to 3 lore counters on it`: no cap (Esper Terra).
        let cap = if self.eat_word("capped") {
            self.number()?
        } else {
            u32::MAX
        };
        Ok(Effect::Counters(CounterEffect::AddCountersCapped {
            kind,
            count,
            to,
            cap,
        }))
    }

    /// `put those counters on <what>`: the triggering object's counters,
    /// moved.
    pub(super) fn put_those_counters(&mut self) -> R<Effect> {
        self.pos += 3;
        let to = self.recipient()?;
        Ok(Effect::Counters(CounterEffect::MoveCounters {
            from: Recipient::TriggeringObject,
            to,
            kind: None,
            count: None,
            moved: false,
        }))
    }

    /// `put this creature counters on <what>`: the source's counters, the
    /// source named.
    pub(super) fn put_named_source_counters(&mut self) -> R<Effect> {
        self.pos += 4;
        let to = self.recipient()?;
        Ok(Effect::Counters(CounterEffect::MoveCounters {
            from: Recipient::SourceNamed,
            to,
            kind: None,
            count: None,
            moved: false,
        }))
    }

    /// `put its counters on <what>`: the source's or the triggering object's
    /// counters, moved.
    pub(super) fn put_its_counters(&mut self) -> R<Effect> {
        self.pos += 3;
        let to = self.recipient()?;
        // "put its counters on this creature" in a triggered
        // ability: the triggering object's (Buzzard-Wasp Colony),
        // "its" kept for the rendering (Host of the Hereafter: "if
        // it had counters on it, put its counters on ...").
        let from = if self.its_counters_triggering(to) {
            Recipient::TriggeringIt
        } else {
            Recipient::Source
        };
        Ok(Effect::Counters(CounterEffect::MoveCounters {
            from,
            to,
            kind: None,
            count: None,
            moved: false,
        }))
    }

    /// `put its +1/+1 counters on <what>`: every counter of that kind, moved.
    pub(super) fn put_its_counters_of_kind(&mut self) -> R<Effect> {
        self.pos += 1;
        let kind = self.counter_kind()?;
        self.eat_word("counters");
        self.expect_word("on")?;
        let to = self.recipient()?;
        let from = if self.its_counters_triggering(to) {
            Recipient::TriggeringObject
        } else {
            Recipient::Source
        };
        Ok(Effect::Counters(CounterEffect::MoveCounters {
            from,
            to,
            kind: Some(kind),
            count: None,
            moved: false,
        }))
    }

    /// `move <all counters | N <kind> counters> from <what> onto <what>`:
    /// `CounterEffect::MoveCounters`.
    pub(super) fn move_counters(&mut self) -> R<Effect> {
        let all = self.at_words(&["all", "counters"]);
        let (kind, count) = if self.eat_words(&["all", "counters"]) {
            (None, None)
        } else if self.eat_words(&["any", "number"]) {
            // `move any number +1/+1 counters from ...`.
            let k = self.counter_kind()?;
            (Some(k), Some(antikythera_core::card::MOVE_ANY_NUMBER))
        } else if self.eat_word("X") || self.eat_word("x") {
            // `move X +1/+1 counters from this onto ...`: the X paid.
            let k = self.counter_kind()?;
            self.eat_word("counters");
            (Some(k), Some(antikythera_core::card::MOVE_X))
        } else {
            let n = self.number()?;
            // `move 1 counter from target creature onto ...`: a
            // counter of a kind the controller chooses (Leech
            // Bonder).
            if self.eat_word("counter") || self.eat_word("counters") {
                (None, Some(n))
            } else {
                let k = self.counter_kind()?;
                (Some(k), Some(n))
            }
        };
        self.expect_word("from")?;
        let from = self.recipient()?;
        self.expect_word("onto")?;
        let to = self.recipient()?;
        Ok(Effect::Counters(CounterEffect::MoveCounters {
            from,
            to,
            kind,
            count,
            moved: all,
        }))
    }

    /// `put +1/+1 counters equal <expr> on <what>`: the amount before the
    /// recipient.
    pub(super) fn put_counters_equal(&mut self) -> R<Effect> {
        let kind = self.counter_kind()?;
        self.expect_word("equal")?;
        let expr = self.count_expr()?;
        let count = self.push_count(crate::ast::Count {
            expr,
            style: crate::ast::CountStyle::EqualBefore,
        })?;
        self.expect_word("on")?;
        let to = self.recipient()?;
        Ok(Effect::Counters(CounterEffect::AddCounters {
            kind,
            count,
            to,
        }))
    }

    /// `put N <kind> counters on <what>` and the forms that begin the same
    /// way: a second kind for noncreatures, a list of kinds, one chosen
    /// permanent, one of the targets.
    pub(super) fn put_counters(&mut self) -> R<Effect> {
        let count = self.num()?;
        let kind = self.counter_kind()?;
        // `put 1 +1/+1 counter or loyalty counter on it`.
        if count == Num::N(1) && self.eat_word("or") {
            let other = self.counter_kind()?;
            self.expect_word("on")?;
            let to = self.recipient()?;
            return Ok(Effect::Counters(CounterEffect::AddCounterByType {
                creature: kind,
                other,
                to,
            }));
        }
        let mut more = Vec::new();
        while self.at_word("and") && matches!(self.peek_at(1), Some(Tok::Num(_))) {
            self.pos += 1;
            let n = self.num()?;
            more.push((self.counter_kind()?, n));
        }
        self.expect_word("on")?;
        // `put 1 +1/+1 counter on 1 Snail you control chosen`: a
        // permanent chosen as it resolves.
        if more.is_empty()
            && matches!(self.peek(), Some(Tok::Num(1)))
            && self.word_at(1).as_deref() == Some("chosen")
        {
            self.pos += 2;
            let filter = self.filter()?;
            return Ok(Effect::Counters(CounterEffect::AddCountersChosen {
                kind,
                count,
                filter,
            }));
        }
        // `put 1 stun counter on one of them`: "Put a stun counter
        // on one of them." (one of the targets so far, chosen as
        // it resolves).
        // `on either of them`: "Put a deathtouch counter on either
        // of them." (Call of the Death-Dweller), the same choice.
        let either = self.at_words(&["either", "of", "them"]);
        if more.is_empty() && (either || self.at_words(&["one", "of", "them"])) {
            // "up to two target creature cards with total mana
            // value 3 or less" is one counted target.
            if self.targets.len() < 2 && !matches!(self.targets.last(), Some(Target::Many { .. })) {
                return self.fail("`one of them` needs two targets or more before it");
            }
            self.pos += 3;
            let of = Recipient::Targets(0, self.targets.len());
            return Ok(Effect::Counters(CounterEffect::AddCountersOneOf {
                kind,
                count,
                of,
                either,
            }));
        }
        let to = self.recipient()?;
        if more.is_empty() {
            return Ok(Effect::Counters(CounterEffect::AddCounters {
                kind,
                count,
                to,
            }));
        }
        more.insert(0, (kind, count));
        Ok(Effect::Counters(CounterEffect::AddCounterList {
            counters: more,
            to,
        }))
    }

    /// `distribute N <kind> counters among <group>`.
    pub(super) fn distribute_counters(&mut self) -> R<Effect> {
        let count = self.num()?;
        let kind = self.counter_kind()?;
        self.expect_word("among")?;
        // `among any number of tapped creature your opponents
        // control`: untargeted, chosen as it resolves.
        if self.at_words(&["any", "number", "of"])
            // `... Vehicle target player controls` (Invoke
            // Justice): the player is the target, not the
            // permanents.
            && !(3..8).any(|k| {
                self.word_at(k).as_deref() == Some("target")
                    && !(matches!(self.word_at(k + 1).as_deref(), Some("player" | "opponent"))
                        && self.word_at(k + 2).as_deref() == Some("controls"))
            })
        {
            self.pos += 3;
            if !matches!(count, Num::N(_) | Num::Count(_)) {
                return self.fail("an untargeted distribution takes a number or a count");
            }
            let filter = self.filter()?;
            return Ok(Effect::Counters(CounterEffect::DistributeCountersChosen {
                kind,
                count,
                filter,
            }));
        }
        let to = self.divided_group()?;
        Ok(Effect::Counters(CounterEffect::DistributeCounters {
            kind,
            count,
            to,
        }))
    }

    /// `keyword counters haste, flying from <what>`:
    /// `CounterEffect::KeywordCountersFrom`.
    pub(super) fn keyword_counters_from(&mut self) -> R<Effect> {
        self.pos += 1;
        // Kind names alone, comma-separated ("first strike").
        let mut kinds = Vec::new();
        loop {
            let mut words = Vec::new();
            while let Some(w) = self.word_at(0) {
                if w == "from" {
                    break;
                }
                words.push(w);
                self.pos += 1;
            }
            let name = words.join(" ");
            let Some(k) = CounterKind::by_name(&name).filter(|k| k.keyword().is_some()) else {
                return self.fail(format!("unknown keyword counter `{name}`"));
            };
            kinds.push(k);
            if self.peek() == Some(&Tok::Comma) {
                self.pos += 1;
            } else {
                break;
            }
        }
        self.expect_word("from")?;
        let from = self.recipient()?;
        Ok(Effect::Counters(CounterEffect::KeywordCountersFrom {
            from,
            kinds,
        }))
    }

    /// `remove ... counters from <what>`: the chosen-counter forms first
    /// (`remove 1 counter`, `remove up to ...`), then `CounterEffect::RemoveCounters`
    /// and its `worded` variants.
    #[allow(clippy::too_many_lines)]
    pub(super) fn remove_counters(&mut self) -> R<Effect> {
        // `remove any number +1/+1 counters from among creature you
        // control`: before every form with one recipient, which would stop
        // at `among`.
        if self.at_from_among() {
            return self.remove_counters_among();
        }
        if self.eat_words(&["all", "counters", "from"]) {
            let to = self.recipient()?;
            return Ok(Effect::Counters(CounterEffect::RemoveAllCounters { to }));
        }
        if matches!(self.peek(), Some(Tok::Num(1)))
            && self.word_at(1).as_deref() == Some("counter")
            && self.word_at(2).as_deref() == Some("from")
        {
            self.pos += 3;
            let to = self.recipient()?;
            return Ok(Effect::Counters(CounterEffect::RemoveCounterChosen {
                to,
                up_to: 0,
                up_to_x: false,
                kind: None,
            }));
        }
        // `remove any number counters from target creature you
        // control` (Rhys, the Evermore): one at a time, as many as
        // the controller likes (`up_to` `u8::MAX`).
        if self.at_words(&["any", "number", "counters", "from"]) {
            self.pos += 4;
            let to = self.recipient()?;
            return Ok(Effect::Counters(CounterEffect::RemoveCounterChosen {
                to,
                up_to: u8::MAX,
                up_to_x: false,
                kind: None,
            }));
        }
        // `remove up to 3 counters from target creature`.
        if self.at_words(&["up", "to"])
            && matches!(self.peek_at(2), Some(Tok::Num(_)))
            && self.word_at(3).as_deref() == Some("counters")
        {
            self.pos += 2;
            let n = self.number()?;
            self.expect_words(&["counters", "from"])?;
            let to = self.recipient()?;
            return Ok(Effect::Counters(CounterEffect::RemoveCounterChosen {
                to,
                up_to: u8::try_from(n).unwrap_or(u8::MAX).max(1),
                up_to_x: false,
                kind: None,
            }));
        }
        // `remove up to X counters from target permanent` (Hex
        // Parasite): X the resolution's, then the number removed.
        if self.at_words(&["up", "to", "x", "counters", "from"])
            || self.at_words(&["up", "to", "X", "counters", "from"])
        {
            self.pos += 5;
            let to = self.recipient()?;
            return Ok(Effect::Counters(CounterEffect::RemoveCounterChosen {
                to,
                up_to: 1,
                up_to_x: true,
                kind: None,
            }));
        }
        // `remove up to 4 charge counters from target noncreature
        // artifact` (Gremlin Mine): that kind only, as many as the
        // controller chooses.
        if self.at_words(&["up", "to"]) && matches!(self.peek_at(2), Some(Tok::Num(_))) {
            self.pos += 2;
            let n = self.number()?;
            let kind = self.counter_kind()?;
            if kind == CounterKind::Any {
                return self.fail("`remove up to N <kind> counters` names a kind");
            }
            self.expect_word("from")?;
            let to = self.recipient()?;
            return Ok(Effect::Counters(CounterEffect::RemoveCounterChosen {
                to,
                up_to: u8::try_from(n).unwrap_or(u8::MAX).max(1),
                up_to_x: false,
                kind: Some(kind),
            }));
        }
        // `remove all -1/-1 counters from it`: every counter of
        // that kind (`REMOVE_ALL`).
        let count = if self.eat_word("all") {
            Num::N(antikythera_core::card::REMOVE_ALL)
        } else {
            self.num()?
        };
        // `remove count where Elf you control counters from target
        // permanent` (Thornmantle Striker): any kind.
        let kind = if self.eat_word("counters") || self.eat_word("counter") {
            CounterKind::Any
        } else {
            self.counter_kind()?
        };
        if count == Num::N(antikythera_core::card::REMOVE_ALL) && kind == CounterKind::Any {
            return self.fail("`remove all counters from` names no kind");
        }
        self.expect_word("from")?;
        let to = self.recipient()?;
        // `worded all of them`, `worded them`: "remove all of
        // them", "remove them" (wording only).
        if count == Num::N(antikythera_core::card::REMOVE_ALL) && self.eat_word("worded") {
            let all = self.eat_words(&["all", "of"]);
            self.expect_word("them")?;
            let them_all = !all && self.eat_word("all");
            return Ok(Effect::Counters(CounterEffect::RemoveAllWorded {
                kind,
                to,
                all,
                them_all,
            }));
        }
        Ok(Effect::Counters(CounterEffect::RemoveCounters {
            kind,
            count,
            to,
        }))
    }

    /// Whether this clause has `from among` ahead of it: the removal is
    /// from a group, not from a recipient.
    fn at_from_among(&self) -> bool {
        let mut k = 0;
        loop {
            match self.peek_at(k) {
                None | Some(Tok::Semi | Tok::Newline) => return false,
                _ => {}
            }
            match self.word_at(k).as_deref() {
                Some("from") => return self.word_at(k + 1).as_deref() == Some("among"),
                Some("and" | "then") => return false,
                _ => {}
            }
            k += 1;
        }
    }

    /// `remove <any number | up to N | N> [<kind>] counters from among
    /// <filter>`: `CounterEffect::RemoveCountersAmong`. `counters` alone is
    /// any kind.
    fn remove_counters_among(&mut self) -> R<Effect> {
        let (count, up_to) = if self.eat_words(&["any", "number"]) {
            (Num::N(antikythera_core::card::REMOVE_ALL), true)
        } else {
            let up_to = self.eat_words(&["up", "to"]);
            (self.num()?, up_to)
        };
        let kind = if self.eat_word("counters") || self.eat_word("counter") {
            CounterKind::Any
        } else {
            self.counter_kind()?
        };
        self.expect_words(&["from", "among"])?;
        let filter = self.filter()?;
        // "If you do, put twice that many +1/+1 counters on this
        // creature": `that much` after it is the number removed, whatever
        // the trigger's event.
        self.no_trigger_amount = false;
        Ok(Effect::Counters(CounterEffect::RemoveCountersAmong {
            kind,
            count,
            up_to,
            filter,
        }))
    }

    /// `proliferate`, `proliferate twice [again]`, `proliferate X times`.
    pub(super) fn proliferate(&mut self) -> R<Effect> {
        // `proliferate X times`.
        // `proliferate twice` ("Proliferate twice."), `proliferate
        // twice again` ("proliferate, then proliferate again").
        if self.eat_word("twice") {
            let again = self.eat_word("again");
            return Ok(Effect::Counters(CounterEffect::Proliferate {
                times: Some(Num::N(2)),
                again,
            }));
        }
        let times = if self
            .word_at(0)
            .is_some_and(|w| w.eq_ignore_ascii_case("x") || w == "count")
        {
            let n = self.num()?;
            self.expect_word("times")?;
            Some(n)
        } else {
            None
        };
        Ok(Effect::Counters(CounterEffect::Proliferate {
            times,
            again: false,
        }))
    }

    /// `give another counter of each kind to <what>`: `CounterEffect::DoubleCounters`
    /// of any kind.
    pub(super) fn give_counter_of_each_kind(&mut self) -> R<Effect> {
        self.pos += 6;
        let to = self.recipient()?;
        Ok(Effect::Counters(CounterEffect::DoubleCounters {
            kind: Some(antikythera_core::card::CounterKind::Any),
            to,
        }))
    }

    /// After `double the number of`: `<kind> counters on <what>` or `each kind
    /// of counter on <what>`.
    pub(super) fn double_counters(&mut self) -> R<Effect> {
        let kind = if self.eat_words(&["each", "kind", "of", "counter"]) {
            None
        } else {
            let k = self.counter_kind()?;
            Some(k)
        };
        self.expect_word("on")?;
        let to = self.recipient()?;
        Ok(Effect::Counters(CounterEffect::DoubleCounters { kind, to }))
    }

    /// Whose counters "put its counters on ..." moves: in a triggered
    /// ability, the triggering object's ("put its counters on this
    /// creature", Buzzard-Wasp Colony; "Whenever another creature you
    /// control dies, put its counters on target creature"), unless the
    /// trigger is about the source itself.
    fn its_counters_triggering(&self, to: Recipient) -> bool {
        self.in_trigger
            && !self.in_delayed
            && (to == Recipient::Source
                || !(self.self_trigger || self.no_trigger_player || self.no_trigger_obj))
    }
}
