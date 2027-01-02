//! Destroying, regenerating and sacrificing as an effect resolves (CR 701.8,
//! 701.19, 701.21).

use super::on_battlefield;
use crate::card::{Affects, CardType, Effect, Num, ObjFilter, Recipient, Replacement, Replaces};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, PlayerId};
use crate::state::{Duration, GameState, ReplacementEffect, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::Destroy` and, with `regenerate` false,
    /// `Effect::DestroyNoRegen`: everything `to` names, at once.
    pub(in crate::engine::casting) fn destroy_effect(
        &mut self,
        ctx: &EffectCtx,
        to: &[Recipient],
        regenerate: bool,
    ) {
        let mut ids: SmallVec<[ObjId; 8]> = SmallVec::new();
        for r in to {
            for id in self.recipients(ctx, *r).iter().filter_map(Target::object) {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        self.destroy_together(ids, regenerate);
    }

    /// `Effect::Together`: one instruction, so what each part names is
    /// determined first and then all of it moves at once (CR 608.2c).
    pub(in crate::engine::casting) fn together_effect(
        &mut self,
        ctx: &mut EffectCtx,
        all: &[Effect],
    ) {
        let whats: SmallVec<[Recipient; 5]> = all
            .iter()
            .filter_map(|e| match e {
                Effect::Destroy { to } | Effect::DestroyNoRegen { to } => Some(*to),
                Effect::Exile { what }
                | Effect::ExileLinked { what, .. }
                | Effect::ReturnToHand { what } => Some(*what),
                _ => None,
            })
            .collect();
        debug_assert_eq!(whats.len(), all.len(), "`Together` holds only moves");
        match all.first() {
            Some(Effect::Destroy { .. }) => self.destroy_effect(ctx, &whats, true),
            Some(Effect::DestroyNoRegen { .. }) => self.destroy_effect(ctx, &whats, false),
            Some(Effect::Exile { .. }) => self.exile_effect(ctx, &whats),
            Some(Effect::ExileLinked { until, .. }) => {
                self.exile_linked_effect(ctx, &whats, *until);
            }
            Some(Effect::ReturnToHand { .. }) => self.return_to_hand_effect(ctx, &whats),
            _ => {}
        }
    }

    /// `Effect::Regenerate`.
    pub(in crate::engine::casting) fn regenerate_effect(&mut self, ctx: &EffectCtx, to: Recipient) {
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                self.regenerate(ctx, id);
            }
        }
    }

    /// `Effect::CantBeRegenerated`.
    pub(in crate::engine::casting) fn cant_be_regenerated_effect(
        &mut self,
        ctx: &EffectCtx,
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
        ctx: &EffectCtx,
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
        ctx: &EffectCtx,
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

    /// What `p` chooses for `effect` (`SacrificeChosen`, `ReturnChosen`,
    /// `ExileChosen`) among their permanents that match `filter`, added to
    /// `picks`, those chosen before them; whether they fell short of its
    /// count.
    pub(super) fn edict_picks(
        &mut self,
        ctx: &mut EffectCtx,
        p: PlayerId,
        effect: &Effect,
        filter: &ObjFilter,
        picks: &mut SmallVec<[ObjId; 4]>,
    ) -> bool {
        let (Effect::SacrificeChosen { who, count, .. }
        | Effect::ReturnChosen { who, count, .. }
        | Effect::ExileChosen { who, count, .. }) = effect
        else {
            unreachable!("not one of these: {effect:?}")
        };
        let (who, count) = (*who, *count);
        let bounce = matches!(effect, Effect::ReturnChosen { .. });
        let exile = matches!(effect, Effect::ExileChosen { .. });
        self.set_acting(Some(p));
        let n = self.eval_num(count, ctx);
        self.set_acting(None);
        // A player who can't be made to sacrifice sacrifices nothing,
        // and is one who can't (CR 101.2, 609.3).
        let barred = !bounce && !exile && self.sacrifice_barred(p);
        // "Each opponent who can't discards a card."
        let mut done = 0;
        for _ in 0..n {
            let options: Vec<Choice> = self
                .permanents_of(p)
                .filter(|_| !barred)
                .filter(|id| {
                    !picks.contains(id)
                        && self.characteristics(*id).is_some_and(|c| {
                            filter.matches(*id, p, &c, Some(ctx.source), Some(p))
                        })
                        && self.status_ok_from(filter, *id, ctx.source)
                        // "a creature of their choice that's blocking
                        // it": the creature that became blocked
                        // (Labyrinth Raptor).
                        && self.combat_with_ok(
                            filter.combat_with,
                            ctx.trigger_obj.or(Some(ctx.source)),
                            *id,
                        )
                        // "a creature of their choice other
                        // than enchanted creature".
                        && !(filter.not_attached
                            && self.attached_or_was(ctx.source) == Some(*id))
                        // "Destroy target land. If that land was
                        // legendary, its controller sacrifices another
                        // land" (Feast of Worms): other than the target.
                        && !(filter.relation == crate::card::Relation::Other
                            && matches!(who, Recipient::ControllerOf(n)
                                if ctx.targets.get(n) == Some(&Target::Object(*id))))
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
                picks.push(id);
                done += 1;
            }
        }
        done < n
    }

    /// `Effect::SacrificeChosen`, `Effect::ReturnChosen`, `Effect::ExileChosen`.
    pub(in crate::engine::casting) fn sacrifice_chosen_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        filter: &ObjFilter,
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
        // CR 101.4, 608.2d: each player chooses in turn, knowing the
        // choices before theirs; then every permanent chosen leaves at once
        // (each sees the others go, CR 603.10a).
        let mut picks: SmallVec<[ObjId; 4]> = SmallVec::new();
        for t in players {
            let Target::Player(p) = t else {
                continue;
            };
            let short = self.edict_picks(ctx, p, effect, filter, &mut picks);
            if short {
                ctx.couldnt += 1;
            }
            self.note_asked(p, short);
        }
        let together = self.begin_together(picks.len());
        for id in picks {
            if on_battlefield(self, Target::Object(id)).is_none() {
                continue;
            }
            if bounce {
                self.move_object(id, Zone::Hand, false);
            } else if exile {
                self.move_object(id, Zone::Exile, false);
            } else {
                self.sacrifice(id);
            }
        }
        self.end_together(together);
    }

    /// `Effect::SacrificeParts`.
    #[cold]
    #[inline(never)]
    pub(in crate::engine::casting) fn sacrifice_parts_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        parts: &[(Num, ObjFilter)],
    ) {
        let filters: Vec<ObjFilter> = parts
            .iter()
            .map(|(_, f)| self.chosen_filter(f, ctx).into_owned())
            .collect();
        let players = self.recipients(ctx, who);
        self.begin_asking();
        ctx.couldnt = 0;
        // CR 101.4, 608.2d: as `sacrifice_chosen_effect`.
        let mut picks: SmallVec<[ObjId; 4]> = SmallVec::new();
        for t in players {
            let Target::Player(p) = t else {
                continue;
            };
            self.set_acting(Some(p));
            let most: Vec<u32> = parts.iter().map(|(n, _)| self.eval_num(*n, ctx)).collect();
            self.set_acting(None);
            let total = most.iter().copied().fold(0, u32::saturating_add);
            // Each permanent that may go, and which places it can fill (bit
            // `i` for part `i`).
            let mut cands: Vec<(ObjId, u8)> = Vec::new();
            if !self.sacrifice_barred(p) {
                for id in self.permanents_of(p) {
                    let Some(c) = self.characteristics(id) else {
                        continue;
                    };
                    let mut fits = 0u8;
                    for (i, f) in filters.iter().enumerate() {
                        if f.matches(id, p, &c, Some(ctx.source), Some(p)) && self.status_ok(f, id)
                        {
                            fits |= 1 << i;
                        }
                    }
                    if fits != 0 && self.can_be_sacrificed(id) {
                        cands.push((id, fits));
                    }
                }
            }
            // A pick is allowed while every permanent chosen has a place of
            // its own: no set of parts is the only home of more of them than
            // it has places. The sets of permanents that do are the
            // independent sets of a matroid, so any such choice can be added
            // to until as many places are filled as can be.
            let room = |chosen: &[u8], more: u8| {
                (1u8..1 << parts.len()).all(|set| {
                    let inside = |fits: &&u8| **fits & !set == 0;
                    let held = chosen.iter().chain([&more]).filter(inside).count();
                    let places = most
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| set & (1 << i) != 0)
                        .fold(0, |all: u32, (_, n)| all.saturating_add(*n));
                    held as u64 <= u64::from(places)
                })
            };
            let mut chosen: Vec<u8> = Vec::new();
            while (chosen.len() as u64) < u64::from(total) {
                let open: Vec<(ObjId, u8)> = cands
                    .iter()
                    .copied()
                    .filter(|(_, fits)| room(&chosen, *fits))
                    .collect();
                if open.is_empty() {
                    break;
                }
                let options = open.iter().map(|c| Choice::Sacrifice(c.0)).collect();
                let (id, fits) = open[self.choose_mid(p, DecisionKind::Edict, options)];
                cands.retain(|c| c.0 != id);
                picks.push(id);
                chosen.push(fits);
            }
            let short = (chosen.len() as u64) < u64::from(total);
            if short {
                ctx.couldnt += 1;
                ctx.did = false;
            }
            self.note_asked(p, short);
        }
        let together = self.begin_together(picks.len());
        for id in picks {
            if on_battlefield(self, Target::Object(id)).is_some() {
                self.sacrifice(id);
            }
        }
        self.end_together(together);
    }

    /// `Effect::Sacrifice`.
    pub(in crate::engine::casting) fn sacrifice_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
    ) {
        let mut ts = self.sacrificed_by(ctx, what);
        ts.retain(|t| t.object().is_some_and(|id| self.can_be_sacrificed(id)));
        let together = self.begin_together(ts.len());
        let mut any = false;
        for t in ts {
            if let Some(id) = on_battlefield(self, t) {
                self.sacrifice(id);
                any |= on_battlefield(self, t).is_none();
            }
        }
        self.end_together(together);
        // "Sacrifice this Equipment. If you do, ..." (Mystery Key): not if
        // it had already gone (CR 608.2c, 701.21a).
        if !any {
            ctx.nothing_done();
        }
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
        for id in &ts {
            self.sacrifice(*id);
        }
        self.end_together(together);
        // Not if none could be sacrificed (Sigarda, Host of Herons).
        if ts
            .iter()
            .any(|id| on_battlefield(self, Target::Object(*id)).is_none())
        {
            ctx.did = true;
        } else if !ts.is_empty() {
            ctx.nothing_done();
        }
    }
}

/// What only this family calls.
impl GameState {
    /// `Effect::PermanentPilesSacrifice` (Liliana of the Veil): `me`
    /// separates every permanent `p` controls into two piles (CR 700.3;
    /// `choose "X"` puts one in the first pile, `choose done` leaves the
    /// rest in the second), then `p` picks a pile (`choose "1"` or `"2"`)
    /// and sacrifices everything in it at once (CR 701.21a: only their own
    /// permanents, which these all are).
    #[cold]
    #[inline(never)]
    fn permanent_piles_sacrifice(&mut self, me: PlayerId, p: PlayerId, def: crate::card::CardRef) {
        if self.player(p).lost.is_some() {
            return;
        }
        let mut second: Vec<ObjId> = self.permanents_of(p).collect();
        let mut first: Vec<ObjId> = Vec::new();
        while !second.is_empty() {
            let mut options: Vec<Choice> = second
                .iter()
                .map(|id| Choice::Target(Target::Object(*id)))
                .collect();
            options.push(Choice::Done);
            let k = self.choose_mid(me, DecisionKind::ChooseCard, options);
            match second.get(k).copied() {
                Some(id) => {
                    second.remove(k);
                    first.push(id);
                }
                None => break,
            }
        }
        // CR 700.3: the chooser sees both piles; the separator decides
        // which is "1" (the one built) and which "2" (the rest).
        // No permanents at all: two empty piles, nothing to sacrifice.
        if first.is_empty() && second.is_empty() {
            return;
        }
        let k = self.choose_mid(
            p,
            DecisionKind::ChooseOption { def },
            vec![Choice::Mode(0), Choice::Mode(1)],
        );
        let mut chosen = if k == 0 { first } else { second };
        chosen.retain(|id| self.can_be_sacrificed(*id));
        let together = self.begin_together(chosen.len());
        for id in chosen {
            if self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Battlefield && o.controller == p)
            {
                self.sacrifice(id);
            }
        }
        self.end_together(together);
    }

    /// `Effect::SacrificeAllBut` (Choice of Damnations): `p` keeps `keep`
    /// of their permanents, chosen one at a time, and sacrifices the rest
    /// at once.
    #[cold]
    #[inline(never)]
    fn sacrifice_all_but(&mut self, p: PlayerId, keep: usize) {
        if self.player(p).lost.is_some() {
            return;
        }
        let mut rest: Vec<ObjId> = self.permanents_of(p).collect();
        let mut kept = 0;
        while kept < keep && !rest.is_empty() {
            if rest.len() <= keep - kept {
                return;
            }
            let options: Vec<Choice> = rest
                .iter()
                .map(|id| Choice::Target(Target::Object(*id)))
                .collect();
            let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
            if k < rest.len() {
                rest.remove(k);
            }
            kept += 1;
        }
        rest.retain(|id| self.can_be_sacrificed(*id));
        let together = self.begin_together(rest.len());
        for id in rest {
            if self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Battlefield && o.controller == p)
            {
                self.sacrifice(id);
            }
        }
        self.end_together(together);
    }

    /// Store a replacement or prevention effect until end of turn (CR 614.3,
    /// 615.3). One aimed at a spell's target is locked to that target
    /// (CR 611.2c) and is not created if the target became illegal.
    /// A regeneration shield on `id` until end of turn (CR 701.15): a
    /// stored replacement of its destruction, used once.
    fn regenerate(&mut self, ctx: &EffectCtx, id: ObjId) {
        let def = self
            .objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
            .expect("a resolving spell or its last known information exists");
        let timestamp = self.tick();
        self.replacements.push(ReplacementEffect {
            next_batch: false,
            used_in: None,
            source: Some(ctx.source),
            def,
            controller: ctx.controller,
            timestamp,
            duration: Duration::UntilEndOfTurn,
            ability: crate::card::ReplacementAbility {
                replaces: Replaces::Destroy {
                    to: Affects::Target(0),
                },
                replacement: Replacement::Regenerate,
                then: Vec::new(),
                condition: None,
                joined: false,
                may: false,
            },
            target: Some(Target::Object(id)),
            remaining: 1,
            chosen: None,
            redirect: None,
            then_targets: Vec::new(),
        });
        self.bump();
    }
}
