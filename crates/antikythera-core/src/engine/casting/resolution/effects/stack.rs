//! Effects on spells and abilities on the stack as they resolve: countering
//! (CR 701.6), changing targets (CR 115.7), and what a spell is given.

use super::on_battlefield;
use crate::card::{CounterKind, CounteredTo, Keyword, KeywordSet, Num, Recipient};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::ids::ObjId;
use crate::mana::ManaCost;
use crate::state::{GameState, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::Counter`.
    pub(in crate::engine::casting) fn counter_effect(
        &mut self,
        ctx: &mut EffectCtx,
        to: Recipient,
        dest: CounteredTo,
    ) {
        for t in self.recipients(ctx, to) {
            if let Target::Object(id) = t {
                // An ability's source, for "that permanent" once
                // it is countered (CR 113.7).
                let source = self
                    .objects
                    .get(id)
                    .filter(|o| o.zone == Zone::Stack)
                    .and_then(|o| o.ability)
                    .map(|a| a.source);
                self.counter_spell(id, dest, ctx.controller);
                // "for each spell and ability countered this way"
                // (Glen Elendra's Answer): it left the stack.
                if self.objects.get(id).is_none_or(|o| o.zone != Zone::Stack)
                    && let Some(log) = self.this_way.as_mut()
                {
                    log.countered += 1;
                    log.countered_sources.extend(source);
                }
                // "You may cast that card ... for as long as it
                // remains exiled.": the exiled permanent card; any
                // exiled card (Kheru Spellsnatcher).
                if matches!(
                    dest,
                    crate::card::CounteredTo::ExilePermanent | crate::card::CounteredTo::Exile
                ) {
                    ctx.created = self
                        .current_object(id)
                        .filter(|n| self.objects.get(*n).is_some_and(|o| o.zone == Zone::Exile));
                }
            }
        }
    }

    /// `Effect::ChangeTarget`.
    pub(in crate::engine::casting) fn change_target_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
    ) {
        for t in self.recipients(ctx, what) {
            if let Target::Object(id) = t {
                self.change_target(id, ctx.controller);
            }
        }
    }

    /// `Effect::ChangeTargetToThis`.
    pub(in crate::engine::casting) fn change_target_to_this_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
    ) {
        for t in self.recipients(ctx, what) {
            if let Target::Object(id) = t {
                self.change_target_to(id, ctx.controller, Target::Object(ctx.source));
            }
        }
    }

    /// `Effect::ChangeTargetTo`.
    pub(in crate::engine::casting) fn change_target_to_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
        to: Recipient,
    ) {
        let new = self
            .recipients(ctx, to)
            .into_iter()
            .find_map(|t| on_battlefield(self, t));
        if let Some(new) = new {
            for t in self.recipients(ctx, what) {
                if let Target::Object(id) = t {
                    self.change_target_to(id, ctx.controller, Target::Object(new));
                }
            }
        }
    }

    /// `Effect::NewTargets`.
    pub(in crate::engine::casting) fn new_targets_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
        how: u8,
    ) {
        for t in self.recipients(ctx, what) {
            if let Target::Object(id) = t {
                self.choose_new_targets(id, ctx.controller, how == 2);
            }
        }
    }

    /// `Effect::CounterUnlessPays`.
    pub(in crate::engine::casting) fn counter_unless_pays_effect(
        &mut self,
        ctx: &mut EffectCtx,
        to: Recipient,
        mana: &ManaCost,
        x: Num,
        dest: CounteredTo,
        discard: u8,
    ) {
        // "{1} for each card in your hand": counted as it resolves.
        let x = self.eval_num(x, ctx);
        for t in self.recipients(ctx, to) {
            let Target::Object(id) = t else {
                continue;
            };
            let Some(o) = self.objects.get(id) else {
                continue;
            };
            if o.zone != Zone::Stack {
                continue;
            }
            let (ctl, def) = (o.controller, o.def);
            let req = mana.requirements(x);
            // "unless its controller discards a card": that many
            // cards in hand (their hand: any, CR 701.9).
            let can_pay = match discard {
                0 => self.can_pay(ctl, &req),
                u8::MAX => true,
                n => self.player(ctl).hand.len() >= usize::from(n),
            };
            let pays = can_pay
                && self.choose_mid(
                    ctl,
                    DecisionKind::PayOrCounter { def },
                    vec![Choice::Accept, Choice::Decline],
                ) == 0;
            // "If they do, ..." sees the payment.
            ctx.did = pays;
            if pays && discard == u8::MAX {
                let hand: SmallVec<[ObjId; 8]> = self.player(ctl).hand.iter().copied().collect();
                for card in hand {
                    self.discard_card(ctl, card);
                }
            } else if pays && discard > 0 {
                self.discard_n(ctl, u32::from(discard));
            } else if pays {
                self.pay(ctl, &req);
            } else {
                self.counter_spell(id, dest, ctx.controller);
            }
        }
    }

    /// `Effect::SpellGainsForever`.
    pub(in crate::engine::casting) fn spell_gains_forever_effect(
        &mut self,
        ctx: &mut EffectCtx,
        keywords: KeywordSet,
    ) {
        if let Some(id) = ctx.trigger_obj
            && self.objects.get(id).is_some_and(|o| o.zone == Zone::Stack)
        {
            self.spell_grants
                .push((id, keywords, ctx.source, ctx.controller, true, None));
        }
    }

    /// `Effect::SpellUncounterable`.
    pub(in crate::engine::casting) fn spell_uncounterable_effect(&mut self, ctx: &mut EffectCtx) {
        if let Some(id) = ctx.trigger_obj
            && self.objects.get(id).is_some_and(|o| o.zone == Zone::Stack)
        {
            self.uncounterable_spells.push(id);
        }
    }

    /// `Effect::TargetUncounterable`.
    pub(in crate::engine::casting) fn target_uncounterable_effect(
        &mut self,
        ctx: &mut EffectCtx,
        r: Recipient,
    ) {
        for t in self.recipients(ctx, r) {
            if let Target::Object(id) = t
                && self.objects.get(id).is_some_and(|o| o.zone == Zone::Stack)
            {
                self.uncounterable_spells.push(id);
            }
        }
    }

    /// `Effect::SpellGains`.
    pub(in crate::engine::casting) fn spell_gains_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
        keywords: KeywordSet,
    ) {
        for t in self.recipients(ctx, what) {
            if let Target::Object(id) = t
                && self.objects.get(id).is_some_and(|o| o.zone == Zone::Stack)
            {
                // "it gains rebound" (Ojer Pakpatiq): the spell is
                // exiled as it resolves (CR 702.88a), a mark on this
                // object (CR 400.7).
                if keywords.contains(Keyword::Rebound)
                    && let Some(o) = self.objects.get_mut(id)
                {
                    o.marks |= crate::state::OBJ_REBOUND;
                }
                self.spell_gains.push((id, keywords));
            }
        }
    }

    /// `Effect::SpellBloodthirst`.
    pub(in crate::engine::casting) fn spell_bloodthirst_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
        n: u32,
    ) {
        for t in self.recipients(ctx, what) {
            if let Target::Object(id) = t
                && self.objects.get(id).is_some_and(|o| o.zone == Zone::Stack)
            {
                self.spell_bloodthirst.push((id, n));
            }
        }
    }

    /// `Effect::SpellEntersWith`.
    pub(in crate::engine::casting) fn spell_enters_with_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
        count: Num,
        kind: CounterKind,
    ) {
        let n = self.eval_num(count, ctx);
        if n > 0 {
            for t in self.recipients(ctx, what) {
                if let Target::Object(id) = t
                    && self.objects.get(id).is_some_and(|o| o.zone == Zone::Stack)
                {
                    if kind == CounterKind::PlusOnePlusOne {
                        self.spell_counters.push((id, n));
                    } else {
                        // "That planeswalker enters with an
                        // additional loyalty counter on it." (Dark
                        // Intimations): taken up as the spell's
                        // permanent enters (`put_onto_battlefield_with`).
                        self.copy_counters.push((id, kind, n));
                    }
                }
            }
        }
    }
}
