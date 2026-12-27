//! Counters put on and taken off as an effect resolves (CR 122).
//! docs/development/adding-a-mechanic.md follows `RemoveCounters` through
//! the compiler to here.

use super::on_battlefield;
use crate::card::{CounterKind, Num, ObjFilter, REMOVE_ALL, Recipient};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::engine::objects::PlayerCounter;
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::state::{GameState, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::RemoveCounters`: `count` counters of `kind` (`REMOVE_ALL`:
    /// every one) from each of `to`, on the battlefield, suspended, or the
    /// source in exile. Sets `ctx.did` to whether any came off and, for
    /// `REMOVE_ALL`, `ctx.x` to how many.
    pub(in crate::engine::casting) fn remove_counters_effect(
        &mut self,
        ctx: &mut EffectCtx,
        kind: CounterKind,
        count: Num,
        to: Recipient,
    ) {
        // "Remove a bait counter from this Equipment. If you do,
        // ...": with none to remove, it isn't done (CR 608.2c).
        let mut removed = false;
        // "Remove all charge counters from this artifact. Add one
        // mana of any color for each charge counter removed this
        // way." (Coalition Relic): how many came off is the X of
        // what follows.
        let all = count == Num::N(REMOVE_ALL);
        let mut total = 0;
        // CR 608.2h: the number is determined once, at the first
        // permanent or card there is to remove from (none, and a
        // number a player chooses isn't asked for), not again after
        // counters have come off ("remove X counters from each ...,
        // where X is the number of counters on this").
        let mut once: Option<u32> = None;
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                let before = self.objects[id].counters(CounterKind::Any);
                let n = match once {
                    Some(n) => n,
                    None => *once.insert(self.eval_num(count, ctx)),
                };
                if kind == CounterKind::Any && !all {
                    // "Remove X counters from target permanent"
                    // (Thornmantle Striker): each of a kind the
                    // controller chooses (CR 608.2d).
                    self.remove_counters_chosen(ctx, id, None, n, false);
                } else {
                    self.remove_counters(id, kind, n);
                }
                let after = self
                    .objects
                    .get(id)
                    .map_or(0, |o| o.counters(CounterKind::Any));
                total += before.saturating_sub(after);
                removed |= after < before;
            } else if let Some(id) = self.suspended_target(t).or_else(|| {
                // "remove an egg counter from it" (Darigaaz
                // Reincarnated): an ability of a card in exile
                // removing counters from that card.
                (to == Recipient::Source
                    && t == Target::Object(ctx.source)
                    && self
                        .objects
                        .get(ctx.source)
                        .is_some_and(|o| o.zone == Zone::Exile))
                .then_some(ctx.source)
            }) {
                // "Remove two time counters from target permanent
                // or suspended card."
                let n = match once {
                    Some(n) => n,
                    None => *once.insert(self.eval_num(count, ctx)),
                };
                let before = self.objects[id].counters(CounterKind::Any);
                self.remove_exiled_counters(id, kind, n);
                removed |= self
                    .objects
                    .get(id)
                    .is_some_and(|o| o.counters(CounterKind::Any) < before);
            }
        }
        if all {
            ctx.x = total;
            // "remove all +1/+1 counters from Ashling, and it deals
            // that much damage ..." (Ashling the Pilgrim): outside a
            // triggered ability, "that much" is the number removed.
            if ctx.trigger_obj.is_none() && ctx.trigger_player.is_none() && ctx.trigger_amount == 0
            {
                ctx.trigger_amount = total;
            }
        }
        ctx.did = removed;
    }

    /// `Effect::RemoveCountersAmong`: `count` counters of `kind` from the
    /// permanents matching `filter`, a counter at a time from whichever of
    /// them the controller chooses (CR 608.2d). With `up_to`, or "any
    /// number" (`REMOVE_ALL`), the controller may stop. Sets `ctx.x` and
    /// `ctx.trigger_amount` to the number removed, and `ctx.did` to whether
    /// what was asked for was done: all `count` of them, or with `up_to` at
    /// least one.
    pub(in crate::engine::casting) fn remove_counters_among_effect(
        &mut self,
        ctx: &mut EffectCtx,
        kind: CounterKind,
        count: Num,
        up_to: bool,
        filter: &ObjFilter,
    ) {
        let any_number = count == Num::N(REMOVE_ALL);
        let want = if any_number {
            u32::MAX
        } else {
            self.eval_num(count, ctx)
        };
        let optional = up_to || any_number;
        let mut removed = 0;
        while removed < want {
            let holders = self.counter_holders(ctx, kind, filter);
            if holders.is_empty() {
                break;
            }
            // Exactly N, with one place to take them from or no more
            // than N there: nothing to choose.
            let there: u32 = holders.iter().map(|(_, n)| *n).sum();
            let forced = !optional && (holders.len() == 1 || there <= want - removed);
            let pick = if forced {
                0
            } else {
                let mut options: Vec<Choice> = holders
                    .iter()
                    .map(|(id, _)| Choice::Sacrifice(*id))
                    .collect();
                if optional {
                    options.push(Choice::Done);
                }
                self.choose_mid(ctx.controller, DecisionKind::ChooseCard, options)
            };
            // "Done" is the last option.
            let Some(&(id, had)) = holders.get(pick) else {
                break;
            };
            if kind == CounterKind::Any {
                // Of a kind the controller chooses (CR 608.2d).
                self.remove_counters_chosen(ctx, id, None, 1, false);
            } else {
                self.remove_counters(id, kind, 1);
            }
            let has = self.objects.get(id).map_or(0, |o| o.counters(kind));
            if has >= had {
                break;
            }
            removed += had - has;
        }
        // "If you do, put twice that many +1/+1 counters on this
        // creature." (Galloping Lizrog); "equal to the number of counters
        // removed this way" (Sensational Spider-Man).
        ctx.x = removed;
        ctx.trigger_amount = removed;
        ctx.did = if optional {
            removed > 0
        } else {
            removed == want
        };
    }

    /// `Effect::AddCounters`.
    pub(in crate::engine::casting) fn add_counters_effect(
        &mut self,
        ctx: &mut EffectCtx,
        kind: CounterKind,
        count: Num,
        to: Recipient,
    ) {
        // CR 608.2h: the number is determined once, before any
        // counter is put ("put X +1/+1 counters on each creature
        // you control, where X is this creature's power").
        let n = self.eval_num(count, ctx);
        // "for each creature you control with power greater than
        // that creature's base power, put a number of +1/+1
        // counters on that creature equal to the difference"
        // (Sovereign Okinec Ahau): each recipient's own difference,
        // all judged before any counter is put (CR 608.2h).
        let per: Option<Vec<u32>> = self.is_power_over_base(count, ctx).then(|| {
            self.recipients(ctx, to)
                .into_iter()
                .map(|t| {
                    on_battlefield(self, t).map_or(0, |id| {
                        let p = self.characteristics(id).map_or(0, |c| c.power);
                        let b = crate::layers::base_power(self, id).unwrap_or(p);
                        u32::try_from(p - b).unwrap_or(0)
                    })
                })
                .collect()
        });
        let mut any = false;
        let mut each_put = 0;
        for (i, t) in self.recipients(ctx, to).into_iter().enumerate() {
            let n = per.as_ref().map_or(n, |v| v.get(i).copied().unwrap_or(0));
            if let Some(id) = on_battlefield(self, t) {
                let before = self.objects[id].counters(kind);
                self.add_counters(id, kind, n);
                // Not onto one that "can't have counters put on it"
                // (Solemnity).
                let more = self
                    .objects
                    .get(id)
                    .map_or(0, |o| o.counters(kind).saturating_sub(before));
                let put = more > 0;
                any |= put;
                each_put += more;
                // "each creature that had a +1/+1 counter put on it
                // this way" (Fangs of Kalonia).
                if put
                    && let Some(log) = self.this_way.as_mut()
                    && !log.countered_objs.contains(&id)
                {
                    log.countered_objs.push(id);
                }
            } else if let Some(id) = self.suspended_target(t) {
                // "Put two time counters on target ... suspended
                // card."
                self.objects[id].add_counters(kind, n);
                any |= n > 0;
            }
        }
        // "You may put a charge counter on this artifact. If you do, ..."
        // (Sphinx-Bone Wand) that has left or can't have
        // counters put on it (CR 608.2c).
        if !any {
            ctx.nothing_done();
        }
        // "Put a counter on it. When you do": once for each (CR 603.12a).
        if count == Num::N(1) {
            ctx.each_put = each_put;
        }
    }

    /// `Effect::AddCountersOneOf`.
    pub(in crate::engine::casting) fn add_counters_one_of_effect(
        &mut self,
        ctx: &mut EffectCtx,
        kind: CounterKind,
        count: Num,
        of: Recipient,
    ) {
        let n = self.eval_num(count, ctx);
        let cands: Vec<ObjId> = self
            .recipients(ctx, of)
            .into_iter()
            .filter_map(|t| on_battlefield(self, t))
            .collect();
        let picked = match cands.as_slice() {
            [] => None,
            [only] => Some(*only),
            _ => {
                let options = cands.iter().map(|id| Choice::Sacrifice(*id)).collect();
                let k = self.choose_mid(ctx.controller, DecisionKind::ChooseCard, options);
                Some(cands[k.min(cands.len() - 1)])
            }
        };
        match picked {
            Some(id) => {
                let before = self.objects[id].counters(kind);
                self.add_counters(id, kind, n);
                if self
                    .objects
                    .get(id)
                    .is_none_or(|o| o.counters(kind) <= before)
                {
                    ctx.nothing_done();
                }
            }
            None => ctx.nothing_done(),
        }
    }

    /// `Effect::CountersEachColor`.
    pub(in crate::engine::casting) fn counters_each_color_effect(
        &mut self,
        ctx: &EffectCtx,
        kind: CounterKind,
        count: Num,
        filter: &ObjFilter,
        win_at: u8,
    ) {
        let n = self.eval_num(count, ctx);
        let p = ctx.controller;
        let mut put: SmallVec<[ObjId; 5]> = SmallVec::new();
        for color in crate::mana::Color::ALL {
            let cands: Vec<ObjId> = self
                .permanents_of(p)
                .filter(|id| {
                    self.characteristics(*id).is_some_and(|c| {
                        c.colors.contains(color)
                            && filter.matches(*id, p, &c, Some(ctx.source), Some(p))
                    }) && self.status_ok(filter, *id)
                })
                .collect();
            let id = match cands.as_slice() {
                [] => continue,
                [only] => *only,
                _ => {
                    let options = cands.iter().map(|id| Choice::Sacrifice(*id)).collect();
                    let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
                    cands[k.min(cands.len() - 1)]
                }
            };
            let before = self.objects[id].counters(kind);
            self.add_counters(id, kind, n);
            // "If you put +1/+1 counters on five Dragons": only
            // where counters were put (CR 122.6).
            if self
                .objects
                .get(id)
                .is_some_and(|o| o.counters(kind) > before)
                && !put.contains(&id)
            {
                put.push(id);
            }
        }
        if win_at > 0 && put.len() >= usize::from(win_at) && self.player(p).lost.is_none() {
            self.win_game(p);
        }
    }

    /// `Effect::AddCountersCapped`.
    pub(in crate::engine::casting) fn add_counters_capped_effect(
        &mut self,
        ctx: &EffectCtx,
        kind: CounterKind,
        count: Num,
        to: Recipient,
        cap: u32,
    ) {
        let n = self.eval_num(count, ctx);
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                let room = cap.saturating_sub(self.objects[id].counters(kind));
                let max = n.min(room);
                if max == 0 {
                    continue;
                }
                // "Up to": how many, the most first (CR 608.2d).
                let pick = self.choose_mid(
                    ctx.controller,
                    DecisionKind::ChooseX { spell: ctx.source },
                    (0..=max.min(99)).rev().map(Choice::X).collect(),
                );
                let k = max.min(99).saturating_sub(u32::try_from(pick).unwrap_or(0));
                if k > 0 {
                    // The ability can't bring the total above the cap,
                    // whatever multiplies the counters (CR 101.2).
                    let old = self.counter_cap.replace((id, kind, cap));
                    self.add_counters(id, kind, k);
                    self.counter_cap = old;
                }
            }
        }
    }

    /// `Effect::DistributeCounters`.
    pub(in crate::engine::casting) fn distribute_counters_effect(
        &mut self,
        ctx: &EffectCtx,
        kind: CounterKind,
        to: Recipient,
    ) {
        for (t, n) in Self::divided(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                self.add_counters(id, kind, n);
            }
        }
    }

    /// `Effect::DistributeOne`.
    pub(in crate::engine::casting) fn distribute_one_effect(
        &mut self,
        ctx: &mut EffectCtx,
        kind: CounterKind,
    ) {
        let found = ctx.created.filter(|id| {
            self.objects
                .get(*id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
        });
        ctx.did = found.is_some();
        if let Some(id) = found {
            match self
                .distributing
                .iter_mut()
                .find(|(o, k, _)| *o == id && *k == kind)
            {
                Some(d) => d.2 += 1,
                None => self.distributing.push((id, kind, 1)),
            }
        }
    }

    /// `Effect::DistributeFlush`.
    pub(in crate::engine::casting) fn distribute_flush_effect(&mut self) {
        // CR 608.2d: the division is made, then the counters are put
        // on each object at once.
        for (id, kind, n) in std::mem::take(&mut self.distributing) {
            if self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
            {
                self.add_counters(id, kind, n);
            }
        }
    }

    /// `Effect::RemoveCounterChosen`.
    pub(in crate::engine::casting) fn remove_counter_chosen_effect(
        &mut self,
        ctx: &mut EffectCtx,
        to: Recipient,
        up_to: u8,
        up_to_x: bool,
        kind: Option<CounterKind>,
    ) {
        // "up to X": the resolution's X is the limit, then the
        // number removed ("for each counter removed this way").
        let (limit, optional) = if up_to_x {
            (ctx.x, true)
        } else {
            (u32::from(up_to).max(1), up_to > 0)
        };
        let mut removed = 0;
        for t in self.recipients(ctx, to) {
            if let Target::Player(p) = t {
                if kind.is_none() {
                    removed += self.remove_player_counters_chosen(ctx, p, limit, optional);
                }
                continue;
            }
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            removed += self.remove_counters_chosen(ctx, id, kind, limit, optional);
        }
        if up_to_x {
            ctx.x = removed;
        }
    }

    /// `Effect::AddCounterChosen`.
    pub(in crate::engine::casting) fn add_counter_chosen_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
    ) {
        // Dathon, His Heart Open: a kind among those on it, the
        // controller's choice when there are several.
        let def = self
            .objects
            .get(ctx.source)
            .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
            .map(|o| o.def);
        for t in self.recipients(ctx, to) {
            // "Choose a counter on target permanent or player. Give
            // that permanent or player another counter of that
            // kind." (Animation Module): a player's poison or
            // energy (CR 122.1).
            if let Target::Player(p) = t {
                let kinds = self.player_counters(p);
                let i = match def {
                    _ if kinds.is_empty() => continue,
                    Some(def) if kinds.len() > 1 => self.choose_mid_labeled(
                        ctx.controller,
                        DecisionKind::ChooseOption { def },
                        (0..kinds.len()).map(Choice::Mode).collect(),
                        kinds
                            .iter()
                            .map(|(k, _)| format!("add a {}", k.label()))
                            .collect(),
                    ),
                    _ => 0,
                };
                if let Some((k, _)) = kinds.get(i) {
                    self.add_player_counters(p, *k, 1, Some(ctx.controller));
                }
                continue;
            }
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            let kinds: SmallVec<[CounterKind; 4]> = self.objects[id]
                .counters
                .iter()
                .filter(|(_, n)| *n > 0)
                .map(|(k, _)| *k)
                .collect();
            let i = match def {
                _ if kinds.is_empty() => continue,
                Some(def) if kinds.len() > 1 => self.choose_mid_labeled(
                    ctx.controller,
                    DecisionKind::ChooseOption { def },
                    (0..kinds.len()).map(Choice::Mode).collect(),
                    kinds
                        .iter()
                        .map(|k| format!("add a {}", crate::decision::counter_label(*k)))
                        .collect(),
                ),
                _ => 0,
            };
            if let Some(k) = kinds.get(i) {
                self.add_counters(id, *k, 1);
            }
        }
    }

    /// `Effect::AddOrRemoveEachKind`.
    pub(in crate::engine::casting) fn add_or_remove_each_kind_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
    ) {
        // "For each kind of counter on target permanent, put another
        // counter of that kind on it or remove one from it." (Quarry
        // Hauler): the kinds on it as it resolves, one choice each.
        let def = self
            .objects
            .get(ctx.source)
            .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
            .map(|o| o.def);
        for t in self.recipients(ctx, to) {
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            let kinds: SmallVec<[CounterKind; 4]> = self.objects[id]
                .counters
                .iter()
                .filter(|(_, n)| *n > 0)
                .map(|(k, _)| *k)
                .collect();
            for k in kinds {
                if self
                    .objects
                    .get(id)
                    .is_none_or(|o| o.zone != Zone::Battlefield)
                {
                    break;
                }
                let label = crate::decision::counter_label(k);
                let i = match def {
                    Some(def) => self.choose_mid_labeled(
                        ctx.controller,
                        DecisionKind::ChooseOption { def },
                        vec![Choice::Mode(0), Choice::Mode(1)],
                        vec![format!("add a {label}"), format!("remove a {label}")],
                    ),
                    None => 0,
                };
                if i == 0 {
                    self.add_counters(id, k, 1);
                } else {
                    self.remove_counters(id, k, 1);
                }
            }
        }
    }

    /// `Effect::RandomCounterKind`.
    pub(in crate::engine::casting) fn random_counter_kind_effect(
        &mut self,
        ctx: &EffectCtx,
        kinds: &[CounterKind],
        to: Recipient,
    ) {
        for t in self.recipients(ctx, to) {
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            let missing: SmallVec<[CounterKind; 10]> = kinds
                .iter()
                .copied()
                .filter(|k| self.objects[id].counters(*k) == 0)
                .collect();
            if missing.is_empty() {
                continue;
            }
            let i = rand::Rng::random_range(&mut self.rng, 0..missing.len());
            self.add_counters(id, missing[i], 1);
        }
    }

    /// `Effect::ChosenCounterKind`.
    pub(in crate::engine::casting) fn chosen_counter_kind_effect(
        &mut self,
        ctx: &EffectCtx,
        kinds: &[CounterKind],
        to: Recipient,
        count: Num,
        plus_one: bool,
    ) {
        // Invoke the Ancients: one choice for each permanent.
        let n = self.eval_num(count, ctx);
        let def = self
            .objects
            .get(ctx.source)
            .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
            .map(|o| o.def);
        // None, and nothing chosen, with no counters to put.
        let to = if n == 0 {
            SmallVec::new()
        } else {
            self.recipients(ctx, to)
        };
        for t in to {
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            let i = match def {
                Some(def) if kinds.len() > 1 => self.choose_mid_labeled(
                    ctx.controller,
                    DecisionKind::ChooseOption { def },
                    (0..kinds.len()).map(Choice::Mode).collect(),
                    kinds
                        .iter()
                        .map(|k| format!("put a {}", crate::decision::counter_label(*k)))
                        .collect(),
                ),
                _ => 0,
            };
            // "Put a +1/+1 counter and a counter from among ..."
            // (Elspeth Resplendent): both after the choice.
            if plus_one {
                self.add_counters(id, CounterKind::PlusOnePlusOne, 1);
            }
            if let Some(k) = kinds.get(i) {
                self.add_counters(id, *k, n);
            }
        }
    }

    /// `Effect::KeywordCountersFrom`.
    pub(in crate::engine::casting) fn keyword_counters_from_effect(
        &mut self,
        ctx: &EffectCtx,
        from: Recipient,
        kinds: &[CounterKind],
    ) {
        let Some(other) = self
            .recipients(ctx, from)
            .into_iter()
            .find_map(|t| on_battlefield(self, t))
        else {
            return;
        };
        let src = ctx.source;
        for k in kinds {
            let Some(kw) = k.keyword() else {
                continue;
            };
            if !self
                .objects
                .get(src)
                .is_some_and(|o| o.zone == Zone::Battlefield)
            {
                return;
            }
            let theirs = self.characteristics(other).is_some_and(|c| c.has(kw));
            let mine = self.characteristics(src).is_some_and(|c| c.has(kw));
            if theirs && !mine {
                self.add_counters(src, *k, 1);
            }
        }
    }

    /// `Effect::RemoveAllCounters`.
    pub(in crate::engine::casting) fn remove_all_counters_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
    ) {
        for t in self.recipients(ctx, to) {
            // "Target opponent loses all counters." (Suncleanser;
            // CR 122.1): every kind.
            if let Target::Player(p) = t {
                for (k, n) in self.player_counters(p) {
                    self.remove_player_counters(p, k, n);
                }
                continue;
            }
            if let Some(id) = on_battlefield(self, t) {
                self.remove_all_counters(id);
            }
        }
    }

    /// `Effect::AddEnergy`.
    pub(in crate::engine::casting) fn add_energy_effect(
        &mut self,
        ctx: &mut EffectCtx,
        count: Num,
        who: Recipient,
    ) {
        let n = self.eval_num(count, ctx);
        let mut any = false;
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                let had = self.player(p).energy;
                // "Players can't get counters." (Solemnity).
                // "If you would put one or more counters on a
                // permanent or player, put twice that many ..."
                // (Innkeeper's Talent) and the rest, in the
                // player's order.
                self.add_player_counters(p, PlayerCounter::Energy, n, Some(ctx.controller));
                any |= self.player(p).energy > had;
            }
        }
        // "You may get {E}{E}. If you don't, ..." (Synth Eradicator).
        if !any {
            ctx.nothing_done();
        }
    }

    /// `Effect::PayEnergy` of `PAY_ANY_ENERGY`.
    pub(in crate::engine::casting) fn pay_any_energy_effect(&mut self, ctx: &mut EffectCtx) {
        // "You may pay any amount of {E}" (CR 107.14): how much,
        // chosen now (all first, the engine's default).
        let p = ctx.controller;
        let have = self.player(p).energy;
        let options: Vec<Choice> = (0..=have.min(99)).rev().map(Choice::X).collect();
        let k = self.choose_mid(p, DecisionKind::ChooseX { spell: ctx.source }, options);
        let paid = have.min(99).saturating_sub(u32::try_from(k).unwrap_or(0));
        self.spend_energy(p, paid);
        ctx.x = paid;
        ctx.trigger_amount = paid;
        self.bump();
    }

    /// `Effect::PayEnergyCount`.
    pub(in crate::engine::casting) fn pay_energy_count_effect(
        &mut self,
        ctx: &mut EffectCtx,
        count: Num,
    ) {
        let p = ctx.controller;
        let n = self.eval_num(count, ctx);
        if self.player(p).energy >= n {
            self.spend_energy(p, n);
            self.bump();
        } else {
            ctx.did = false;
        }
    }

    /// `Effect::PayEnergy`.
    pub(in crate::engine::casting) fn pay_energy_effect(&mut self, ctx: &mut EffectCtx, n: u32) {
        let p = ctx.controller;
        if self.player(p).energy >= n {
            self.spend_energy(p, n);
            self.bump();
        } else {
            ctx.did = false;
        }
    }

    /// `Effect::AddPoison`.
    pub(in crate::engine::casting) fn add_poison_effect(
        &mut self,
        ctx: &EffectCtx,
        count: Num,
        who: Recipient,
        rad: bool,
    ) {
        let n = self.eval_num(count, ctx);
        let kind = if rad {
            PlayerCounter::Rad
        } else {
            PlayerCounter::Poison
        };
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t
                && n > 0
            {
                self.add_player_counters(p, kind, n, Some(ctx.controller));
            }
        }
    }

    /// `Effect::Proliferate`.
    pub(in crate::engine::casting) fn proliferate_effect(&mut self, ctx: &EffectCtx, times: Num) {
        // "If you would proliferate, proliferate twice instead."
        // (Tekuthal): each such ability doubles each proliferation
        // (CR 614.5: each applies once to each of them).
        let times = self
            .eval_num(times, ctx)
            .saturating_mul(self.proliferate_factor(ctx.controller));
        for _ in 0..times {
            // Each proliferation puts its counters in an event of its own.
            self.own_event();
            self.proliferate(ctx.controller);
            // "Whenever you proliferate" (CR 701.34).
            self.emit(Event::Acted {
                player: ctx.controller,
                obj: None,
                action: crate::card::KeywordAction::Proliferate,
                n: 1,
            });
        }
    }

    /// `Effect::AddCounterByType`.
    pub(in crate::engine::casting) fn add_counter_by_type_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        creature: CounterKind,
        other: CounterKind,
    ) {
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t)
                && let Some(c) = self.characteristics(id)
            {
                // Either kind, whatever the permanent is ("You may put a
                // +1/+1 counter on a planeswalker or a loyalty counter on a
                // creature", Elspeth Conquers Death's ruling): the kind that
                // does something for it first.
                let walker = c.types.contains(crate::card::CardType::Planeswalker);
                let kinds = if walker && !c.is_creature() {
                    [other, creature]
                } else {
                    [creature, other]
                };
                let def = self.source_def(ctx);
                let labels = kinds
                    .iter()
                    .map(|k| crate::decision::counter_label(*k))
                    .collect();
                let k = self.choose_mid_labeled(
                    ctx.controller,
                    DecisionKind::ChooseOption { def },
                    vec![Choice::Mode(0), Choice::Mode(1)],
                    labels,
                );
                self.add_counters(id, kinds[usize::from(k == 1)], 1);
            }
        }
    }

    /// `Effect::MoveSourceCounters`.
    pub(in crate::engine::casting) fn move_source_counters_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
    ) {
        let n = self
            .objects
            .get(ctx.source)
            .map(|o| o.counters(CounterKind::PlusOnePlusOne))
            .or_else(|| {
                self.lki
                    .get(&ctx.source)
                    .map(|l| l.object.counters(CounterKind::PlusOnePlusOne))
            })
            .unwrap_or(0);
        if n > 0 {
            for t in self.recipients(ctx, to) {
                if let Some(id) = on_battlefield(self, t) {
                    let outer = std::mem::replace(&mut self.modular_putting, true);
                    self.add_counters(id, CounterKind::PlusOnePlusOne, n);
                    self.modular_putting = outer;
                }
            }
        }
    }

    /// `Effect::EntersWith`.
    pub(in crate::engine::casting) fn enters_with_effect(
        &mut self,
        ctx: &EffectCtx,
        kind: CounterKind,
        count: Num,
    ) {
        // "this creature enters with a +1/+1 counter on it" in an "as
        // this enters" ability: taken up by `Replacement::EnterDoing`
        // for the entering object; nothing for one already entered.
        let n = self.eval_num(count, ctx);
        if n > 0
            && self
                .objects
                .get(ctx.source)
                .is_some_and(|o| o.zone != Zone::Battlefield)
        {
            self.copy_counters.push((ctx.source, kind, n));
        }
    }

    /// `Effect::DoubleCounters` of every kind.
    pub(in crate::engine::casting) fn double_each_counter_kind_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
    ) {
        // "For each kind of counter on target permanent or player, give
        // that permanent or player another counter of that kind."
        for t in self.recipients(ctx, to) {
            if let Target::Player(p) = t {
                for (k, _) in self.player_counters(p) {
                    self.add_player_counters(p, k, 1, Some(ctx.controller));
                }
                continue;
            }
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            let kinds: SmallVec<[CounterKind; 4]> = self.objects[id]
                .counters
                .iter()
                .filter(|(_, n)| *n > 0)
                .map(|(k, _)| *k)
                .collect();
            for k in kinds {
                self.add_counters(id, k, 1);
            }
        }
    }

    /// `Effect::DoubleCounters`.
    pub(in crate::engine::casting) fn double_counters_effect(
        &mut self,
        ctx: &EffectCtx,
        kind: Option<CounterKind>,
        to: Recipient,
    ) {
        for t in self.recipients(ctx, to) {
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            // CR 701.10e: as many as it already has, each kind.
            let have: SmallVec<[(CounterKind, u32); 2]> = self.objects[id]
                .counters
                .iter()
                .copied()
                .filter(|(k, n)| *n > 0 && kind.is_none_or(|w| w == *k))
                .collect();
            for (k, n) in have {
                self.add_counters(id, k, n);
            }
        }
    }
}

/// What only this family calls.
impl GameState {
    /// Whether `n` is the per-recipient `CountExpr::PowerOverBase`.
    fn is_power_over_base(&self, n: crate::card::Num, ctx: &EffectCtx) -> bool {
        let crate::card::Num::Count(i) = n else {
            return false;
        };
        let def = ctx.counts.or_else(|| {
            self.objects
                .get(ctx.source)
                .map(|o| o.def)
                .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
        });
        def.and_then(|d| self.pool.get(d).counts.get(i as usize))
            .is_some_and(|e| matches!(e, crate::card::CountExpr::PowerOverBase))
    }

    /// The permanents matching `filter` that have a counter of `kind`
    /// (`CounterKind::Any`: any counter), each with how many, for
    /// `Effect::RemoveCountersAmong` and its "you may".
    pub(in crate::engine::casting) fn counter_holders(
        &self,
        ctx: &EffectCtx,
        kind: CounterKind,
        filter: &ObjFilter,
    ) -> SmallVec<[(ObjId, u32); 8]> {
        self.battlefield
            .iter()
            .filter_map(|id| {
                let n = self.objects[*id].counters(kind);
                (n > 0 && self.filter_matches(filter, *id, ctx.source, ctx.controller))
                    .then_some((*id, n))
            })
            .collect()
    }

    /// Remove up to `limit` counters from the permanent `id`, one at a
    /// time, each of a kind its controller (`ctx.controller`) chooses
    /// among those on it (only `only`, if given) (CR 608.2d); with
    /// `optional` the player may stop (`Choice::Done`, last). Asks only
    /// when there is a choice to make. Returns how many came off.
    fn remove_counters_chosen(
        &mut self,
        ctx: &EffectCtx,
        id: ObjId,
        only: Option<CounterKind>,
        limit: u32,
        optional: bool,
    ) -> u32 {
        let def = self
            .objects
            .get(ctx.source)
            .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
            .map(|o| o.def);
        let mut removed = 0;
        for _ in 0..limit {
            let Some(o) = self.objects.get(id) else {
                break;
            };
            if o.zone != Zone::Battlefield {
                break;
            }
            let kinds: SmallVec<[CounterKind; 4]> = o
                .counters
                .iter()
                .filter(|(k, n)| *n > 0 && only.is_none_or(|w| w == *k))
                .map(|(k, _)| *k)
                .collect();
            let n = kinds.len();
            if n == 0 {
                break;
            }
            let i = match def {
                Some(def) if n > 1 || optional => {
                    let mut options: Vec<Choice> = (0..n).map(Choice::Mode).collect();
                    if optional {
                        options.push(Choice::Done);
                    }
                    let labels = kinds
                        .iter()
                        .map(|k| format!("remove a {}", crate::decision::counter_label(*k)))
                        .collect();
                    self.choose_mid_labeled(
                        ctx.controller,
                        DecisionKind::ChooseOption { def },
                        options,
                        labels,
                    )
                }
                _ => 0,
            };
            if i >= n {
                break;
            }
            self.remove_counters(id, kinds[i], 1);
            removed += 1;
        }
        removed
    }

    /// Up to `limit` counters of kinds the controller chooses come off the
    /// player `p` ("Remove up to five counters from target ... opponent",
    /// Price of Betrayal; CR 122.1): how many did.
    fn remove_player_counters_chosen(
        &mut self,
        ctx: &EffectCtx,
        p: PlayerId,
        limit: u32,
        optional: bool,
    ) -> u32 {
        let def = self
            .objects
            .get(ctx.source)
            .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
            .map(|o| o.def);
        let mut removed = 0;
        while removed < limit {
            let kinds = self.player_counters(p);
            let i = match def {
                _ if kinds.is_empty() => break,
                Some(def) if kinds.len() > 1 || optional => {
                    let mut options: Vec<Choice> = (0..kinds.len()).map(Choice::Mode).collect();
                    if optional {
                        options.push(Choice::Done);
                    }
                    let labels = kinds
                        .iter()
                        .map(|(k, _)| format!("remove a {}", k.label()))
                        .collect();
                    self.choose_mid_labeled(
                        ctx.controller,
                        DecisionKind::ChooseOption { def },
                        options,
                        labels,
                    )
                }
                _ => 0,
            };
            let Some((kind, _)) = kinds.get(i) else {
                break;
            };
            self.remove_player_counters(p, *kind, 1);
            removed += 1;
        }
        removed
    }

    /// Proliferate (CR 701.34a): `p` chooses any number of permanents and
    /// players that have a counter, one at a time with "done", and each
    /// chosen gets one more counter of each kind it has. Unanswered, the
    /// engine's pick stands: `p`'s own permanents with a counter other
    /// than stun or one that lowers power and toughness, opponents'
    /// permanents with such a counter, `p` with energy and opponents
    /// with poison.
    fn proliferate(&mut self, p: PlayerId) {
        let wanted = |k: CounterKind, mine: bool| {
            if k == CounterKind::Stun || k.pt().is_some_and(|(p, t)| p + t < 0) {
                !mine
            } else {
                mine
            }
        };
        // The candidates, the engine's picks first: (choice, default).
        let mut cands: Vec<(Target, bool)> = Vec::new();
        for id in &self.battlefield {
            let o = &self.objects[*id];
            if o.counters.iter().any(|(_, n)| *n > 0) {
                let mine = o.controller == p;
                let pick = o.counters.iter().any(|(k, n)| *n > 0 && wanted(*k, mine));
                cands.push((Target::Object(*id), pick));
            }
        }
        for q in self.players_in_game() {
            let has = self.player_counters(q);
            if !has.is_empty() {
                // Energy helps its player; the other kinds hurt.
                let pick = has
                    .iter()
                    .any(|(k, _)| (*k == PlayerCounter::Energy) == (q == p));
                cands.push((Target::Player(q), pick));
            }
        }
        cands.sort_by_key(|(_, pick)| !pick);
        let mut chosen: SmallVec<[Target; 8]> = SmallVec::new();
        while !cands.is_empty() {
            // The next default pick is the first option; once none is
            // left, "done" is.
            let picks = cands.iter().filter(|(_, pick)| *pick).count();
            let mut options: Vec<Choice> = cands.iter().map(|(t, _)| Choice::Target(*t)).collect();
            options.insert(picks, Choice::Done);
            let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
            if k == picks {
                break;
            }
            let i = if k > picks { k - 1 } else { k };
            chosen.push(cands.remove(i).0);
        }
        for t in chosen {
            match t {
                Target::Object(id) => {
                    let kinds: SmallVec<[CounterKind; 2]> = self.objects[id]
                        .counters
                        .iter()
                        .filter(|(_, n)| *n > 0)
                        .map(|(k, _)| *k)
                        .collect();
                    for k in kinds {
                        self.add_counters(id, k, 1);
                    }
                }
                Target::Player(q) => {
                    for (k, _) in self.player_counters(q) {
                        self.add_player_counters(q, k, 1, Some(p));
                    }
                }
            }
        }
    }
}
