//! Procedures of single Modern-legal cards: study counters, damage of a
//! chosen amount, a creature that attacked chosen at random.

use super::{CounterKind, EffectCtx, Event, ObjId, PlayerId, Procedure, Target, Zone};
use crate::card::{AbilityDef, Modification};
use crate::state::GameState;
use smallvec::SmallVec;

impl GameState {
    /// The procedures of this module: `it` is the object `who` names.
    #[cold]
    #[allow(clippy::too_many_lines)] // one arm per procedure
    pub(super) fn last_procedure(
        &mut self,
        ctx: &mut EffectCtx,
        what: Procedure,
        it: Option<ObjId>,
    ) {
        use Procedure as P;
        let me = ctx.controller;
        match what {
            P::ChargeSpell => {
                // Counters on a spell: what doubles or forbids counters
                // speaks of permanents.
                if self.is_in(ctx.source, Zone::Stack) {
                    self.objects[ctx.source].add_counters(CounterKind::Charge, 2);
                    self.cbump();
                    self.choose_new_targets(ctx.source, me, false);
                }
            }
            P::NoteTrained => {
                if ctx.did && self.is_in(ctx.source, Zone::Battlefield) {
                    self.emit(Event::Acted {
                        player: me,
                        obj: Some(ctx.source),
                        action: crate::card::KeywordAction::Trains,
                        n: 0,
                    });
                }
            }
            P::ExiledOntoBattlefield => {
                let cards = self
                    .exiled_with(ctx.source)
                    .map(|c| (c, self.objects[c].owner))
                    .collect();
                self.enter_all(cards, false);
            }
            P::BothDrawHalf => {
                let half = usize::try_from(ctx.trigger_amount / 2).unwrap_or(0);
                for p in self.in_turn_order() {
                    if p == me || ctx.trigger_player == Some(p) {
                        self.draw_cards_by(p, half);
                    }
                }
            }
            P::ChosenDamageToBoth => {
                let most = self.highest_number();
                let n = u32::try_from(self.pick_number(me, ctx, 0, most)).unwrap_or(0);
                if let Some(log) = self.this_way.as_mut() {
                    log.unpreventable = true;
                }
                self.deal_damage(ctx.source, Target::Player(me), n, false);
                if let Some(id) = it {
                    self.deal_damage(ctx.source, Target::Object(id), n, false);
                }
            }
            P::DamageNotKeen => {
                let dull = self.permanents_that(|c| c.is_creature() && !c.is_keen());
                for id in dull {
                    self.deal_damage(ctx.source, Target::Object(id), 1, false);
                }
            }
            // One put onto the battlefield attacking didn't attack; one
            // since removed from combat did (the card's rulings).
            P::DestroyRandomAttacker => {
                let there: Vec<ObjId> = self
                    .creatures()
                    .into_iter()
                    .filter(|id| self.attackers_this_turn.contains(id))
                    .collect();
                if let Some(id) = self.pick_random(&there) {
                    self.destroy(id);
                }
            }
            P::OpponentsExileOne => self.opponents_exile_one(me),
            P::GainsActivatedOf => {
                if let (Some(id), Some(of)) = (self.source_permanent(ctx), it) {
                    let gained = self.activated_abilities_of(of);
                    // "Unattach Leonin Bola": the Bola it has it from (CR
                    // 201.5a).
                    for a in &gained {
                        if self.pool.ability_names_granter(*a) {
                            for granter in self.granters_of(of, *a, None) {
                                self.lent_granters.push(crate::state::LentGranter {
                                    by: id,
                                    ability: *a,
                                    granter,
                                });
                            }
                        }
                    }
                    let parts: SmallVec<[Modification; 2]> =
                        gained.into_iter().map(Modification::AddAbility).collect();
                    if !parts.is_empty() {
                        self.effect_until_end_of_turn(ctx, id, parts);
                    }
                }
            }
            P::StudyTop => {
                for new in self.exile_top(me, 1) {
                    if self.card_chars(new).is_land() {
                        self.move_object(new, Zone::Hand, false);
                    } else {
                        self.study(new);
                    }
                }
            }
            P::CountersPerStudied => {
                let mut values: Vec<u32> = self
                    .studied(me)
                    .into_iter()
                    .filter(|c| !self.card_chars(*c).is_land())
                    .map(|c| self.mana_value(&self.objects[c]))
                    .collect();
                values.sort_unstable();
                values.dedup();
                let n = u32::try_from(values.len()).unwrap_or(0);
                let tokens: Vec<ObjId> = ctx.created_tokens.iter().copied().collect();
                for t in self.still_in(&tokens, Zone::Battlefield) {
                    self.add_counters(t, CounterKind::PlusOnePlusOne, n);
                }
            }
            P::StudyTopX => {
                let n = usize::try_from(ctx.x).unwrap_or(0);
                for new in self.exile_top(me, n) {
                    self.study(new);
                }
                let cards = self.studied(me);
                if let Some(c) = self.pick_or_stop(me, &cards, super::Choice::Decline) {
                    self.move_object(c, Zone::Hand, false);
                }
            }
            _ => unreachable!("not one of these: {what:?}"),
        }
    }

    /// Exile the top `n` cards of `p`'s library face up: those now in
    /// exile.
    fn exile_top(&mut self, p: PlayerId, n: usize) -> Vec<ObjId> {
        let mut out = Vec::new();
        for c in self.top_of(p, n) {
            let new = self.move_object(c, Zone::Exile, false);
            if self.is_in(new, Zone::Exile) {
                out.push(new);
            }
        }
        out
    }

    /// Put a study counter on the exiled card `id`.
    fn study(&mut self, id: ObjId) {
        if let Some(o) = self.objects.get_mut(id) {
            o.add_counters(CounterKind::Study, 1);
        }
        self.bump();
    }

    /// The cards `p` owns in exile with study counters on them, whatever
    /// exiled them (Kianne's ruling).
    fn studied(&self, p: PlayerId) -> Vec<ObjId> {
        self.player(p)
            .exile
            .iter()
            .copied()
            .filter(|c| self.objects[*c].counters(CounterKind::Study) > 0)
            .collect()
    }

    /// Nicol Bolas, Dragon-God: each opponent chooses in turn order, then
    /// everything chosen is exiled at once (the card's ruling).
    fn opponents_exile_one(&mut self, me: PlayerId) {
        let mut chosen = Vec::new();
        for p in self.in_turn_order() {
            if p == me {
                continue;
            }
            let mut cands: Vec<ObjId> = self.player(p).hand.clone();
            cands.extend(self.permanents_of(p));
            chosen.extend(self.pick_from(p, &cands));
        }
        self.move_all(chosen, Zone::Exile);
    }

    /// The activated abilities the permanent `id` has now, granted ones
    /// and basic land types' mana abilities (CR 305.6) with them.
    fn activated_abilities_of(&self, id: ObjId) -> Vec<crate::card::AbilityId> {
        let Some(c) = self.characteristics_or_lki(id) else {
            return Vec::new();
        };
        let mut out: Vec<_> = c
            .land_mana()
            .map(|color| self.pool.basic_mana(color))
            .collect();
        out.extend(c.abilities.iter().copied().filter(|a| {
            matches!(
                self.pool.ability(*a),
                AbilityDef::Activated(_)
                    | AbilityDef::TapForMana(_)
                    | AbilityDef::SacForMana(_)
                    | AbilityDef::RestrictedMana { .. }
            )
        }));
        out
    }
}
