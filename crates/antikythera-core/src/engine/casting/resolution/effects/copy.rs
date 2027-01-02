//! Copies as an effect resolves (CR 707): copying spells, casting copies of
//! cards, and a permanent becoming a copy.

use super::on_battlefield;
use crate::card::{CopyUntil, Recipient};
use crate::engine::casting::EffectCtx;
use crate::event::Event;
use crate::ids::ObjId;
use crate::state::{AltCast, GameState, ObjKind, Target, Zone};
use smallvec::SmallVec;

/// The amount of a gravestorm trigger, whose count is taken only as it
/// resolves.
pub(in crate::engine) const GRAVESTORM: u32 = u32::MAX;

/// The amount of the storm trigger of a spell with none cast before it: it
/// triggers all the same, and makes no copy (CR 702.40a).
pub(in crate::engine) const NO_COPIES: u32 = u32::MAX - 1;

impl GameState {
    /// `Effect::BecomeCopy`.
    #[allow(clippy::too_many_lines)]
    pub(in crate::engine::casting) fn become_copy_effect(
        &mut self,
        ctx: &EffectCtx,
        of: Recipient,
        except: bool,
        who: Option<Recipient>,
        until: CopyUntil,
    ) {
        use crate::card::CopyUntil;
        // The exceptions are the source card's (`except` block).
        let x = if except { self.except_card(ctx) } else { None };
        let copiers: SmallVec<[ObjId; 4]> = match who {
            None => self.source_permanent(ctx).into_iter().collect(),
            Some(w) => self
                .recipients(ctx, w)
                .into_iter()
                .filter_map(|t| on_battlefield(self, t))
                .collect(),
        };
        // What is copied: a permanent, or a card in a graveyard or
        // exile ("a creature card exiled with it").
        // "becomes a copy of this creature" once the source has left
        // the battlefield: its copiable values as it last existed
        // there (CR 608.2h), not the card's (a creature that was
        // itself a copy of Permeating Mass).
        if of == crate::card::Recipient::Source
            && !self
                .objects
                .get(ctx.source)
                .is_some_and(|o| o.zone == Zone::Battlefield)
            && let Some(l) = self
                .lki
                .get(&ctx.source)
                .filter(|l| l.object.zone == Zone::Battlefield)
            && until == CopyUntil::Permanent
        {
            let (def, was, sized) = (l.object.def, l.object.except, l.object.sized);
            let ex = self.except_over(x, was);
            for id in copiers {
                let def = self.undesignated_def(def, Some(id));
                self.mark_copy(id);
                self.set_copy_def(id, def, ex, sized);
                self.mark_back_copy(id);
                self.renew_abilities(id);
                self.emit(Event::BecameCopy { obj: id, of: def });
            }
            return;
        }
        let of_targets = self.recipients(ctx, of);
        // "Exile target creature. Shards you control become copies of it"
        // (Niko, Light of Hope), "whenever a creature dies, ... becomes a
        // copy of that creature" (Cemetery Puca): the permanent, not the
        // card it became.
        let gone = self.left_permanent(ctx, of).map(Target::Object);
        let of_obj = of_targets
            .iter()
            .filter(|_| gone.is_none())
            .find_map(|t| on_battlefield(self, *t).or_else(|| self.copiable_card(*t)));
        // "Return target creature to its owner's hand. You may have
        // Shapeshifters you control become copies of that creature"
        // (Absorb Identity): a permanent that has left for a zone
        // whose cards aren't copied, as it last existed on the
        // battlefield (CR 608.2h); likewise a spell ("becomes a
        // copy of that spell", The Myriad Pools) returned to a
        // hand, as it last existed on the stack (CR 707.2).
        // (The triggering spell is followed to the card it became;
        // its own last known information is the spell's.)
        let triggering = (of == crate::card::Recipient::TriggeringObject)
            .then_some(ctx.trigger_obj)
            .flatten()
            .map(Target::Object);
        let left = if of_obj.is_none() {
            gone.iter()
                .chain(&triggering)
                .chain(&of_targets)
                .find_map(|t| match t {
                    Target::Object(o) => self
                        .lki
                        .get(o)
                        .filter(|l| {
                            l.object.zone == Zone::Battlefield
                                || (l.object.zone == Zone::Stack && l.object.kind == ObjKind::Card)
                                // "Whenever a creature card is put into an
                                // opponent's graveyard" (Lazav, Dimir
                                // Mastermind): the card, exiled in response,
                                // as it last existed there.
                                || (l.object.zone == Zone::Graveyard && triggering == Some(*t))
                        })
                        .map(|l| {
                            let o = &l.object;
                            (o.def, o.except, o.sized, o.chosen)
                        }),
                    Target::Player(_) => None,
                })
        } else {
            None
        };
        if of_obj.is_none() && left.is_none() {
            return;
        }
        for id in copiers {
            if Some(id) == of_obj {
                continue;
            }
            let before = self.before_copy(id);
            // CR 611.2b: a copy effect lasting while its source is
            // there, or attached, doesn't begin if it isn't.
            let source_on = self
                .objects
                .get(ctx.source)
                .filter(|o| o.zone == Zone::Battlefield);
            let linked = match until {
                CopyUntil::ThisLeaves if source_on.is_none() => continue,
                CopyUntil::WhileAttached if source_on.is_none_or(|o| o.attached_to != Some(id)) => {
                    continue;
                }
                CopyUntil::ThisLeaves => Some((ctx.source, false)),
                CopyUntil::WhileAttached => Some((ctx.source, true)),
                _ => None,
            };
            match (of_obj, left) {
                (Some(of_obj), _) => self.become_copy(id, of_obj, x),
                (None, Some((d, ex, sz, chosen))) => {
                    let d = self.undesignated_def(d, Some(id));
                    let ex = self.except_over(x, ex);
                    self.mark_copy(id);
                    self.set_copy_def(id, d, ex, sz);
                    self.mark_back_copy(id);
                    self.objects[id].chosen = self.copied_choice(d, chosen);
                    self.renew_abilities(id);
                    self.emit(Event::BecameCopy { obj: id, of: d });
                }
                (None, None) => continue,
            }
            let next_turn_of = match until {
                CopyUntil::Permanent => continue,
                CopyUntil::YourNextTurn => Some(ctx.controller),
                _ => None,
            };
            self.temp_copy(
                id,
                before,
                next_turn_of,
                linked,
                until == CopyUntil::NextEndStep,
            );
        }
    }

