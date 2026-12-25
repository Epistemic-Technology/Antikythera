//! The procedures (`Effect::Procedure`) about permanents, phasing, life and
//! the turn, apart from those about cards in `procedures.rs`.

use smallvec::SmallVec;

use crate::card::{
    CardRef, CardType, CounterKind, Keyword, KeywordSet, Modification, Procedure, Recipient,
    Subtype,
};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, PlayerId};
use crate::state::{Characteristics, Chosen, GameState, PhaseLock, Target, Zone};

impl GameState {
    /// One of `procedures.rs`'s, on the object or player it names.
    #[allow(clippy::too_many_lines)] // one arm per procedure
    pub(super) fn board_procedure(
        &mut self,
        ctx: &mut EffectCtx,
        what: Procedure,
        it: Option<ObjId>,
        them: Option<PlayerId>,
    ) {
        use Procedure as P;
        let me = ctx.controller;
        let source_there = self.is_in(ctx.source, Zone::Battlefield);
        match what {
            P::CreaturesOutOfTime => {
                let all = self.permanents_like(Characteristics::is_creature);
                for id in &all {
                    self.untap(*id);
                }
                // Its rulings: they don't phase out if it has left already;
                // it goes with them if it is a creature.
                if source_there {
                    let n = self.phase_out_until(&all, ctx.source, false);
                    if n > 0 && self.is_in(ctx.source, Zone::Battlefield) {
                        self.add_counters(ctx.source, CounterKind::Time, n);
                    }
                }
            }
            P::PhaseOutUntilLeaves => {
                if source_there && let Some(id) = it {
                    self.phase_out_until(&[id], ctx.source, true);
                }
            }
            P::CantPhaseOut => {
                if let Some(id) = it.filter(|id| self.is_in(*id, Zone::Battlefield)) {
                    self.no_phase_out.push((id, me));
                }
            }
            P::PhasingSwapped => self.swap_phasing(),
            P::ChosenTypePhasesOut => {
                if let Some(p) = them {
                    self.chosen_type_phases_out(p, self.source_def(ctx));
                }
            }
            P::ExcessPhasesOut => {
                if let Some(p) = them {
                    for t in [CardType::Land, CardType::Artifact, CardType::Creature] {
                        let of = |s: &Self, who: PlayerId| -> Vec<ObjId> {
                            s.permanents_like(|c| c.types.contains(t))
                                .into_iter()
                                .filter(|id| s.objects[*id].controller == who)
                                .collect()
                        };
                        let theirs = of(self, p);
                        let excess = theirs.len().saturating_sub(of(self, me).len());
                        for id in self.pick_exactly(me, theirs, excess) {
                            self.phase_out(id, false);
                        }
                    }
                }
            }
            P::CreaturesTappedSwapped => {
                let all = self.permanents_like(Characteristics::is_creature);
                let (tapped, untapped): (Vec<ObjId>, Vec<ObjId>) =
                    all.into_iter().partition(|id| self.objects[*id].tapped);
                let together = self.begin_together(tapped.len() + untapped.len());
                for id in tapped {
                    self.untap(id);
                }
                for id in untapped {
                    self.tap(id);
                }
                self.end_together(together);
            }
            P::LateCombat => {
                self.late_combat_count += 1;
                let anchor = crate::state::late_combat_anchor(self.late_combat_count);
                // Its ruling: nothing once the second main phase is over.
                match (self.mains_this_turn, self.step) {
                    (0 | 1, _) => self.late_combats.push(anchor),
                    (2, crate::turn::Step::PostcombatMain | crate::turn::Step::PrecombatMain) => {
                        self.queue_late_combat(anchor);
                    }
                    _ => {}
                }
            }
            P::LandsButThree => {
                let mut gone = Vec::new();
                for p in self.in_turn_order() {
                    let lands: Vec<ObjId> = self
                        .permanents_like(Characteristics::is_land)
                        .into_iter()
                        .filter(|id| self.objects[*id].controller == p)
                        .collect();
                    let kept = self.pick_exactly(p, lands.clone(), 3);
                    gone.extend(lands.into_iter().filter(|id| !kept.contains(id)));
                }
                self.sacrifice_together(&gone);
            }
            P::SacrificeTenth => {
                let mut gone = Vec::new();
                for p in self.in_turn_order() {
                    if p == me {
                        continue;
                    }
                    let theirs: Vec<ObjId> = self
                        .permanents_like(Characteristics::is_creature)
                        .into_iter()
                        .filter(|id| self.objects[*id].controller == p)
                        .collect();
                    let n = theirs.len().div_ceil(10);
                    gone.extend(self.pick_exactly(p, theirs, n));
                }
                self.sacrifice_together(&gone);
            }
            P::ArtifactsForLife => {
                let all: Vec<(ObjId, PlayerId, u32)> = self
                    .permanents_like(|c| c.types.contains(CardType::Artifact))
                    .into_iter()
                    .map(|id| {
                        let o = &self.objects[id];
                        (id, o.controller, self.mana_value(o))
                    })
                    .collect();
                let together = self.begin_together(all.len());
                for (id, ..) in &all {
                    self.destroy_with(*id, false);
                }
                self.end_together(together);
                for (_, p, mv) in all {
                    self.gain_life(p, mv);
                }
            }
            P::LoseAllButOne => {
                let before = self.player(me).life;
                self.lose_life(me, u32::try_from(before - 1).unwrap_or(0));
                let lost = i16::try_from((before - self.player(me).life).max(0)).unwrap_or(0);
                if let Some(o) = self.objects.get_mut(ctx.source) {
                    o.chosen = Chosen::NotedLife(lost.to_le_bytes());
                } else if let Some(l) = self.lki.get_mut(&ctx.source) {
                    // Gone already: its other ability, still on the stack,
                    // reads what was lost if it resolves after this.
                    l.object.chosen = Chosen::NotedLife(lost.to_le_bytes());
                }
            }
            P::RegainLifeLost => {
                let noted = self
                    .objects
                    .get(ctx.source)
                    .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
                    .map(|o| o.chosen);
                if let Some(Chosen::NotedLife(b)) = noted {
                    self.gain_life(me, u32::try_from(i16::from_le_bytes(b)).unwrap_or(0));
                }
            }
            P::LosesOneOfThree => {
                if let Some(id) = it.filter(|id| self.is_in(*id, Zone::Battlefield)) {
                    let ks = [Keyword::Flying, Keyword::FirstStrike, Keyword::Trample];
                    let options = (0..3).map(Choice::Mode).collect();
                    let labels = ["flying", "first strike", "trample"].map(str::to_string);
                    let def = self.source_def(ctx);
                    let kind = DecisionKind::ChooseOption { def };
                    let k = self.choose_mid_labeled(me, kind, options, labels.into());
                    self.effect_until_end_of_turn(
                        ctx,
                        id,
                        smallvec::smallvec![Modification::RemoveKeywords(KeywordSet::of([ks[k]]))],
                    );
                }
            }
            P::ActiveMayEndTurn => {
                if self.asks_may(self.active_player, ctx) {
                    self.end_turn_effect();
                }
            }
            P::UntappedLandsAtStart => {
                if let Some(p) = them {
                    let n = self.untapped_lands_at_start[p.index().min(3)];
                    self.deal_damage(ctx.source, Target::Player(p), u32::from(n), false);
                }
            }
            P::ReturnIfCommonColor => {
                if let Some(id) = it.filter(|id| self.of_common_color(*id)) {
                    self.move_object(id, Zone::Hand, false);
                }
            }
            P::DestroyIfCommonColor => {
                if let Some(id) = it.filter(|id| self.of_common_color(*id)) {
                    self.destroy_with(id, false);
                }
            }
            P::LoyaltyTwiceThis => {
                // "twice", however often this resolves (CR 606.3).
                if source_there && !self.loyalty_twice_walkers.contains(&ctx.source) {
                    self.loyalty_twice_walkers.push(ctx.source);
                }
            }
            // "one of them": of the batch it triggered on.
            _ => {
                let cands: Vec<ObjId> = self
                    .recipients(ctx, Recipient::BatchKept)
                    .into_iter()
                    .filter_map(|t| match t {
                        Target::Object(id) if self.is_in(id, Zone::Battlefield) => Some(id),
                        _ => None,
                    })
                    .collect();
                let chosen = self.pick_one(me, &cands, true, |_| true);
                ctx.did = chosen.is_some();
                if let Some(id) = chosen {
                    self.move_object(id, Zone::Hand, false);
                }
            }
        }
    }

