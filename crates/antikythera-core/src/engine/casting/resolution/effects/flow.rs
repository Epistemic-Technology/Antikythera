//! Instructions that hold other instructions: conditions, repetition, "for
//! each", and abilities that trigger later or reflexively (CR 603.7, 603.12).

use super::on_battlefield;
use crate::card::{
    AbilityDef, AbilityId, ChooseAct, Effect, EffectCond, Num, ObjFilter, PickAct, Recipient,
    ThisWay, ThisWayCond,
};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::state::{DelayedTrigger, GameState, StackAbility, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::TriggerAgainWhileTapped`.
    pub(in crate::engine::casting) fn trigger_again_while_tapped_effect(
        &mut self,
        ctx: &mut EffectCtx,
        to: Recipient,
    ) {
        // Lwaxana Troi, Charming Guest (CR 603.2d).
        let src = ctx.source;
        if !self
            .objects
            .get(src)
            .is_some_and(|o| o.zone == Zone::Battlefield && o.tapped)
        {
            return;
        }
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                self.trigger_again_links.push((src, id));
            }
        }
    }

    /// `Effect::ForEachMovedController`.
    pub(in crate::engine::casting) fn for_each_moved_controller_effect(
        &mut self,
        ctx: &mut EffectCtx,
        verb: ThisWay,
        filter: &ObjFilter,
        effects: &[Effect],
    ) {
        let players: SmallVec<[PlayerId; 4]> = self
            .this_way
            .as_ref()
            .map(|log| {
                log.moved
                    .iter()
                    .filter(|m| m.is(verb) && self.moved_matches(ctx, m, filter))
                    .filter_map(|m| self.lki.get(&m.old).map(|l| l.object.controller))
                    .collect()
            })
            .unwrap_or_default();
        let me = ctx.controller;
        for p in players {
            ctx.controller = p;
            for e in effects {
                self.apply_effect(ctx, e);
            }
        }
        ctx.controller = me;
    }

    /// `Effect::ForEachTargetController`.
    pub(in crate::engine::casting) fn for_each_target_controller_effect(
        &mut self,
        ctx: &mut EffectCtx,
        effects: &[Effect],
    ) {
        let players: SmallVec<[PlayerId; 4]> = ctx
            .targets
            .iter()
            .enumerate()
            .filter(|(i, _)| ctx.legal.get(*i).copied().unwrap_or(true))
            .filter_map(|(_, t)| match t {
                Target::Object(id) => self
                    .objects
                    .get(*id)
                    .filter(|o| o.zone == Zone::Battlefield)
                    .map(|o| o.controller)
                    .or_else(|| self.lki.get(id).map(|l| l.object.controller)),
                Target::Player(_) => None,
            })
            .collect();
        let me = ctx.controller;
        for p in players {
            ctx.controller = p;
            for e in effects {
                self.apply_effect(ctx, e);
            }
        }
        ctx.controller = me;
    }

    /// `Effect::RepeatEach`.
    pub(in crate::engine::casting) fn repeat_each_effect(
        &mut self,
        ctx: &mut EffectCtx,
        times: Num,
        effects: &[Effect],
    ) {
        let n = self.eval_num(times, ctx);
        for _ in 0..n {
            for e in effects {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// `Effect::ForEachCouldnt`.
    pub(in crate::engine::casting) fn for_each_couldnt_effect(
        &mut self,
        ctx: &mut EffectCtx,
        effects: &[Effect],
    ) {
        for _ in 0..ctx.couldnt {
            for e in effects {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// `Effect::PickTarget`.
    pub(in crate::engine::casting) fn pick_target_effect(
        &mut self,
        ctx: &mut EffectCtx,
        first: u8,
        by_controller: bool,
        act: PickAct,
    ) {
        let a = usize::from(first);
        let b = a + 1;
        let legal = |ctx: &EffectCtx, i: usize| {
            ctx.legal.get(i).copied().unwrap_or(true)
                && matches!(ctx.targets.get(i), Some(Target::Object(id))
                    if self.objects.get(*id).is_some_and(|o| o.zone == Zone::Battlefield))
        };
        let cands: Vec<usize> = [a, b].into_iter().filter(|i| legal(ctx, *i)).collect();
        let picked = match cands.as_slice() {
            [] => None,
            [only] => Some(*only),
            _ => {
                let Some(Target::Object(first_id)) = ctx.targets.get(a).copied() else {
                    return;
                };
                let chooser = if by_controller {
                    self.objects[first_id].controller
                } else {
                    ctx.controller
                };
                let options: Vec<Choice> = cands
                    .iter()
                    .filter_map(|i| match ctx.targets[*i] {
                        Target::Object(id) => Some(Choice::Sacrifice(id)),
                        Target::Player(_) => None,
                    })
                    .collect();
                let k = self.choose_mid(chooser, DecisionKind::ChooseCard, options);
                Some(cands[k.min(cands.len() - 1)])
            }
        };
        // The picked one becomes target `first`, the other `first
        // + 1` ("the other"; nothing happens to it if it's illegal).
        if picked == Some(b) {
            ctx.targets.swap(a, b);
            if ctx.legal.len() > b {
                ctx.legal.swap(a, b);
            }
            if ctx.division.len() > b {
                ctx.division.swap(a, b);
            }
        }
        if picked.is_none() {
            ctx.did = false;
            return;
        }
        if let Some(Target::Object(id)) = ctx.targets.get(a).copied() {
            match act {
                crate::card::PickAct::Choose => {}
                crate::card::PickAct::Sacrifice => self.sacrifice(id),
                crate::card::PickAct::Exile => {
                    self.move_object(id, Zone::Exile, false);
                }
            }
        }
    }

    /// `Effect::IfCondition`.
    pub(in crate::engine::casting) fn if_condition_effect(
        &mut self,
        ctx: &mut EffectCtx,
        cond: u16,
        inner: &[Effect],
    ) {
        let holds = self.if_condition_holds(ctx, cond);
        if holds {
            // For an "Otherwise" after it; optional actions inside
            // set it again.
            ctx.did = true;
            for e in inner {
                self.apply_effect(ctx, e);
            }
        } else {
            // "If you control a Raccoon, you may discard a card. If
            // you do, draw a card.": nothing was done.
            ctx.did = false;
        }
    }

    /// `Effect::IfThisWay`.
    pub(in crate::engine::casting) fn if_this_way_effect(
        &mut self,
        ctx: &mut EffectCtx,
        cond: &ThisWayCond,
        then: &[Effect],
    ) {
        let holds = self.this_way_holds(ctx, cond);
        // For an "Otherwise" after it (Dire-Strain Rampage).
        ctx.did = holds;
        if holds {
            // "When you search your library this way, ...": the
            // check is the reflexive ability's trigger event (CR
            // 603.12), whatever the action before set.
            if let [Effect::Reflexive(_)] = then {
                ctx.did = true;
            }
            // "When you discard one or more nonland cards this way,
            // tap up to that many target creatures" (Seasoned
            // Cryomancer): the reflexive ability's amount is the
            // number of matching cards discarded.
            let outer = ctx.trigger_amount;
            // "If the creature the opponent controls is dealt
            // excess damage this way, add that much {R}." (The Last
            // Agni Kai, CR 120.4a): the excess dealt to the
            // matching permanents.
            if cond.verb == crate::card::ThisWay::ExcessDamaged
                && let Some(log) = self.this_way.as_ref()
            {
                ctx.trigger_amount = log
                    .excess_to
                    .iter()
                    .zip(&log.excess_each)
                    .filter(|(id, _)| self.damaged_matches(ctx, cond, **id))
                    .map(|(_, n)| *n)
                    .sum();
            }
            let mut discarded = None;
            if let [Effect::Reflexive(_)] = then
                && cond.verb == crate::card::ThisWay::Discarded
                && let Some(log) = self.this_way.as_ref()
            {
                let matching: SmallVec<[ObjId; 2]> = log
                    .moved
                    .iter()
                    .filter(|m| {
                        m.is(cond.verb)
                            && (!cond.by_you || m.owner == ctx.controller)
                            && cond
                                .filter
                                .as_ref()
                                .is_none_or(|f| self.moved_matches(ctx, m, f))
                    })
                    .map(|m| m.new)
                    .collect();
                ctx.trigger_amount = u32::try_from(matching.len()).unwrap_or(u32::MAX);
                // "When you discard a nonland card this way, ...
                // damage equal to that card's mana value" (Narset
                // of the Ancient Way): the card discarded.
                if ctx.created.is_none() && matching.len() == 1 {
                    discarded = matching.first().copied();
                }
            }
            let created = ctx.created;
            ctx.created = created.or(discarded);
            for e in then {
                self.apply_effect(ctx, e);
            }
            if discarded.is_some() {
                ctx.created = created;
            }
            ctx.trigger_amount = outer;
            // "... its controller may search ... Otherwise, ...":
            // the branch was taken, whatever its "may" chose.
            ctx.did = true;
        }
    }

    /// `Effect::WithX`.
    pub(in crate::engine::casting) fn with_x_effect(
        &mut self,
        ctx: &mut EffectCtx,
        n: Num,
        then: &[Effect],
    ) {
        let outer = ctx.x;
        ctx.x = self.eval_num(n, ctx);
        for e in then {
            self.apply_effect(ctx, e);
        }
        ctx.x = outer;
    }

    /// `Effect::FixAmount`.
    pub(in crate::engine::casting) fn fix_amount_effect(
        &mut self,
        ctx: &mut EffectCtx,
        n: Num,
        then: &[Effect],
    ) {
        let outer = ctx.trigger_amount;
        ctx.trigger_amount = self.eval_num(n, ctx);
        for e in then {
            self.apply_effect(ctx, e);
        }
        ctx.trigger_amount = outer;
    }

    /// `Effect::IfExcessDamage`.
    pub(in crate::engine::casting) fn if_excess_damage_effect(
        &mut self,
        ctx: &mut EffectCtx,
        then: &[Effect],
    ) {
        if self.this_way.as_ref().is_some_and(|l| l.excess > 0) {
            for e in then {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// `Effect::IfAny`.
    pub(in crate::engine::casting) fn if_any_effect(
        &mut self,
        ctx: &mut EffectCtx,
        conds: &[EffectCond],
        then: &[Effect],
    ) {
        let holds = conds.iter().any(|c| match c {
            EffectCond::Static(i) => self.if_condition_holds(ctx, *i),
            c => self.effect_cond_holds(ctx, c),
        });
        // For an "Otherwise" after it.
        ctx.did = holds;
        if holds {
            for e in then {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// `Effect::ChooseAct`.
    pub(in crate::engine::casting) fn choose_act_effect(
        &mut self,
        ctx: &mut EffectCtx,
        act: ChooseAct,
        filter: &ObjFilter,
        count: Num,
        up_to: bool,
    ) {
        let n = self.eval_num(count, ctx) as usize;
        let did = self.choose_act(ctx, act, filter, n, up_to);
        // "Reveal any number of Dragon cards from your hand. When
        // you do, ..." (Invasion of Tarkir): revealing none is still
        // revealing (X can be 0).
        let any_reveal =
            act == crate::card::ChooseAct::RevealFromHand && up_to && n == u32::MAX as usize;
        if did == 0 && !any_reveal {
            ctx.did = false;
        } else if matches!(
            act,
            crate::card::ChooseAct::Discard | crate::card::ChooseAct::Sacrifice
        ) && up_to
        {
            // "You may discard any number of cards. When you do, up
            // to that many target creatures each get -2/-2" (Miasma
            // Demon): the reflexive ability's amount. "Sacrifice
            // any number of lands, then add that much {C}." (Mana
            // Seism) likewise.
            ctx.trigger_amount = u32::try_from(did).unwrap_or(u32::MAX);
        }
    }

    /// `Effect::OneOf`.
    pub(in crate::engine::casting) fn one_of_effect(
        &mut self,
        ctx: &mut EffectCtx,
        options: &[Effect],
    ) {
        let doable: Vec<usize> = (0..options.len())
            .filter(|i| self.can_do(ctx, &options[*i]))
            .collect();
        let Some(&first) = doable.first() else {
            ctx.did = false;
            return;
        };
        let def = self
            .objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
            .expect("a resolving spell or its last known information exists");
        let k = if doable.len() == 1 {
            first
        } else {
            let choices: Vec<Choice> = doable.iter().map(|i| Choice::Mode(*i)).collect();
            // "your choice of lifelink or indestructible": the
            // keyword. Other alternatives go by printed order.
            let labels = doable
                .iter()
                .map(|i| match &options[*i] {
                    Effect::Grant { keywords, .. } => keywords
                        .iter()
                        .map(crate::card::Keyword::name)
                        .collect::<Vec<_>>()
                        .join(", "),
                    _ => String::new(),
                })
                .collect();
            let k = self.choose_mid_labeled(
                ctx.controller,
                DecisionKind::ChooseOption { def },
                choices,
                labels,
            );
            doable[k]
        };
        self.apply_effect(ctx, &options[k]);
    }

    /// `Effect::IfTarget`.
    pub(in crate::engine::casting) fn if_target_effect(
        &mut self,
        ctx: &mut EffectCtx,
        n: u8,
        filter: &ObjFilter,
        then: &[Effect],
        negated: bool,
        last_known: bool,
    ) {
        // `ctx.did` for an "Otherwise" after it ("If it's
        // suspected, exile it. Otherwise, suspect it.").
        if self.nth_target_matches(ctx, n, filter, last_known) == negated {
            ctx.did = false;
        } else {
            ctx.did = true;
            for e in then {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// `Effect::Instead`.
    pub(in crate::engine::casting) fn instead_effect(
        &mut self,
        ctx: &mut EffectCtx,
        cond: &EffectCond,
        base: &[Effect],
        alt: &[Effect],
    ) {
        // CR 608.2c: the later "instead" text modifies the earlier
        // instruction; exactly one of them happens.
        let holds = self.effect_cond_holds(ctx, cond);
        // "you may put it on top of its owner's library instead":
        // declined, the earlier instruction happens.
        if holds && let [Effect::YouMay(_)] = alt {
            self.apply_effect(ctx, &alt[0]);
            if !ctx.did {
                for e in base {
                    self.apply_effect(ctx, e);
                }
            }
        } else {
            let list = if holds { alt } else { base };
            // "If this spell was kicked, instead it deals 10 damage
            // to that permanent or player and the damage can't be
            // prevented." (Urza's Rage): the damage the list deals
            // before the sentence is covered too.
            if list.contains(&Effect::DamageUnpreventable)
                && let Some(log) = &mut self.this_way
            {
                log.unpreventable = true;
            }
            for e in list {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// `Effect::IfKicked`.
    pub(in crate::engine::casting) fn if_kicked_effect(
        &mut self,
        ctx: &mut EffectCtx,
        inner: &[Effect],
    ) {
        // For an "Otherwise" after it (Sheoldred's Restoration), as
        // `IfCondition`.
        let kicked = self.was_kicked(ctx.source);
        ctx.did = kicked;
        if kicked {
            for e in inner {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// `Effect::Otherwise`.
    pub(in crate::engine::casting) fn otherwise_effect(
        &mut self,
        ctx: &mut EffectCtx,
        inner: &[Effect],
    ) {
        if !ctx.did {
            for e in inner {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// `Effect::IfYouDo`.
    pub(in crate::engine::casting) fn if_you_do_effect(
        &mut self,
        ctx: &mut EffectCtx,
        inner: &[Effect],
    ) {
        if ctx.did {
            for e in inner {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// `Effect::IfYouDoOr`.
    pub(in crate::engine::casting) fn if_you_do_or_effect(
        &mut self,
        ctx: &mut EffectCtx,
        cond: u16,
        inner: &[Effect],
    ) {
        if ctx.did || self.if_condition_holds(ctx, cond) {
            for e in inner {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// `Effect::OnExiledReturn`.
    pub(in crate::engine::casting) fn on_exiled_return_effect(
        &mut self,
        ctx: &mut EffectCtx,
        ability: AbilityId,
    ) {
        // CR 603.12: the reflexive ability triggers now and goes on the
        // stack the next time a player would receive priority.
        // CR 603.7: the cards the source exiled "until" carry the
        // delayed ability back with them (`return_exiled_until`).
        let def = self
            .objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
            .expect("a resolving ability or its last known information exists");
        let source = ctx.source;
        for l in &mut self.linked_exiles {
            if l.source == source && l.until && l.on_return.is_none() {
                l.on_return = Some((ability, ctx.controller, def));
            }
        }
    }

    /// `Effect::Reflexive`.
    pub(in crate::engine::casting) fn reflexive_effect(
        &mut self,
        ctx: &mut EffectCtx,
        ability: AbilityId,
    ) {
        if ctx.did {
            let def = self
                .objects
                .get(ctx.source)
                .map(|o| o.def)
                .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
                .expect("a resolving spell or its last known information exists");
            let timestamp = self.tick();
            // "You may pay {X}. When you do, put X +1/+1 counters
            // on this creature": the reflexive ability's X is the
            // resolution's.
            if ctx.x > 0 {
                self.reflexive_x.push((timestamp, ctx.x));
            }
            // "When you do, Bolg deals damage equal to that
            // creature's power": the creature sacrificed this way.
            if let Some(log) = &self.this_way
                && !log.moved.is_empty()
            {
                let moved = log.moved.clone();
                self.reflexive_moved.push((timestamp, moved));
            }
            // "Reveal any number of Dragon cards from your hand.
            // When you do, ... the number of cards revealed this
            // way" (Invasion of Tarkir).
            if !ctx.revealed.is_empty() {
                self.reflexive_revealed
                    .push((timestamp, ctx.revealed.clone()));
            }
            // "You may pay {1}. When you do, Hankyu deals ...": the
            // reflexive ability names the same granter (CR 113.2c).
            if let Some(g) = self.this_way.as_ref().and_then(|l| l.granter) {
                self.pending_granters.push((timestamp, g));
            }
            // "When one or more Equipment become attached to that
            // creature this way, that creature deals damage ..."
            // (Thorin, Mountain-king): the permanent they became
            // attached to.
            let host = self
                .this_way
                .as_ref()
                .and_then(|l| l.attached.last().map(|(_, h)| *h));
            self.pending_triggers.push(crate::state::PendingTrigger {
                trigger_other: ctx.trigger_other,
                controller: ctx.controller,
                ability: StackAbility {
                    ability,
                    source: ctx.source,
                    def,
                    // "Create an Axe token. When you do, attach it
                    // to target creature you control": the
                    // reflexive ability carries what the ability
                    // just created as its object ("that token").
                    trigger_obj: ctx.created.or(host).or(ctx.trigger_obj),
                    trigger_player: ctx.trigger_player,
                    trigger_amount: ctx.trigger_amount,
                },
                timestamp,
            });
        }
    }

    /// `Effect::Delayed`.
    #[allow(clippy::too_many_lines)]
    pub(in crate::engine::casting) fn delayed_effect(
        &mut self,
        ctx: &mut EffectCtx,
        ability: AbilityId,
        about: Recipient,
        this_turn: bool,
        watch_source: bool,
    ) {
        let def = self
            .objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
            .expect("a resolving spell or its last known information exists");
        // "Until your next turn, whenever ...", "Until the end of
        // your next turn, whenever ..." (CR 603.7c, 611.2b).
        let until = match self.lasting {
            Some(crate::card::Lasting::YourNextTurn) if this_turn => {
                crate::state::DelayedUntil::YourNextTurn
            }
            Some(crate::card::Lasting::EndOfYourNextTurn) if this_turn => {
                crate::state::DelayedUntil::EndOfYourNextTurn
            }
            _ => crate::state::DelayedUntil::ThisTurn,
        };
        // "If you do, at the beginning of the next end step, create
        // a token that's a copy of that artifact" (a sacrificed
        // one): the trigger is about the permanent as it last
        // existed on the battlefield (CR 707.2), not the card it
        // became.
        let lki_copy = about == Recipient::TriggeringObject
            && ctx.trigger_obj.is_some_and(|o| {
                !self.objects.contains_key(o)
                    && self
                        .lki
                        .get(&o)
                        .is_some_and(|l| l.object.zone == Zone::Battlefield)
            })
            && self.pool.ability(ability).effects().iter().any(|e| {
                matches!(
                    e,
                    Effect::CreateTokenCopy {
                        of: Recipient::SameObject,
                        ..
                    }
                )
            });
        let mut abouts: SmallVec<[Target; 2]> = match ctx.trigger_obj {
            Some(o) if lki_copy => smallvec::smallvec![Target::Object(o)],
            _ => self.recipients(ctx, about).into_iter().collect(),
        };
        // A source that has left since the ability triggered: the
        // delayed trigger is still made, about the object it was
        // (CR 400.7, 603.7c), so the rest of what it does happens
        // ("exile it and up to one creature that saddled it",
        // Fortune blinked in response).
        if abouts.is_empty()
            && about == Recipient::Source
            && !self.objects.contains_key(ctx.source)
            && self.lki.contains_key(&ctx.source)
        {
            abouts.push(Target::Object(ctx.source));
        }
        // "... for each of those cards that are still exiled": the
        // cards this resolution exiled, remembered for it.
        let remembered = if self.pool.get(def).counts.iter().any(|c| {
            matches!(c, crate::card::CountExpr::ThoseStillExiled)
                || matches!(c, crate::card::CountExpr::Times(_, inner)
                    if matches!(**inner, crate::card::CountExpr::ThoseStillExiled))
        }) {
            let group: SmallVec<[ObjId; 4]> =
                self.this_way.as_ref().map_or_else(SmallVec::new, |log| {
                    log.moved
                        .iter()
                        .filter(|m| m.is(crate::card::ThisWay::Exiled))
                        .map(|m| m.new)
                        .collect()
                });
            self.remembered_exiles.push(group);
            u32::try_from(self.remembered_exiles.len()).unwrap_or(0)
        } else {
            0
        };
        // "At the beginning of that turn's end step" (Chance for
        // Glory): waits for the extra turn this resolution created
        // last to begin.
        let turn = match self.pool.ability(ability) {
            AbilityDef::Triggered(t)
                if matches!(t.trigger, crate::card::TriggerSpec::ThatExtraTurnStep(_)) =>
            {
                match self.extra_turns.len() {
                    0 => 0,
                    n => crate::state::extra_turn_anchor(n - 1),
                }
            }
            _ => self.turn_number,
        };
        // A delayed triggered mana ability (High Tide) is looked
        // for as permanents are tapped for mana until the turn ends.
        let mana =
            this_turn && matches!(self.pool.ability(ability), AbilityDef::ManaTrigger { .. });
        if mana {
            let n = u32::try_from(abouts.len()).unwrap_or(0);
            self.eot_mana_triggers += n;
            self.mana_trigger_sources += n;
        }
        // "Return those cards ... at the beginning of the next end
        // step": one ability about all of them (CR 603.7), which
        // does it at once.
        if abouts.len() > 1 && !lki_copy && self.about_a_group(ability) {
            let all: SmallVec<[ObjId; 4]> = abouts
                .iter()
                .filter_map(|t| match t {
                    Target::Object(id) => self.current_object(*id),
                    Target::Player(_) => None,
                })
                .collect();
            if let [first, rest @ ..] = all.as_slice()
                && !rest.is_empty()
            {
                self.delayed_groups
                    .push((*first, ability, SmallVec::from_slice(rest)));
                abouts = smallvec::smallvec![Target::Object(*first)];
            }
        }
        for t in abouts {
            // "Target player draws a card at the beginning of the
            // next turn's upkeep" (Sapphire Charm): a delayed
            // trigger about a player, `that player` in its effects.
            let id = match t {
                Target::Object(id) => id,
                Target::Player(p) => {
                    self.delayed_triggers.push(DelayedTrigger {
                        controller: ctx.controller,
                        ability: StackAbility {
                            ability,
                            source: ctx.source,
                            def,
                            trigger_obj: None,
                            trigger_player: Some(p),
                            trigger_amount: ctx.trigger_amount,
                        },
                        this_turn,
                        forever: false,
                        watch_source: false,
                        turn,
                        until,
                        chosen: ctx.chosen,
                    });
                    continue;
                }
            };
            // "That card": the object it became after the effect
            // that moved it (CR 400.7 exceptions).
            let Some(id) = (if lki_copy {
                Some(id)
            } else {
                self.current_object(id)
            }) else {
                continue;
            };
            self.delayed_triggers.push(DelayedTrigger {
                controller: ctx.controller,
                ability: StackAbility {
                    ability,
                    source: ctx.source,
                    def,
                    trigger_obj: Some(id),
                    trigger_player: None,
                    // The remembered exile group's index when the
                    // ability counts it, else the creating
                    // ability's amount.
                    trigger_amount: if remembered != 0 {
                        remembered
                    } else {
                        ctx.trigger_amount
                    },
                },
                this_turn,
                forever: false,
                watch_source,
                turn,
                until,
                chosen: ctx.chosen,
            });
            self.emit(Event::DelayedTriggerCreated {
                source: ctx.source,
                def,
                about: id,
            });
        }
    }
}