    /// `Effect::CopySpell`.
    pub(in crate::engine::casting) fn copy_spell_effect(&mut self, ctx: &EffectCtx) {
        // Storm's and replicate's one trigger makes every copy.
        let n = if ctx.trigger_amount == GRAVESTORM {
            // CR 702.69a: "for each permanent that was put into a graveyard
            // from the battlefield this turn", counted as the trigger
            // resolves (CR 608.2h), as it last existed, whoever controlled
            // it. (Storm's count is of spells cast before the spell.)
            self.turn_log.tally[crate::card::TurnEvent::ToGraveyard as usize]
                .iter()
                .fold(0u32, |a, n| a.saturating_add(*n))
        } else if ctx.trigger_amount == NO_COPIES {
            0
        } else {
            ctx.trigger_amount.max(1)
        };
        for _ in 0..n {
            self.copy_spell(ctx);
        }
    }

    /// `Effect::CastParadigmCopy`.
    pub(in crate::engine::casting) fn cast_paradigm_copy_effect(&mut self, ctx: &EffectCtx) {
        // CR 702.192a, 707.12: the copy is made in exile and may be
        // cast free; not cast, it ceases to exist.
        let Some(&(_, card, _)) = self.paradigms.iter().find(|(_, _, s)| *s == ctx.source) else {
            return;
        };
        let p = ctx.controller;
        let copy = self.new_object(card, p, Zone::Exile);
        self.objects[copy].cast = self.objects[copy].cast.copied();
        self.player_mut(p).exile.push(copy);
        // The decision names the exiled card while it is there (the
        // copy is new to this resolution).
        let shown = if self.objects.contains_key(ctx.source) {
            ctx.source
        } else {
            copy
        };
        if !self.offer_exile_cast_shown(copy, AltCast::Free, p, shown) {
            self.remove_from_game(copy);
        }
    }

    /// `Effect::CastCipherCopy`.
    pub(in crate::engine::casting) fn cast_cipher_copy_effect(&mut self, ctx: &EffectCtx) {
        // CR 707.12: the copy is made in exile and cast from there;
        // not cast, it ceases to exist.
        let Some(card) = self
            .source_now(ctx)
            .filter(|c| self.objects[*c].zone == Zone::Exile)
        else {
            return;
        };
        let p = ctx.controller;
        let copy = self.new_object(self.objects[card].def, p, Zone::Exile);
        self.objects[copy].cast = self.objects[copy].cast.copied();
        self.player_mut(p).exile.push(copy);
        if !self.offer_exile_cast_shown(copy, AltCast::Free, p, card) {
            self.remove_from_game(copy);
        }
    }
}

impl GameState {
    /// The permanent `of` names (a target, or the triggering object) that
    /// has left the battlefield: "that creature" is the creature as it last
    /// existed there (CR 608.2h), with the copiable values it had then (CR
    /// 707.2). None if it is there, or its card has returned there.
    pub(super) fn left_permanent(&self, ctx: &EffectCtx, of: Recipient) -> Option<ObjId> {
        let id = match of {
            Recipient::Target(i) if ctx.legal.get(i).copied().unwrap_or(false) => {
                match ctx.targets.get(i) {
                    Some(Target::Object(id)) => *id,
                    _ => return None,
                }
            }
            Recipient::TriggeringObject => ctx.trigger_obj?,
            _ => return None,
        };
        let was = self
            .lki
            .get(&id)
            .is_some_and(|l| l.object.zone == Zone::Battlefield);
        let there = self
            .current_object(id)
            .is_some_and(|n| n == id || self.objects[n].zone == Zone::Battlefield);
        (was && !there).then_some(id)
    }
}

/// What only this family calls.
impl GameState {
    /// CR 707.10: a copy of the source spell on the stack (as it last
    /// existed there if it has left), controlled by the ability's
    /// controller, its controller may choose new targets (CR 707.10c).
    #[cold]
    #[inline(never)]
    fn copy_spell(&mut self, ctx: &EffectCtx) {
        // "Casualty X. The copy isn't legendary and has starting loyalty
        // X." (Ob Nixilis, the Adversary): the card's exceptions.
        let except = self
            .objects
            .get(ctx.source)
            .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
            .map(|o| o.def)
            .filter(|d| self.pool.get(*d).casualty == crate::card::CASUALTY_X);
        self.copy_spell_object(ctx.source, ctx.controller, true, except);
    }
}