    /// The permanents whose characteristics are `ok`.
    fn permanents_like(&self, ok: impl Fn(&Characteristics) -> bool) -> Vec<ObjId> {
        self.battlefield
            .iter()
            .copied()
            .filter(|id| self.characteristics(*id).is_some_and(|c| ok(&c)))
            .collect()
    }

    fn of_common_color(&self, id: ObjId) -> bool {
        let most = self.most_common_colors();
        self.is_in(id, Zone::Battlefield)
            && self.characteristics(id).is_some_and(|c| {
                crate::mana::Color::ALL
                    .iter()
                    .any(|k| most.contains(*k) && c.colors.contains(*k))
            })
    }

    fn sacrifice_together(&mut self, ids: &[ObjId]) {
        let together = self.begin_together(ids.len());
        for id in ids {
            self.sacrifice(*id);
        }
        self.end_together(together);
    }

    /// `ids` phase out until `by` leaves the battlefield (CR 610.3,
    /// 702.26): how many did.
    fn phase_out_until(&mut self, ids: &[ObjId], by: ObjId, tapped: bool) -> u32 {
        let mut n = 0;
        for id in ids {
            // One attached to another of them phases out with it, but is
            // one of them all the same.
            self.phase_out(*id, false);
            if let Some(x) = self.phased_out.iter_mut().find(|x| x.id == *id) {
                x.lock = PhaseLock::UntilLeaves(by, tapped);
                n += 1;
            }
        }
        n
    }

