//! Destroying, regenerating and sacrificing as an effect resolves (CR 701.8,
//! 701.19, 701.21).

use super::on_battlefield;
use crate::card::{CardType, Effect, Num, ObjFilter, Recipient};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, PlayerId};
use crate::state::{GameState, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::Destroy`.
    pub(in crate::engine::casting) fn destroy_effect(
        &mut self,
        ctx: &mut EffectCtx,
        to: Recipient,
    ) {
        let ts = self.recipients(ctx, to);
        let together = self.begin_together(ts.len());
        for t in ts {
            if let Some(id) = on_battlefield(self, t) {
                self.destroy(id);
            }
        }
        self.end_together(together);
    }

    /// `Effect::Regenerate`.
    pub(in crate::engine::casting) fn regenerate_effect(
        &mut self,
        ctx: &mut EffectCtx,
        to: Recipient,
    ) {
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                self.regenerate(ctx, id);
            }
        }
    }

    /// `Effect::DestroyNoRegen`.
    pub(in crate::engine::casting) fn destroy_no_regen_effect(
        &mut self,
        ctx: &mut EffectCtx,
        to: Recipient,
    ) {
        let ts = self.recipients(ctx, to);
        let together = self.begin_together(ts.len());
        for t in ts {
            if let Some(id) = on_battlefield(self, t) {
                self.destroy_with(id, false);
            }
        }
        self.end_together(together);
    }

    /// `Effect::CantBeRegenerated`.
    pub(in crate::engine::casting) fn cant_be_regenerated_effect(
        &mut self,
        ctx: &mut EffectCtx,
        to: Recipient,
    ) {
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                self.no_regen.push(id);
            }
        }
    }

    /// `Effect::PermanentPilesSacrifice`.
    pub(in crate::engine::casting) fn permanent_piles_sacrifice_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
    ) {
        if let Some(Target::Player(p)) = self.recipients(ctx, who).first().copied() {
            let def = self.source_def(ctx);
            self.permanent_piles_sacrifice(ctx.controller, p, def);
        }
    }

    /// `Effect::SacrificeAllBut`.
    pub(in crate::engine::casting) fn sacrifice_all_but_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        keep: Num,
    ) {
        let keep = self.eval_num(keep, ctx) as usize;
        if let Some(Target::Player(p)) = self.recipients(ctx, who).first().copied() {
            self.sacrifice_all_but(p, keep);
        }
    }

    /// `Effect::SacrificeInOrder`.
    pub(in crate::engine::casting) fn sacrifice_in_order_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        types: &[CardType],
    ) {
        // Every order of the types (3! = 6 for Rite of Ruin).
        let mut orders: Vec<Vec<usize>> = vec![Vec::new()];
        for _ in 0..types.len() {
            let mut next = Vec::new();
            for o in &orders {
                for i in (0..types.len()).filter(|i| !o.contains(i)) {
                    let mut o = o.clone();
                    o.push(i);
                    next.push(o);
                }
            }
            orders = next;
        }
        let def = self
            .objects
            .get(ctx.source)
            .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
            .map(|o| o.def);
        let pick = match def {
            Some(def) if orders.len() > 1 => self.choose_mid_labeled(
                ctx.controller,
                DecisionKind::ChooseOption { def },
                (0..orders.len()).map(Choice::Mode).collect(),
                orders
                    .iter()
                    .map(|o| {
                        o.iter()
                            .map(|i| format!("{:?}s", types[*i]).to_lowercase())
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .collect(),
            ),
            _ => 0,
        };
        let Some(order) = orders.get(pick) else {
            return;
        };
        for (k, i) in order.iter().enumerate() {
            let sacrifice = Effect::SacrificeChosen {
                who,
                filter: crate::card::ObjFilter {
                    types: crate::card::TypeSet::of([types[*i]]),
                    ..crate::card::ObjFilter::default()
                },
                count: crate::card::Num::N(u32::try_from(k + 1).unwrap_or(u32::MAX)),
            };
            self.apply_effect_now(ctx, &sacrifice);
        }
    }

    /// `Effect::SacrificeChosen`, `Effect::ReturnChosen`, `Effect::ExileChosen`.
    pub(in crate::engine::casting) fn sacrifice_chosen_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        filter: &ObjFilter,
        count: Num,
        effect: &Effect,
    ) {
        let bounce = matches!(effect, Effect::ReturnChosen { .. });
        let exile = matches!(effect, Effect::ExileChosen { .. });
        // "each player sacrifices a permanent of their choice of
        // that type" (World Queller): the type chosen as it
        // resolves.
        let filter = &*self.chosen_filter(filter, ctx);
        let players = self.recipients(ctx, who);
        self.begin_asking();
        // "If the player can't, they lose 5 life." (Cruel Reality):
        // `ForEachCouldnt` counts the players who fell short.
        ctx.couldnt = 0;
        for t in players {
            let Target::Player(p) = t else {
                continue;
            };
            self.set_acting(Some(p));
            let n = self.eval_num(count, ctx);
            self.set_acting(None);
            // "Each opponent who can't discards a card."
            let mut done = 0;
            for _ in 0..n {
                let options: Vec<Choice> = self
                    .permanents_of(p)
                    .filter(|id| {
                        self.characteristics(*id).is_some_and(|c| {
                            filter.matches(*id, p, &c, Some(ctx.source), Some(p))
                        }) && self.status_ok(filter, *id)
                            // "a creature of their choice other
                            // than enchanted creature".
                            && !(filter.not_attached
                                && self.objects.get(ctx.source).and_then(|s| s.attached_to)
                                    == Some(*id))
                            && (bounce || exile || self.can_be_sacrificed(*id))
                    })
                    .map(Choice::Sacrifice)
                    .collect();
                if options.is_empty() {
                    // "You may sacrifice a creature. When you do,
                    // ...": nothing was sacrificed.
                    ctx.did = false;
                    break;
                }
                let k = self.choose_mid(p, DecisionKind::Edict, options.clone());
                if let Choice::Sacrifice(id) = options[k] {
                    if bounce {
                        self.move_object(id, Zone::Hand, false);
                    } else if exile {
                        self.move_object(id, Zone::Exile, false);
                    } else {
                        self.sacrifice(id);
                    }
                    done += 1;
                }
            }
            if done < n {
                ctx.couldnt += 1;
            }
            self.note_asked(p, done < n);
        }
    }

    /// `Effect::Sacrifice`.
    pub(in crate::engine::casting) fn sacrifice_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
    ) {
        let ts = self.sacrificed_by(ctx, what);
        let together = self.begin_together(ts.len());
        for t in ts {
            if let Some(id) = on_battlefield(self, t) {
                self.sacrifice(id);
            }
        }
        self.end_together(together);
    }

    /// `Effect::SacrificeBy`.
    pub(in crate::engine::casting) fn sacrifice_by_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        what: Recipient,
    ) {
        // "Hold for Ransom's controller sacrifices it": only a
        // permanent one of them controls (CR 701.21a).
        let players: SmallVec<[PlayerId; 2]> = self
            .recipients(ctx, who)
            .into_iter()
            .filter_map(|t| match t {
                Target::Player(p) => Some(p),
                Target::Object(_) => None,
            })
            .collect();
        let ts: SmallVec<[ObjId; 2]> = self
            .recipients(ctx, what)
            .into_iter()
            .filter_map(|t| on_battlefield(self, t))
            .filter(|id| players.contains(&self.objects[*id].controller))
            .collect();
        let together = self.begin_together(ts.len());
        for id in ts {
            self.sacrifice(id);
            ctx.did = true;
        }
        self.end_together(together);
    }
}
