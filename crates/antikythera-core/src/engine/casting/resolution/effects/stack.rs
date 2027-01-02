//! Effects on spells and abilities on the stack as they resolve: countering
//! (CR 701.6), changing targets (CR 115.7), and what a spell is given.

use super::on_battlefield;
use crate::card::{AbilityDef, CounterKind, CounteredTo, Keyword, KeywordSet, Num, Recipient};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::mana::ManaCost;
use crate::state::{GameState, ObjKind, Target, Zone};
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
                // Exiled instead (Guile): not countered this way.
                if self.counter_spell(id, dest, ctx.controller) {
                    if let Some(log) = self.this_way.as_mut() {
                        log.uncountered.push(id);
                    }
                    continue;
                }
                // "for each spell and ability countered this way"
                // (Glen Elendra's Answer): it left the stack.
                let gone = self.objects.get(id).is_none_or(|o| o.zone != Zone::Stack);
                if let Some(log) = self.this_way.as_mut() {
                    if gone {
                        log.countered += 1;
                        log.countered_sources.extend(source);
                    } else {
                        log.uncountered.push(id);
                    }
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
        ctx: &EffectCtx,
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
        ctx: &EffectCtx,
        what: Recipient,
        a: bool,
    ) {
        for t in self.recipients(ctx, what) {
            if let Target::Object(id) = t {
                self.change_target_to(id, ctx.controller, Target::Object(ctx.source), !a);
            }
        }
    }

    /// `Effect::ChangeTargetTo`.
    pub(in crate::engine::casting) fn change_target_to_effect(
        &mut self,
        ctx: &EffectCtx,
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
                    self.change_target_to(id, ctx.controller, Target::Object(new), true);
                }
            }
        }
    }

    /// `Effect::NewTargets`.
    pub(in crate::engine::casting) fn new_targets_effect(
        &mut self,
        ctx: &EffectCtx,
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
        (x, counted): (Num, bool),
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
            let mut req = mana.requirements(x);
            req.has_x &= !counted;
            // "unless its controller discards a card": that many
            // cards in hand (their hand: any, CR 701.9).
            let can_pay = match discard {
                0 => self.can_pay(ctl, &req),
                u8::MAX => self.player(ctl).hand.is_empty() || !self.discard_barred(ctl),
                n => self.can_discard(ctl, usize::from(n)),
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
        ctx: &EffectCtx,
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
    pub(in crate::engine::casting) fn spell_uncounterable_effect(&mut self, ctx: &EffectCtx) {
        if let Some(id) = ctx.trigger_obj
            && self.objects.get(id).is_some_and(|o| o.zone == Zone::Stack)
        {
            self.uncounterable_spells.push(id);
        }
    }

    /// `Effect::TargetUncounterable`.
    pub(in crate::engine::casting) fn target_uncounterable_effect(
        &mut self,
        ctx: &EffectCtx,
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
        ctx: &EffectCtx,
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
        ctx: &EffectCtx,
        what: Recipient,
        n: u32,
    ) {
        for t in self.recipients(ctx, what) {
            if let Target::Object(id) = t
                && self.objects.get(id).is_some_and(|o| o.zone == Zone::Stack)
            {
                let at = self.tick();
                self.spell_bloodthirst.push((id, n, at));
            }
        }
    }

    /// `Effect::SpellEntersWith`.
    pub(in crate::engine::casting) fn spell_enters_with_effect(
        &mut self,
        ctx: &EffectCtx,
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
                        self.spell_counters.push((id, n, false));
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

/// What only this family calls.
impl GameState {
    /// Whether a static ability makes the spell `id` uncounterable ("Spells
    /// you control can't be countered"; a `SpellGrant`).
    #[cold]
    #[inline(never)]
    fn uncounterable_granted(&self, id: ObjId) -> bool {
        let Some(o) = self.objects.get(id) else {
            return false;
        };
        let (p, def) = (o.controller, self.pool.get(o.def));
        self.cost_changers().into_iter().any(|src| {
            self.own_abilities(src).iter().any(|a| {
                matches!(self.pool.ability(*a), AbilityDef::CostChange(cc)
                    if cc.grant.as_ref().is_some_and(|g| g.uncounterable)
                        && self.cost_change_applies(cc, p, def, id, src))
            })
        })
    }

    /// CR 701.5: a countered spell goes to its owner's graveyard, or where
    /// the effect says ("exile it instead", "put it on top of its owner's
    /// library instead"); flashback's exile still wins (CR 702.34a).
    /// Whether `controller` has "Spells you control can't be countered by
    /// blue or black spells this turn" (`PlayerRuleKind::
    /// SpellsUncounterableBy`) and the spell resolving now, the one
    /// countering, is of one of those colors.
    fn countered_by_banned_colors(&self, controller: PlayerId) -> bool {
        self.player_rules.iter().any(|r| {
            let crate::card::PlayerRuleKind::SpellsUncounterableBy(colors) = r.kind else {
                return false;
            };
            r.player == controller
                && self
                    .stack
                    .last()
                    .and_then(|s| self.objects.get(*s).map(|o| (*s, o)))
                    .is_some_and(|(s, o)| {
                        o.kind != ObjKind::Ability
                            && self
                                .characteristics(s)
                                .is_some_and(|c| c.colors.intersects(colors))
                    })
        })
    }

    /// "They resolve even if that ability is countered." (Rings of
    /// Brighthearth, CR 707.10): a trigger that copies a countered ability
    /// reads it as it last existed on the stack (`copy_spell_object_with`).
    /// Likewise a countered copy of a spell, for its name (Test of Talents,
    /// CR 608.2h), and one that has resolved, for its controller (Crag
    /// Saurian).
    pub(in crate::engine::casting) fn remember_countered(&mut self, id: ObjId) {
        if let Some(mut characteristics) = self.characteristics(id) {
            characteristics.keywords = characteristics
                .keywords
                .union(self.stack_spell_keywords(id));
            let object = self.objects[id].clone();
            let x = self.x_of(id);
            let spliced = self.splices.iter().find(|s| s.spell == id);
            let spliced = spliced.map(|s| Box::new(s.clone()));
            self.lki.insert(
                id,
                crate::state::LastKnown {
                    object,
                    characteristics,
                    moved_to: None,
                    attacking: false,
                    blocking: false,
                    attached: Vec::new(),
                    host_left: false,
                    mutations: 0,
                    x,
                    spliced,
                    division: None,
                },
            );
        }
    }

    /// The countered ability or copy of a spell `id` ceases to exist (CR
    /// 701.5a, 704.5e), remembered as it last was, its X too (CR 707.10,
    /// 107.3). The key is never reused (versioned), and countering one with
    /// X is rare, so that entry is left in place.
    fn remove_countered(&mut self, id: ObjId) {
        self.remember_countered(id);
        let x = self.x_chosen(id);
        self.remove_from_game(id);
        if let Some(x) = x {
            self.x_values.push((id, x));
        }
    }

    /// The countered artifact or creature spell `id` is put onto the
    /// battlefield under `p`'s control (Desertion); false for any other. It
    /// enters as a card, not as the spell: what was paid and chosen for the
    /// spell is gone (CR 107.3m). Nor does the permanent come from the spell
    /// resolving, so one cast face down enters face up (CR 110.5b; 708.4 is
    /// about the permanent the spell becomes), and one cast prototyped is
    /// the whole card (CR 400.7, 718.4).
    fn countered_card_enters(&mut self, id: ObjId, p: PlayerId) -> bool {
        if !self
            .characteristics(id)
            .is_some_and(|c| c.is_creature() || c.types.contains(crate::card::CardType::Artifact))
        {
            return false;
        }
        let (def, card) = (self.objects[id].def, self.objects[id].card);
        let whole = self.pool.is_face_down(def) || self.pool.get(card).prototype_face == Some(def);
        // CR 110.4a: only a permanent card can be put there.
        if whole && !self.pool.get(card).types.is_permanent_type() {
            return false;
        }
        let o = &mut self.objects[id];
        if whole {
            o.def = card;
        }
        o.cast = crate::state::CastInfo::default();
        o.chosen = crate::state::Chosen::None;
        self.x_values.retain(|(spell, _)| *spell != id);
        self.put_onto_battlefield(id, p);
        true
    }

    /// "If a creature spell you cast this turn was countered by a spell
    /// or ability an opponent controlled" (Summoning Trap): countered
    /// by the resolving spell or ability of a player other than `caster`,
    /// whoever controls the spell now.
    fn note_creature_spell_countered(&mut self, id: ObjId, caster: PlayerId) {
        if self.this_way.is_some()
            && !self.objects[id].cast.copy()
            && self
                .stack
                .last()
                .and_then(|s| self.objects.get(*s))
                .is_some_and(|s| s.controller != caster)
            && self.characteristics(id).is_some_and(|c| c.is_creature())
        {
            self.log_event(
                crate::card::TurnEvent::CreatureSpellCounteredByOpponent,
                caster,
                1,
            );
        }
    }

    /// "If a spell or ability you control would counter a spell, instead
    /// exile that spell and you may play that card without paying its mana
    /// cost." (Guile, the static `guile` of `p`): played as this resolution
    /// ends, or not at all (its rulings). A copy of a spell ceases to exist.
    #[cold]
    fn exile_instead_of_countering(&mut self, id: ObjId, guile: ObjId, p: PlayerId) {
        if self.objects[id].cast.copy() {
            self.remove_countered(id);
            return;
        }
        let card = self.move_object(id, Zone::Exile, true);
        if !self.is_in(card, Zone::Exile) {
            return;
        }
        let mut ctx = EffectCtx {
            created: Some(card),
            ..EffectCtx::new(guile, p)
        };
        self.cast_free_effect(
            &mut ctx,
            &crate::card::Effect::CastFree {
                what: Some(Recipient::CreatedObject),
                filter: None,
                max_mv: None,
                exile: false,
                play: true,
                more: crate::card::CastFreeMore::default(),
            },
        );
    }

    /// Counter `id` for an effect `chooser` controls. Whether it was exiled
    /// instead (Guile), so never countered.
    #[allow(clippy::too_many_lines)] // one arm per place it goes
    pub(super) fn counter_spell(
        &mut self,
        id: ObjId,
        dest: crate::card::CounteredTo,
        chooser: PlayerId,
    ) -> bool {
        use crate::card::CounteredTo;
        let Some(o) = self.objects.get(id) else {
            return false;
        };
        if o.zone != Zone::Stack {
            return false;
        }
        // "Spells and abilities can't be countered." (Spider-Punk).
        if self.rule_in_force(crate::card::RuleKind::NothingCountered) {
            return false;
        }
        // CR 701.5a: a countered ability is removed from the stack.
        if o.kind == ObjKind::Ability {
            let def = o.def;
            self.emit(Event::Countered { spell: id, def });
            self.remove_countered(id);
            return false;
        }
        let def = o.def;
        let controller = o.controller;
        // "This spell can't be countered.", "Spells you control can't be
        // countered.", "If X is 5 or more, this spell can't be countered"
        // (judged now, CR 101.2).
        if self.pool.get(def).uncounterable
            || self.pool.get(def).uncounterable_if.is_some_and(|(i, _)| {
                let c = self.pool.condition(i).clone();
                self.condition_for(&c, controller, id, None)
            })
            || (self.cost_change_sources > 0 && self.uncounterable_granted(id))
            || (!self.uncounterable_spells.is_empty() && self.uncounterable_spells.contains(&id))
            // "Spells you control can't be countered this turn." (Veil of
            // Summer).
            || (!self.player_rules.is_empty()
                && (self.player_rule(controller, crate::card::PlayerRuleKind::SpellsUncounterable)
                    // "Creature spells you cast this turn can't be
                    // countered." (Domri, Anarch of Bolas).
                    || self.player_rule(
                        controller,
                        crate::card::PlayerRuleKind::CreatureSpellsUncounterable,
                    ) && self
                        .characteristics(id)
                        .is_some_and(|c| c.types.contains(crate::card::CardType::Creature))
                    // "Spells you control can't be countered by blue or
                    // black spells this turn" (Autumn's Veil): the
                    // resolving spell's colors.
                    || self.countered_by_banned_colors(controller)))
        {
            return false;
        }
        if self.pool.one_off_statics
            && let Some(guile) = self.countering_exiles(chooser)
        {
            self.exile_instead_of_countering(id, guile, chooser);
            return true;
        }
        let flashback = self.flashback_exiles(id, o);
        // "Whenever a spell you've cast is countered": gaining control of a
        // spell isn't casting it.
        let caster = self.cast_by(id).unwrap_or(controller);
        self.note_creature_spell_countered(id, caster);
        self.emit(Event::Countered { spell: id, def });
        if !self.objects[id].cast.copy() {
            self.note_act(caster, Some(id), crate::card::KeywordAction::SpellCountered);
        }
        // CR 704.5e: a copy ceases to exist; "then search ... for all cards
        // with the same name as that spell" (Test of Talents) uses it as it
        // last existed (CR 608.2h).
        if self.objects[id].cast.copy() {
            self.remove_countered(id);
            return false;
        }
        match dest {
            CounteredTo::Exile if !flashback => {
                self.move_object(id, Zone::Exile, true);
            }
            CounteredTo::ExilePermanent
                if !flashback && self.pool.get(def).types.is_permanent_type() =>
            {
                self.move_object(id, Zone::Exile, true);
            }
            CounteredTo::BattlefieldIfArtifactOrCreature
                if !flashback && self.countered_card_enters(id, chooser) => {}
            CounteredTo::LibraryBottom if !flashback => {
                self.move_object(id, Zone::Library, false);
            }
            CounteredTo::LibraryTop if !flashback => {
                self.move_object(id, Zone::Library, true);
            }
            // Exiled by this effect rather than by flashback or aftermath,
            // so with its counters (Delay's ruling).
            CounteredTo::Suspended(n) => {
                let new = self.move_object(id, Zone::Exile, true);
                self.make_suspended(new, n);
            }
            CounteredTo::Hand if !flashback => {
                self.move_object(id, Zone::Hand, true);
            }
            CounteredTo::LibraryTopOrBottom if !flashback => {
                let top = self.choose_mid(
                    chooser,
                    crate::decision::DecisionKind::TopOrBottom { def },
                    vec![
                        crate::decision::Choice::Accept,
                        crate::decision::Choice::Decline,
                    ],
                ) == 0;
                self.move_object(id, Zone::Library, top);
            }
            _ => self.leave_stack(id),
        }
        false
    }

    /// CR 115.7a: `chooser` changes the single target of `obj` on the
    /// stack to another target legal for it (judged for its controller and
    /// source); with none, the target is unchanged. It becomes the target
    /// anew (CR 115.7, "becomes the target" triggers). A spell with one
    /// object as each of several targets has them all changed to the same
    /// new one, legal for each (Torchling's ruling).
    #[cold]
    #[inline(never)]
    fn change_target(&mut self, obj: ObjId, chooser: PlayerId) {
        let Some(o) = self.objects.get(obj).filter(|o| o.zone == Zone::Stack) else {
            return;
        };
        let (controller, kind) = (o.controller, o.kind);
        let source = match (kind, o.ability) {
            (ObjKind::Ability, Some(sa)) => sa.source,
            _ => obj,
        };
        let specs = self.new_targets_of(obj);
        let Some(i) = o.targets.iter().position(|t| !t.is_none()) else {
            return;
        };
        let Some(spec) = crate::card::spec_for(&specs, i) else {
            return;
        };
        let current = o.targets[i];
        let others: Vec<usize> = (i + 1..o.targets.len())
            .filter(|j| !o.targets[*j].is_none())
            .collect();
        let options: Vec<Choice> = self
            .legal_targets(controller, spec, Some(source))
            .into_iter()
            .filter(|t| *t != current && *t != Target::Object(obj))
            .filter(|t| {
                others.iter().all(|j| {
                    crate::card::spec_for(&specs, *j).is_some_and(|spec| {
                        self.legal_targets(controller, spec, Some(source))
                            .contains(t)
                    })
                })
            })
            .map(Choice::Target)
            .collect();
        if options.is_empty() {
            return;
        }
        let k = if options.len() == 1 {
            0
        } else {
            self.choose_mid(
                chooser,
                DecisionKind::CopyTarget {
                    spell: obj,
                    index: i,
                },
                options.clone(),
            )
        };
        if let Some(Choice::Target(t)) = options.get(k) {
            for j in std::iter::once(i).chain(others) {
                self.objects[obj].targets[j] = *t;
            }
            self.cbump();
            self.emit_targeted_objects(obj);
        }
    }

    /// "Change a target of target spell or ability to this creature."
    /// (Spellskite, CR 115.7b): one of `obj`'s targets for which `new` is
    /// a legal target (judged for its controller and source) becomes
    /// `new`; `chooser` picks which when several could. A target already
    /// `new` is left alone (the ruling: nothing changes), and with no such
    /// target nothing does. With `all`, "change the target of" (Muck
    /// Drubb, CR 115.7a): every target, of a spell that has one object as
    /// each of several, or none if `new` couldn't be one of them.
    #[cold]
    #[inline(never)]
    fn change_target_to(&mut self, obj: ObjId, chooser: PlayerId, new: Target, all: bool) {
        let Some(o) = self.objects.get(obj).filter(|o| o.zone == Zone::Stack) else {
            return;
        };
        if new == Target::Object(obj) {
            return;
        }
        if let Target::Object(id) = new
            && self
                .objects
                .get(id)
                .is_none_or(|n| n.zone != Zone::Battlefield)
        {
            return;
        }
        // The others are judged with it (Spellskite's and Mizzium Meddler's
        // rulings, CR 115.7e).
        let targets = o.targets.clone();
        let Some(change) = self.retarget(obj, all) else {
            return;
        };
        let changed = |i: usize| {
            let mut trial = targets.to_vec();
            for (j, target) in trial.iter_mut().enumerate() {
                if j == i || (all && !target.is_none()) {
                    *target = new;
                }
            }
            trial
        };
        let slots: Vec<usize> = (0..targets.len())
            .filter(|i| !targets[*i].is_none() && targets[*i] != new)
            .filter(|i| change.allows(*i, new) && self.new_targets_ok(&change, &changed(*i)))
            .collect();
        if all {
            if slots.len() == o.targets.iter().filter(|t| !t.is_none()).count() && !slots.is_empty()
            {
                for i in slots {
                    self.objects[obj].targets[i] = new;
                }
                self.cbump();
                self.emit_targeted_objects(obj);
            }
            return;
        }
        let i = match slots.as_slice() {
            [] => return,
            [i] => *i,
            _ => {
                let options: Vec<Choice> = slots
                    .iter()
                    .map(|i| Choice::Target(self.objects[obj].targets[*i]))
                    .collect();
                let k = self.choose_mid(
                    chooser,
                    DecisionKind::CopyTarget {
                        spell: obj,
                        index: slots[0],
                    },
                    options,
                );
                slots.get(k).copied().unwrap_or(slots[0])
            }
        };
        self.objects[obj].targets[i] = new;
        self.cbump();
        self.emit_targeted_objects(obj);
    }
}