    /// Time and Tide: both sets are found first, then change together. A
    /// permanent that phased out attached to another phases in only with
    /// it (CR 702.26g).
    fn swap_phasing(&mut self) {
        let back: SmallVec<[ObjId; 2]> = self
            .phased_out
            .iter()
            .filter(|x| !x.indirect && self.characteristics(x.id).is_some_and(|c| c.is_creature()))
            .map(|x| x.id)
            .collect();
        let out: Vec<ObjId> = self
            .permanents_like(|c| c.is_creature() && c.has(Keyword::Phasing))
            .into_iter()
            .collect();
        if !self.rule_in_force(crate::card::RuleKind::NoPhaseIn) {
            self.phase_in(back);
        }
        for id in out {
            self.phase_out(id, false);
        }
    }

    /// Teferi's Realm.
    fn chosen_type_phases_out(&mut self, p: PlayerId, def: CardRef) {
        let options = (0..4).map(Choice::Mode).collect();
        let labels = ["artifact", "creature", "land", "non-Aura enchantment"].map(str::to_string);
        let k = self.choose_mid_labeled(
            p,
            DecisionKind::ChooseOption { def },
            options,
            labels.into(),
        );
        let all = self.permanents_like(|c| match k {
            0 => c.types.contains(CardType::Artifact),
            1 => c.is_creature(),
            2 => c.is_land(),
            _ => c.types.contains(CardType::Enchantment) && !c.has_subtype(Subtype::AURA),
        });
        for id in all {
            if self.objects[id].kind != crate::state::ObjKind::Token {
                self.phase_out(id, false);
            }
        }
    }
}
