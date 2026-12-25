//! Procedures for sentences of one card each that take a choice or a group
//! no ordinary form has.

use crate::card::{
    Affects, CardType, CounterKind, Keyword, KeywordSet, Modification, Procedure, PtValue,
    Recipient, Replacement, ReplacementAbility, Replaces, TypeSet,
};
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, PlayerId};
use crate::state::{Duration, GameState, Target, Zone};
use smallvec::smallvec;

impl GameState {
    /// The procedures of this module: `it` and `them` are the object and
    /// the player `who` names.
    #[allow(clippy::too_many_lines)] // one arm per procedure
    pub(super) fn phrase_procedure(
        &mut self,
        ctx: &mut EffectCtx,
        what: Procedure,
        it: Option<ObjId>,
        them: Option<PlayerId>,
    ) {
        use Procedure as P;
        let me = ctx.controller;
        match what {
            P::DrawForLife => {
                // CR 101.4: every choice, then the draws. Who drew is
                // judged by the cards: "yes" under "Players can't draw
                // cards." draws none.
                let mut willing = self.in_turn_order();
                willing.retain(|p| self.asks_may(*p, ctx));
                let mut drew = Vec::new();
                for p in willing {
                    let before = self.drawn_this_turn.len();
                    self.draw_cards_by(p, 1);
                    let own = self.drawn_this_turn[before..]
                        .iter()
                        .any(|c| self.objects.get(*c).is_some_and(|o| o.owner == p));
                    if own {
                        drew.push(p);
                    }
                }
                for p in drew {
                    self.gain_life(p, 1);
                }
            }
            P::DestroyDamager => {
                if let Some(id) = ctx.trigger_other
                    && self.is_in(id, Zone::Battlefield)
                {
                    self.destroy(id);
                }
            }
            P::CounterEachOfBatchDraw => {
                for t in self.recipients(ctx, Recipient::BatchKept) {
                    if let Target::Object(id) = t
                        && self.is_in(id, Zone::Battlefield)
                    {
                        self.add_counters(id, CounterKind::PlusOnePlusOne, 1);
                    }
                }
                self.draw_cards_by(me, 1);
            }
            P::ExileGreatestOf => {
                let Some(p) = them else { return };
                let most = self.strongest_creatures(p);
                if let Some(id) = self.pick_from(me, &most) {
                    self.move_object(id, Zone::Exile, false);
                }
            }
            // CR 701.36a, one after another: a token made by one can be
            // copied by the next.
            P::PopulateX => {
                for _ in 0..ctx.x {
                    self.populate(ctx);
                }
            }
            P::RevealTopDuel => {
                let mut ps = vec![me];
                ps.extend(them);
                self.cross_reveal(&ps);
            }
            P::PlusOneOrTwoCharge => {
                let Some(id) = it else { return };
                let kinds = [CounterKind::PlusOnePlusOne, CounterKind::Charge];
                if let Some(k) = self.pick_kind(ctx, &kinds, "put a", false) {
                    let n = if k == CounterKind::Charge { 2 } else { 1 };
                    self.add_counters(id, k, n);
                }
            }
            // Before the cards return (the compiler puts it first): they
            // enter as 4/4 creatures (Dance of the Manse's ruling, CR
            // 614.12).
            P::ReturnedAreFourFours => {
                let targets: Vec<ObjId> = ctx
                    .targets
                    .iter()
                    .filter_map(|t| match t {
                        Target::Object(id) => Some(*id),
                        Target::Player(_) => None,
                    })
                    .collect();
                for id in self.still_in(&targets, Zone::Graveyard) {
                    self.effect_on(
                        ctx,
                        id,
                        smallvec![
                            Modification::AddTypes(TypeSet::of([CardType::Creature])),
                            Modification::SetPt {
                                power: PtValue::Fixed(4),
                                toughness: PtValue::Fixed(4),
                            },
                        ],
                        Duration::Permanent,
                    );
                    if let Some(log) = &mut self.this_way {
                        log.entering_as.push(id);
                    }
                }
            }
            P::EachMayChooseDestroyed => {
                // CR 101.4: every choice, starting with the controller,
                // then all destroyed at once.
                let mut ps = self.in_turn_order();
                if let Some(i) = ps.iter().position(|p| *p == me) {
                    ps.rotate_left(i);
                }
                let mut chosen: Vec<ObjId> = Vec::new();
                for p in ps {
                    let cands: Vec<ObjId> = self
                        .battlefield
                        .iter()
                        .copied()
                        .filter(|c| self.objects[*c].controller != me)
                        .collect();
                    let pick = self.pick_one(p, &cands, true, |c| {
                        c.types.contains(CardType::Artifact)
                            || c.types.contains(CardType::Enchantment)
                    });
                    chosen.extend(pick.filter(|c| !chosen.contains(c)));
                }
                self.destroy_all(&chosen);
            }
            P::LosersSacrificeGreatest => {
                let mut gone = Vec::new();
                for p in self.in_turn_order() {
                    if p == me || self.tallied(crate::card::TurnEvent::LifeLost, p) == 0 {
                        continue;
                    }
                    let mut cands = self.strongest_creatures(p);
                    cands.retain(|c| self.can_be_sacrificed(*c));
                    gone.extend(self.pick_from(p, &cands));
                }
                self.sacrifice_all(&gone);
            }
            P::ShieldCountered => {
                // The permanents are told as this resolves, and both parts
                // are about those same ones (CR 611.2c).
                let ids: Vec<ObjId> = self
                    .permanents_of(me)
                    .filter(|c| self.objects[*c].counters.iter().any(|(_, n)| *n > 0))
                    .collect();
                let shield = ReplacementAbility {
                    replaces: Replaces::Damage {
                        from: None,
                        to: Affects::Target(0),
                        combat: None,
                    },
                    replacement: Replacement::Prevent,
                    then: Vec::new(),
                    condition: None,
                    joined: false,
                    may: false,
                };
                for id in ids {
                    self.effect_on(
                        ctx,
                        id,
                        smallvec![Modification::AddKeywords(KeywordSet::of([
                            Keyword::Hexproof,
                            Keyword::Indestructible,
                        ]))],
                        Duration::UntilEndOfTurn,
                    );
                    self.store_replacement(ctx, &shield, Some(Target::Object(id)), None);
                }
            }
            _ => unreachable!("not one of this module's procedures"),
        }
    }

    /// The creatures `p` controls with the greatest power among them.
    fn strongest_creatures(&self, p: PlayerId) -> Vec<ObjId> {
        let powers: Vec<(ObjId, i16)> = self
            .creatures_of(p)
            .filter_map(|c| Some((c, self.characteristics(c)?.power)))
            .collect();
        let most = powers.iter().map(|(_, n)| *n).max();
        powers
            .into_iter()
            .filter(|(_, n)| Some(*n) == most)
            .map(|(c, _)| c)
            .collect()
    }
}
