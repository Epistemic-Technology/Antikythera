//! Instructions that hold other instructions: conditions, repetition, "for
//! each", and abilities that trigger later or reflexively (CR 603.7, 603.12).

use super::on_battlefield;
use crate::card::{
    AbilityDef, AbilityId, CardRef, ChooseAct, CounterKind, Effect, EffectCond, Num, ObjFilter,
    PickAct, Recipient, ThisWay, ThisWayCond,
};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::{EffectCtx, Idle};
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::state::{DelayedTrigger, GameState, StackAbility, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::TriggerAgainWhileTapped`.
    pub(in crate::engine::casting) fn trigger_again_while_tapped_effect(
        &mut self,
        ctx: &EffectCtx,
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
                    .filter(|m| m.is(verb) && !m.component() && self.moved_matches(ctx, m, filter))
                    .filter_map(|m| self.lki.get(&m.old).map(|l| l.object.controller))
                    .collect()
            })
            .unwrap_or_default();
        let me = ctx.controller;
        let outer = ctx.trigger_player;
        for p in players {
            // "that land's controller" (Stench of Evil) is "that player".
            ctx.controller = p;
            ctx.trigger_player = Some(p);
            for e in effects {
                self.apply_effect(ctx, e);
            }
        }
        ctx.controller = me;
        ctx.trigger_player = outer;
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

    /// The effects of a conditional that holds. An instruction among them
    /// that can do nothing doesn't bring on an "Otherwise" after it: only a
    /// "you may" declined inside does ("if you don't, ...").
    pub(super) fn apply_branch(&mut self, ctx: &mut EffectCtx, effects: &[Effect]) {
        let outer = std::mem::replace(&mut ctx.idle, Idle::No);
        let mut done: SmallVec<[usize; 2]> = SmallVec::new();
        for (i, e) in effects.iter().enumerate() {
            if done.contains(&i) {
                continue;
            }
            let said = self.begin_enters_as(ctx, effects, i, effects.len());
            self.apply_effect(ctx, e);
            done.extend(self.end_enters_as(said));
        }
        ctx.idle = if ctx.did || ctx.idle == Idle::No {
            outer
        } else {
            Idle::Branch
        };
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
            self.apply_branch(ctx, inner);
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
            // "If a card with the chosen name was milled this way, you gain
            // life equal to its mana value." (Lammastide Weave) with more
            // than one milled (CR 701.17d): those that match.
            let milled = (cond.verb == crate::card::ThisWay::Milled
                && ctx.milled_together().len() > 1)
                .then(|| ctx.milled.clone());
            if milled.is_some()
                && let Some(f) = &cond.filter
                && let Some(log) = self.this_way.as_ref()
            {
                let matches = |id: &ObjId| {
                    let m = log.moved.iter().rev().find(|m| m.new == *id);
                    m.is_some_and(|m| self.moved_matches(ctx, m, f))
                };
                let those: SmallVec<[ObjId; 2]> =
                    ctx.milled.iter().copied().filter(matches).collect();
                if let Some(last) = those.last() {
                    ctx.created = Some(*last);
                    ctx.milled = those;
                }
            }
            for e in then {
                self.apply_effect(ctx, e);
            }
            if discarded.is_some() || milled.is_some() {
                ctx.created = created;
            }
            if let Some(m) = milled {
                ctx.milled = m;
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
            self.apply_branch(ctx, then);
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
        // you do, ..." (Invasion of Tarkir), "Tap any number of untapped
        // artifacts you control. When you do, ..." (Yotia Declares War):
        // none is a number too, and the reflexive ability still triggers
        // (their rulings).
        let any_number = matches!(
            act,
            crate::card::ChooseAct::RevealFromHand | crate::card::ChooseAct::Tap
        ) && up_to
            && n == u32::MAX as usize;
        // Only some of them: not done, for "if you do".
        let short = !up_to && n != u32::MAX as usize && did < n;
        // "Mill three cards. Then return a land card ... If you can't, ...":
        // about the return, not a mill that fell short before it.
        if std::mem::take(&mut ctx.mill_short) {
            ctx.did = true;
        }
        if short || did == 0 && !any_number {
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
            self.apply_branch(ctx, then);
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
            self.apply_branch(ctx, inner);
        }
    }

    /// `Effect::Otherwise`.
    pub(in crate::engine::casting) fn otherwise_effect(
        &mut self,
        ctx: &mut EffectCtx,
        inner: &[Effect],
    ) {
        if !ctx.did && ctx.idle != Idle::Branch {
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
            self.apply_branch(ctx, inner);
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
            self.apply_branch(ctx, inner);
        }
    }

    /// `Effect::OnExiledReturn`.
    pub(in crate::engine::casting) fn on_exiled_return_effect(
        &mut self,
        ctx: &EffectCtx,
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

    /// `Effect::ReflexiveTokens`.
    pub(in crate::engine::casting) fn reflexive_tokens_effect(
        &mut self,
        ctx: &EffectCtx,
        ability: AbilityId,
        token: CardRef,
        each: bool,
    ) {
        let made: SmallVec<[ObjId; 2]> = ctx
            .created_tokens
            .iter()
            .copied()
            .filter(|id| self.objects.get(*id).is_some_and(|o| o.def == token))
            .collect();
        for id in made.into_iter().take(if each { usize::MAX } else { 1 }) {
            self.reflexive_effect(ctx, ability, each.then_some(id));
        }
    }

    /// `Effect::Reflexive`; `about` is the token it is about, for one of
    /// several (`Effect::ReflexiveTokens`).
    pub(in crate::engine::casting) fn reflexive_effect(
        &mut self,
        ctx: &EffectCtx,
        ability: AbilityId,
        about: Option<ObjId>,
    ) {
        if ctx.did && !ctx.drew_short {
            let def = self
                .objects
                .get(ctx.source)
                .map(|o| o.def)
                .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
                .expect("a resolving spell or its last known information exists");
            let timestamp = self.tick();
            // "When you do, shuffle target nonland permanent ... with mana
            // value X or less ..., where X is the number of creatures
            // tapped this way" (Teferi Akosa of Zhalfir): the number is
            // known as the ability triggers and its target is chosen
            // after (CR 603.12, 603.3d), so the ability carries it as its
            // amount (`trigger_rel_ok`).
            let bound = self
                .pool
                .ability(ability)
                .targets()
                .iter()
                .find_map(|s| self.this_way_bound(*s, ctx.source));
            let trigger_amount = bound.map_or(ctx.trigger_amount, |n| self.eval_num(n, ctx));
            // "When one or more Equipment become attached to that
            // creature this way, that creature deals damage ..."
            // (Thorin, Mountain-king): the permanent they became
            // attached to.
            let host = self
                .this_way
                .as_ref()
                .and_then(|l| l.attached.last().map(|(_, h)| *h));
            let trigger = crate::state::PendingTrigger {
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
                    trigger_obj: about.or(ctx.created).or(host).or(ctx.trigger_obj),
                    trigger_player: ctx.trigger_player,
                    trigger_amount,
                },
                timestamp,
            };
            // "When you do, if it has four or more quest counters on it,
            // ..." (Earthbender Ascension): with the condition false it
            // doesn't trigger (CR 603.4, 603.12).
            if !self.leading_if_holds(&trigger) {
                return;
            }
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
            self.pending_triggers.push(trigger);
        }
    }

    /// `Effect::Delayed`.
    #[allow(clippy::too_many_lines)]
    pub(in crate::engine::casting) fn delayed_effect(
        &mut self,
        ctx: &EffectCtx,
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
        if self.gained_in_exile(ability, def) {
            return;
        }
        // "Until your next turn, whenever ...", "Until the end of
        // your next turn, whenever ..." (CR 603.7c, 611.2b).
        let until = match self.lasting {
            Some(crate::card::Lasting::YourNextTurn) if this_turn => {
                crate::state::DelayedUntil::YourNextTurn
            }
            Some(crate::card::Lasting::EndOfYourNextTurn) if this_turn => {
                crate::state::DelayedUntil::EndOfYourNextTurn
            }
            Some(crate::card::Lasting::SourceTapped) if this_turn => {
                // CR 611.2b: over before it began.
                if !self
                    .objects
                    .get(ctx.source)
                    .is_some_and(|o| o.zone == Zone::Battlefield && o.tapped)
                {
                    return;
                }
                crate::state::DelayedUntil::WhileSourceTapped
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
                    } | Effect::Procedure {
                        what: crate::card::Procedure::HalfCounteredCopy,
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
        // Fortune blinked in response). Not about the card it became:
        // "exile it. Return it to the battlefield ..." returns nothing if
        // it was killed in response (Aetherling's ruling).
        let left = abouts.is_empty()
            && about == Recipient::Source
            && !self.objects.contains_key(ctx.source)
            && self.lki.contains_key(&ctx.source);
        if left {
            abouts.push(Target::Object(ctx.source));
        }
        // "Counter target spell. ... where X is that spell's mana value."
        // (Plasm Capture): the trigger is about the spell as it last existed
        // on the stack (CR 608.2h), with its X (CR 202.3e), not about the
        // card it became; a copy of a spell became none.
        let spell_left = match about {
            Recipient::Target(i) if ctx.legal.get(i).copied().unwrap_or(false) => ctx
                .targets
                .get(i)
                .and_then(|t| match t {
                    Target::Object(id) if !self.objects.contains_key(*id) => Some(*id),
                    _ => None,
                })
                .filter(|id| {
                    self.lki
                        .get(id)
                        .is_some_and(|l| l.object.zone == Zone::Stack && l.object.ability.is_none())
                }),
            _ => None,
        };
        if let Some(id) = spell_left {
            abouts = smallvec::smallvec![Target::Object(id)];
        }
        // "... for each of those cards that are still exiled": the
        // cards this resolution exiled, remembered for it.
        let returns_both = matches!(self.pool.ability(ability), AbilityDef::Triggered(t)
        if t.effects.iter().any(|e| matches!(e, Effect::Procedure {
            what: crate::card::Procedure::ReturnBothUnderYou,
            ..
        })));
        let remembered = if returns_both {
            // "That card and the sacrificed card": the cost's sacrifice.
            let group = self.this_way.as_ref().map_or_else(SmallVec::new, |log| {
                log.moved
                    .iter()
                    .filter(|m| m.is(crate::card::ThisWay::Sacrificed))
                    .map(|m| m.new)
                    .collect()
            });
            self.remembered_exiles.push(group);
            u32::try_from(self.remembered_exiles.len()).unwrap_or(0)
        } else if self.pool.get(def).counts.iter().any(|c| {
            matches!(c, crate::card::CountExpr::ThoseStillExiled)
                || matches!(c, crate::card::CountExpr::Times(_, inner)
                    if matches!(**inner, crate::card::CountExpr::ThoseStillExiled))
        }) || matches!(self.pool.ability(ability), AbilityDef::Triggered(t)
        if t.effects.iter().any(|e| matches!(e, Effect::Procedure {
            what: crate::card::Procedure::JarReturn
                | crate::card::Procedure::ReturnBorrowed,
            ..
        }))) {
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
            // "At the beginning of that combat" (World at War): waits for
            // the combat phase this resolution added.
            AbilityDef::Triggered(t)
                if t.trigger
                    == crate::card::TriggerSpec::ThatExtraTurnStep(
                        crate::turn::Step::BeginningOfCombat,
                    ) =>
            {
                crate::state::late_combat_anchor(self.late_combat_count)
            }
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
        // What this resolution chose, or its source as it entered or in an
        // earlier chapter: kept, since the source may have left ("Once a
        // chapter ability has triggered, the ability on the stack won't be
        // affected ... if it leaves the battlefield", Medomai's Prophecy;
        // CR 603.7, 608.2h).
        let chosen = self.resolution_chosen(ctx);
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
                        chosen,
                    });
                    continue;
                }
            };
            // "That card": the object it became after the effect
            // that moved it (CR 400.7 exceptions).
            let Some(id) = (if lki_copy || left || spell_left.is_some() {
                Some(id)
            } else {
                self.current_object(id)
            }) else {
                continue;
            };
            if id != ctx.source && !self.objects.contains_key(ctx.source) {
                self.delayed_after_move.push((ctx.source, ability));
            }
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
                chosen,
            });
            self.emit(Event::DelayedTriggerCreated {
                source: ctx.source,
                def,
                about: id,
            });
        }
    }
}

/// What only this family calls.
impl GameState {
    /// The kind of counter the controller removes from `id` ("remove a
    /// counter from ..."): asked when it has more than one kind.
    fn choose_counter_kind(&mut self, ctx: &EffectCtx, id: ObjId) -> Option<CounterKind> {
        let kinds: SmallVec<[CounterKind; 4]> = self.objects[id]
            .counters
            .iter()
            .filter(|(_, n)| *n > 0)
            .map(|(k, _)| *k)
            .collect();
        if kinds.len() <= 1 {
            return kinds.first().copied();
        }
        let def = self
            .objects
            .get(ctx.source)
            .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
            .map(|o| o.def)?;
        let options: Vec<Choice> = (0..kinds.len()).map(Choice::Mode).collect();
        let labels = kinds
            .iter()
            .map(|k| format!("remove a {}", crate::decision::counter_label(*k)))
            .collect();
        let i = self.choose_mid_labeled(
            ctx.controller,
            DecisionKind::ChooseOption { def },
            options,
            labels,
        );
        kinds.get(i).copied()
    }

    /// The permanents chosen for a `ChooseAct` that takes them off the
    /// battlefield, all at once.
    fn leave_together(
        &mut self,
        ctx: &mut EffectCtx,
        act: crate::card::ChooseAct,
        leaving: &[ObjId],
    ) {
        use crate::card::ChooseAct;
        // CR 610.3b: the source has already left: nothing is exiled.
        if matches!(act, ChooseAct::ExileUntil { .. }) && !self.not_left(ctx.source) {
            return;
        }
        if act == ChooseAct::Destroy {
            self.destroy_together(leaving.iter().copied(), true);
            return;
        }
        // The source alone too: its link is made once it has left
        // (`end_untils`).
        let itself = matches!(act, ChooseAct::ExileUntil { .. }) && leaving.contains(&ctx.source);
        let together = self.begin_together(if itself { 2 } else { leaving.len() });
        for &id in leaving {
            if on_battlefield(self, Target::Object(id)).is_none() {
                continue;
            }
            match act {
                ChooseAct::Sacrifice => self.sacrifice(id),
                ChooseAct::Bounce => {
                    ctx.created = Some(self.move_object(id, Zone::Hand, false));
                }
                ChooseAct::PermanentToTop => {
                    ctx.created = Some(self.move_object(id, Zone::Library, true));
                }
                ChooseAct::Exile => {
                    ctx.created = Some(self.move_object(id, Zone::Exile, true));
                }
                _ => {
                    let new = self.move_object(id, Zone::Exile, true);
                    ctx.created = Some(new);
                    if self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile) {
                        self.link_exile(ctx.source, new, true);
                    }
                }
            }
        }
        self.end_together(together);
    }

    /// `Effect::ChooseAct`: the controller chooses `n` candidates (up to
    /// `n` with `up_to`) and each is acted on; returns how many were.
    /// Without `up_to`, nothing happens unless all `n` can be chosen.
    #[allow(clippy::too_many_lines)] // one arm per act
    fn choose_act(
        &mut self,
        ctx: &mut EffectCtx,
        act: crate::card::ChooseAct,
        filter: &crate::card::ObjFilter,
        n: usize,
        up_to: bool,
    ) -> usize {
        use crate::card::ChooseAct;
        let mut cands = self.act_candidates(ctx, act, filter);
        // "Return a creature card exiled with this land ...": with none,
        // "it" is nothing, not an earlier object.
        if matches!(
            act,
            ChooseAct::ExiledWith
                | ChooseAct::ExiledWithRandom
                | ChooseAct::FromBatch
                | ChooseAct::FromGraveyard
                | ChooseAct::Host(_)
        ) {
            ctx.created = None;
        }
        // "put all Elf cards from among them into your hand": every
        // candidate, none chosen.
        let mut n = if n == u32::MAX as usize && !up_to {
            cands.len()
        } else {
            n
        };
        // Fewer than asked for: as many as there are (CR 609.3). What is a
        // cost in effect ("you may ...", "unless you ...", "if you can't")
        // is all or nothing, and its holder looks first (`can_do`). "Exile
        // this spell and four cards named ~" likewise.
        if n == 0
            || cands.is_empty() && !up_to
            || act == ChooseAct::ExileWithThisSpell && !up_to && cands.len() < n
        {
            // "Choose up to that many creatures ... Put a stun counter on
            // each of them." with none to choose (Suppression Ray, no
            // {E} paid): "them" is nothing, not an earlier group.
            if matches!(act, ChooseAct::Choose | ChooseAct::Host(_))
                && let Some(log) = self.this_way.as_mut()
            {
                log.group.clear();
                log.chosen.clear();
            }
            return 0;
        }
        // Tasigur: an opponent chooses from the controller's graveyard.
        let p = if act == ChooseAct::ReturnFromGraveyardOpponentChooses {
            self.opponent(ctx.controller)
        } else {
            ctx.controller
        };
        let mut done = 0;
        let mut picked: Vec<(PlayerId, ObjId)> = Vec::new();
        let mut returning: Vec<ObjId> = Vec::new();
        let mut putting: Vec<ObjId> = Vec::new();
        // Permanents that leave the battlefield: all chosen first, then they
        // leave at once (CR 603.10a).
        let mut leaving: SmallVec<[ObjId; 4]> = SmallVec::new();
        // "with total mana value 4 or less": what is left of the bound.
        let mut budget = match act {
            ChooseAct::GraveyardToBattlefield {
                total_mv: Some(t), ..
            } => Some(u32::from(t)),
            _ => None,
        };
        while done < n && !cands.is_empty() {
            if let Some(b) = budget {
                cands.retain(|id| self.mana_value(&self.objects[*id]) <= b);
                if cands.is_empty() {
                    break;
                }
            }
            let id = if matches!(
                act,
                ChooseAct::ReturnRandomFromGraveyard
                    | ChooseAct::RandomGraveyardToBattlefield
                    | ChooseAct::ExileRandomFromGraveyard
                    | ChooseAct::ExiledWithRandom
            ) {
                // "at random": from the game's random number generator.
                cands[rand::Rng::random_range(&mut self.rng, 0..cands.len())]
            } else if matches!(
                act,
                ChooseAct::ExileTopOfGraveyard | ChooseAct::TopGraveyardToBattlefield
            ) || (!up_to && cands.len() <= n - done)
            {
                cands[0]
            } else if matches!(
                act,
                ChooseAct::ExileToGraveyard | ChooseAct::ExileFaceUpToGraveyard
            ) {
                let Some(id) = self.pick_exiled(p, &cands, up_to) else {
                    break;
                };
                id
            } else {
                let mut options: Vec<Choice> = cands
                    .iter()
                    .map(|id| match self.objects[*id].zone {
                        Zone::Battlefield => Choice::Sacrifice(*id),
                        _ => Choice::Discard {
                            card: *id,
                            def: self.objects[*id].def,
                        },
                    })
                    .collect();
                if up_to {
                    options.push(Choice::Done);
                }
                let k = self.choose_mid(p, DecisionKind::ChooseCard, options.clone());
                match options[k] {
                    Choice::Sacrifice(id) | Choice::Discard { card: id, .. } => id,
                    _ => break,
                }
            };
            cands.retain(|c| *c != id);
            if let Some(b) = budget.as_mut() {
                *b = b.saturating_sub(self.mana_value(&self.objects[id]));
            }
            // "with different mana values": none sharing the one taken.
            if filter.status.different_mana_values {
                let mv = self.mana_value(&self.objects[id]);
                cands.retain(|c| self.mana_value(&self.objects[*c]) != mv);
            }
            // "with different names": none named like the one taken (a card
            // of several names shares any of them, CR 201.2a).
            if filter.status.different_names {
                let c = self.zone_characteristics(id, &self.objects[id]);
                cands.retain(|x| {
                    let o = &self.objects[*x];
                    !self
                        .pool
                        .shares_name(self.zone_characteristics(*x, o).name, c.name)
                });
            }
            match act {
                ChooseAct::FromBatch | ChooseAct::FromGraveyard => ctx.created = Some(id),
                ChooseAct::Choose
                | ChooseAct::Host(_)
                | ChooseAct::ExiledWith
                | ChooseAct::ExiledWithRandom => {
                    ctx.created = Some(id);
                    picked.push((self.objects[id].controller, id));
                    // "When the chosen creature leaves the battlefield"
                    // (Zenos yae Galvus): the source remembers it.
                    if act == ChooseAct::Choose
                        && let Some(src) = self.objects.get(ctx.source)
                        && src.zone == Zone::Battlefield
                        && self.pool.get(src.def).abilities.iter().any(|a| {
                            matches!(a, AbilityDef::Triggered(t)
                                if t.trigger == crate::card::TriggerSpec::ChosenLeaves)
                        })
                    {
                        self.chosen_links.push((ctx.source, id));
                    }
                }
                ChooseAct::Tap => {
                    self.tap_by(id, ctx.controller);
                    // "for each creature tapped this way" (Orphans of the
                    // Wheat, CR 608.2c).
                    self.note_tapped_for_cost(id);
                    // "If you do, put a +1/+1 counter on each of those
                    // Vampires." (Urge to Feed): the permanents tapped.
                    picked.push((self.objects[id].controller, id));
                }
                ChooseAct::Enlist => {
                    self.tap(id);
                    // "Whenever this creature enlists a creature" (CR
                    // 702.154c).
                    self.emit(Event::Acted {
                        player: ctx.controller,
                        obj: Some(ctx.source),
                        action: crate::card::KeywordAction::Enlists,
                        n: 1,
                    });
                    ctx.created = Some(id);
                }
                ChooseAct::Untap => self.untap(id),
                ChooseAct::RemoveCounter(k) => {
                    let kind = if k == CounterKind::Any {
                        self.choose_counter_kind(ctx, id)
                    } else {
                        Some(k)
                    };
                    if let Some(kind) = kind {
                        self.remove_counters(id, kind, 1);
                        // "for each lore counter removed this way".
                        ctx.x += 1;
                    }
                }
                ChooseAct::Transform => self.transform_by_effect(id),
                ChooseAct::Sacrifice
                | ChooseAct::Destroy
                | ChooseAct::Exile
                | ChooseAct::ExileUntil { .. }
                | ChooseAct::Bounce
                | ChooseAct::PermanentToTop => leaving.push(id),
                ChooseAct::UnattachFromYours => {
                    if let Some(from) = self.objects[id].attached_to.take() {
                        self.cbump();
                        self.emit(Event::Unattached { obj: id, from });
                        ctx.created = Some(from);
                    }
                }
                // "attach one of them to a Samurai you control": the host
                // chosen now, among the group (nothing with none), of
                // those it can legally be attached to (CR 608.2d, 701.3a;
                // Gilgamesh's ruling).
                ChooseAct::AttachThisWayTo(g) => {
                    let mut hosts = SmallVec::<[Target; 2]>::new();
                    self.group_into(ctx, g, &mut hosts);
                    let options: Vec<Choice> = hosts
                        .into_iter()
                        .filter(|t| {
                            matches!(t, Target::Object(host)
                                if *host != id && self.could_attach(id, *host))
                        })
                        .map(Choice::Target)
                        .collect();
                    if !options.is_empty() {
                        let k = if options.len() == 1 {
                            0
                        } else {
                            self.choose_mid(p, DecisionKind::ChooseCard, options.clone())
                        };
                        if let Choice::Target(Target::Object(host)) = options[k] {
                            self.attach(id, host);
                        }
                    }
                }
                ChooseAct::AttachToCreated => {
                    if let Some(host) = ctx.created
                        && self
                            .objects
                            .get(host)
                            .is_some_and(|o| o.zone == Zone::Battlefield)
                        && host != id
                    {
                        self.attach(id, host);
                    }
                }
                ChooseAct::Discard => self.discard_card(p, id),
                // CR 701.20a: revealed where it is, for "cards revealed
                // this way".
                ChooseAct::RevealFromHand => {
                    self.reveal_in_library(id);
                    ctx.revealed.push(id);
                }
                ChooseAct::HandToBottom => {
                    let new = self.move_object(id, Zone::Library, false);
                    // The player who put it there knows where it is.
                    if let Some(o) = self.objects.get_mut(new)
                        && o.zone == Zone::Library
                    {
                        o.revealed |= 1 << p.index().min(7);
                    }
                }
                ChooseAct::GraveyardToTop | ChooseAct::MilledToTop => {
                    ctx.created = Some(self.move_object(id, Zone::Library, true));
                }
                ChooseAct::GraveyardToBottom | ChooseAct::GraveyardShuffle => {
                    ctx.created = Some(self.move_object(id, Zone::Library, false));
                }
                ChooseAct::ExileToGraveyard | ChooseAct::ExileFaceUpToGraveyard => {
                    ctx.created = Some(self.move_object(id, Zone::Graveyard, false));
                }
                ChooseAct::ExileFromGraveyard
                | ChooseAct::ExileRandomFromGraveyard
                | ChooseAct::ExileFromAnyGraveyard
                | ChooseAct::ExileFromHand
                | ChooseAct::ExileTopOfGraveyard
                | ChooseAct::ExileWithThisSpell
                | ChooseAct::DiscardedToExile => {
                    ctx.created = Some(self.move_object(id, Zone::Exile, false));
                    // "You may exile a creature card from your graveyard. If
                    // you do, return target artifact or enchantment card
                    // from your graveyard to your hand." (Master Skald) with
                    // the target exiled: the card in exile isn't the card
                    // targeted (its ruling, CR 400.7).
                    for (t, l) in ctx.targets.iter().zip(ctx.legal.iter_mut()) {
                        *l = *l && *t != Target::Object(id);
                    }
                }
                ChooseAct::ExileToHand
                | ChooseAct::ReturnFromGraveyard
                | ChooseAct::ReturnFromGraveyardOpponentChooses
                | ChooseAct::ReturnRandomFromGraveyard
                | ChooseAct::MilledToHand => {
                    ctx.created = Some(self.move_object(id, Zone::Hand, false));
                }
                // CR 110.2a: "under your control".
                ChooseAct::DiscardedToBattlefield | ChooseAct::DiscardedItToBattlefield => {
                    ctx.created = Some(self.put_onto_battlefield_with(
                        id,
                        ctx.controller,
                        crate::engine::replace::Enter {
                            tapped: true,
                            ..crate::engine::replace::Enter::default()
                        },
                    ));
                }
                // All chosen first, then they enter (below).
                ChooseAct::GraveyardToBattlefield { .. } => returning.push(id),
                ChooseAct::MilledToBattlefield
                | ChooseAct::RandomGraveyardToBattlefield
                | ChooseAct::TopGraveyardToBattlefield
                | ChooseAct::AnyGraveyardToBattlefield
                | ChooseAct::AnyGraveyardToBattlefieldTapped
                | ChooseAct::HandToBattlefield { .. }
                | ChooseAct::ThisWayHandToBattlefield
                | ChooseAct::ThisWayToBattlefield { .. }
                | ChooseAct::ExiledThisWayToBattlefield
                | ChooseAct::OwnedExileToBattlefield => putting.push(id),
                // An illegal target by now: nothing to attach to (CR
                // 608.2b).
                ChooseAct::AttachToTarget(at) => {
                    let at = usize::from(at);
                    let legal = ctx.legal.get(at).copied().unwrap_or(true);
                    // "to target permanent or player" (Ardenn).
                    if let Some(Target::Player(host)) = ctx.targets.get(at).copied()
                        && legal
                        && !self.attach_to_player(id, host)
                    {
                        n -= 1;
                        continue;
                    }
                    if let Some(Target::Object(host)) = ctx.targets.get(at).copied()
                        && legal
                        && self
                            .objects
                            .get(host)
                            .is_some_and(|o| o.zone == Zone::Battlefield)
                    {
                        let before = self.objects[id].attached_to;
                        self.attach(id, host);
                        // CR 701.3b: one that can't be attached to it, or
                        // already is, stays as it was: one fewer to attach.
                        if before == Some(host) || self.objects[id].attached_to != Some(host) {
                            n -= 1;
                            continue;
                        }
                        // "You may attach an Equipment you control to that
                        // creature. If you do, unattach it at the beginning
                        // of the next end step." (Unexpected Request).
                        ctx.created = Some(id);
                    }
                }
            }
            done += 1;
        }
        self.leave_together(ctx, act, &leaving);
        if !putting.is_empty() {
            picked = self.put_together(ctx, act, p, &putting);
        }
        if let ChooseAct::GraveyardToBattlefield {
            tapped, counter, ..
        } = act
        {
            let enter = crate::engine::replace::Enter {
                tapped,
                counters: counter.map(|k| (k, 1)),
                ..crate::engine::replace::Enter::default()
            };
            self.return_together(ctx, &returning, enter);
        }
        if matches!(
            act,
            ChooseAct::HandToBattlefield { .. }
                | ChooseAct::ThisWayToBattlefield { .. }
                | ChooseAct::ExiledThisWayToBattlefield
                | ChooseAct::ThisWayHandToBattlefield
                | ChooseAct::MilledToBattlefield
                | ChooseAct::Choose
                | ChooseAct::Host(_)
                | ChooseAct::Tap
        ) && let Some(log) = self.this_way.as_mut()
        {
            log.group = picked.iter().map(|(_, id)| *id).collect();
        }
        // "Choose up to one creature. Destroy the rest." (Duneblast).
        if matches!(
            act,
            ChooseAct::Choose
                | ChooseAct::Host(_)
                | ChooseAct::ExiledWith
                | ChooseAct::ExiledWithRandom
        ) && let Some(log) = self.this_way.as_mut()
        {
            log.chosen = picked;
            log.unchosen = cands;
        }
        // "You shuffle up to four cards from your graveyard into your
        // library." (CR 701.24a: shuffled even if none was chosen).
        if act == ChooseAct::GraveyardShuffle {
            self.shuffle_library(p);
        }
        // "exile this spell and four cards named ~ from your graveyard":
        // the spell too, from the stack.
        if act == ChooseAct::ExileWithThisSpell
            && done == n
            && self
                .objects
                .get(ctx.source)
                .is_some_and(|o| o.zone == Zone::Stack)
        {
            self.exile_from_stack(ctx.source);
        }
        done
    }

    /// Put the cards chosen for a `ChooseAct` onto the battlefield at once,
    /// all chosen before the first enters: none can be revealed or
    /// discarded for another entering with it (CR 614.13c, 702.38a). The
    /// permanents put, each with its controller ("They gain haste").
    fn put_together(
        &mut self,
        ctx: &mut EffectCtx,
        act: crate::card::ChooseAct,
        p: PlayerId,
        cards: &[ObjId],
    ) -> Vec<(PlayerId, ObjId)> {
        use crate::card::ChooseAct;
        let (tapped, counter, many) = match act {
            ChooseAct::HandToBattlefield {
                tapped,
                counter,
                counters,
                ..
            } => (tapped, counter, u32::from(counters.max(1))),
            ChooseAct::AnyGraveyardToBattlefieldTapped => (true, None, 1),
            _ => (false, None, 1),
        };
        let enter = crate::engine::replace::Enter {
            tapped,
            counters: counter.map(|k| (k, many)),
            ..crate::engine::replace::Enter::default()
        };
        let mut put = Vec::with_capacity(cards.len());
        self.entering.extend(cards);
        for &id in cards {
            // "under your control": a card from another graveyard. A milled
            // card is put by the controller, so under their control (CR
            // 110.2a; Gyruda's from any player's mill).
            let controller = match act {
                ChooseAct::ThisWayToBattlefield { .. }
                | ChooseAct::MilledToBattlefield
                | ChooseAct::ExiledThisWayToBattlefield
                | ChooseAct::OwnedExileToBattlefield
                | ChooseAct::AnyGraveyardToBattlefield
                | ChooseAct::AnyGraveyardToBattlefieldTapped => p,
                _ => match self.objects.get(id) {
                    Some(o) => o.owner,
                    None => continue,
                },
            };
            let new = self.put_onto_battlefield_with(id, controller, enter);
            ctx.created = Some(new);
            put.push((controller, new));
        }
        put
    }

    /// Return the chosen graveyard cards to the battlefield at once, under
    /// their owners' control. CR 303.4f: what an Aura among them enchants
    /// is chosen before any of them enters, so not one of the others; with
    /// nothing it could enchant, it stays in the graveyard.
    fn return_together(
        &mut self,
        ctx: &mut EffectCtx,
        cards: &[ObjId],
        enter: crate::engine::replace::Enter,
    ) {
        let mut puts: Vec<(ObjId, PlayerId, Option<Target>)> = Vec::with_capacity(cards.len());
        for &id in cards {
            let owner = self.objects[id].owner;
            if let Ok(host) = self.aura_host_among(id, owner, false) {
                puts.push((id, owner, host));
            }
        }
        self.entering.extend(puts.iter().map(|(id, ..)| *id));
        for (id, owner, host) in puts {
            self.aura_hosted = true;
            let new = self.put_onto_battlefield_with(id, owner, enter);
            self.enchant_as_entered(new, host);
            ctx.created = Some(new);
        }
    }

    /// Whether a delayed triggered ability about several objects is one
    /// ability about them all: it triggers at the beginning of a step, and
    /// all it does is move them, or grant them keywords once it has ("return
    /// those cards to the battlefield ... and those creatures gain haste
    /// until end of turn", Legion's Initiative).
    fn about_a_group(&self, ability: AbilityId) -> bool {
        use crate::card::TriggerSpec;
        let AbilityDef::Triggered(t) = self.pool.ability(ability) else {
            return false;
        };
        let step = match &t.trigger {
            TriggerSpec::BeginningOfStep { .. } => true,
            TriggerSpec::OnNextTurn(inner) | TriggerSpec::Next(inner) => {
                matches!(**inner, TriggerSpec::BeginningOfStep { .. })
            }
            _ => false,
        };
        step && t.condition.is_none()
            && !t.effects.is_empty()
            && t.effects.iter().all(|e| match e {
                Effect::Exile { what }
                | Effect::Sacrifice { what }
                | Effect::ReturnToHand { what }
                | Effect::Grant { to: what, .. }
                | Effect::ReturnToBattlefield {
                    what,
                    attached: None,
                    ..
                } => matches!(what, Recipient::TriggeringObject | Recipient::SameObject),
                _ => false,
            })
    }
}
