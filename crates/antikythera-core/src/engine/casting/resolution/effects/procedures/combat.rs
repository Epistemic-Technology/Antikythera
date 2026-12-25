//! Procedures about what attacked or blocked (CR 506-509).

use smallvec::smallvec;

use super::{
    Choice, CounterKind, Duration, EffectCtx, Modification, ObjId, PlayerId, Procedure, Target,
    Zone,
};
use crate::card::{DemandSpan, Keyword, KeywordSet};
use crate::state::{AttackDemand, DemandGroup, GameState};

impl GameState {
    /// The procedures of this module: `it` and `them` are the object and
    /// the player `who` names.
    #[allow(clippy::too_many_lines)] // one arm per procedure
    pub(super) fn combat_procedure(
        &mut self,
        ctx: &mut EffectCtx,
        what: Procedure,
        it: Option<ObjId>,
        them: Option<PlayerId>,
    ) {
        use Procedure as P;
        let me = ctx.controller;
        let active = self.active_player;
        match what {
            P::TapIdle => {
                let Some(p) = them else { return };
                let mut tapped = 0;
                for id in self.idle_creatures(p) {
                    if !self.objects[id].tapped {
                        self.tap(id);
                        tapped += u32::from(self.objects[id].tapped);
                    }
                }
                if tapped > 0 {
                    self.deal_damage(ctx.source, Target::Player(p), tapped, false);
                }
            }
            P::ActivePlayerAttacks => self.demand_attack(None, active, me),
            P::NonWallsAttack => {
                // CR 611.2c: those that arrive later too. Each creature
                // there now is noted as one of them, for "each of those
                // creatures" (`DestroyIdleOfThose`), Wall or not later.
                let now = self.non_walls_of(active);
                for id in now.into_iter().map(Some).chain([None]) {
                    self.demand_attack(id, active, me);
                    if let Some(d) = self.attack_demands.last_mut() {
                        d.group = DemandGroup::TheirNonWalls;
                        d.those_of = Some(ctx.source);
                    }
                }
            }
            P::DestroyIdle => {
                let ids = self.long_controlled(self.idle_non_walls(active));
                self.destroy_all(&ids);
            }
            P::DestroyIdleOfThose => {
                let mut those: Vec<ObjId> = Vec::new();
                for i in 0..self.attack_demands.len() {
                    let d = self.attack_demands[i];
                    if d.those_of == Some(ctx.source) {
                        match d.creature {
                            Some(id) => those.push(id),
                            None => those.extend(self.non_walls_of(d.player)),
                        }
                    }
                }
                let ids: Vec<ObjId> = self
                    .creatures()
                    .into_iter()
                    .filter(|id| those.contains(id) && !self.attackers_this_turn.contains(id))
                    .collect();
                self.destroy_all(&ids);
            }
            P::DestroyUnattacking => {
                let Some(p) = them else { return };
                let ids: Vec<ObjId> =
                    self.long_controlled(self.non_walls_of(p))
                        .into_iter()
                        .filter(|id| {
                            !self.objects[*id].tapped
                                && !self.combat.as_ref().is_some_and(|c| {
                                    c.attacker(*id).is_some() || c.left.contains(id)
                                })
                        })
                        .collect();
                self.destroy_all(&ids);
            }
            P::DestroyBlockersAndBlocked => {
                let ids: Vec<ObjId> = self
                    .creatures()
                    .into_iter()
                    .filter(|id| {
                        self.blocks_this_turn
                            .iter()
                            .any(|b| b.blocker == *id || b.attacker == *id)
                    })
                    .collect();
                self.destroy_all(&ids);
            }
            P::TapItsBlockers => {
                let source = ctx.source;
                for id in self.creatures() {
                    if self
                        .blocks_this_turn
                        .iter()
                        .any(|b| b.attacker == source && b.blocker == id)
                    {
                        self.tap(id);
                        self.objects[id].marks |= crate::state::OBJ_SKIP_UNTAP;
                    }
                }
            }
            P::DamageUnlessNew => {
                // "This turn": on its controller's turn, since it began.
                let old = self
                    .objects
                    .get(ctx.source)
                    .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
                    .is_some_and(|o| o.controlled_since_turn_start);
                if old {
                    self.deal_damage(ctx.source, Target::Player(me), 2, false);
                }
            }
            P::MayReselectAttacked => {
                if let Some(id) = it {
                    self.reselect_attacked(me, id);
                }
            }
            P::MayReselectEach => {
                let all: Vec<ObjId> = self
                    .combat
                    .iter()
                    .flat_map(|c| c.attackers.iter().map(|a| a.id))
                    .collect();
                for id in all {
                    self.reselect_attacked(me, id);
                }
            }
            P::SacrificeDamager => {
                let mut gone = Vec::new();
                for p in self.in_turn_order() {
                    if p == me {
                        continue;
                    }
                    let cands: Vec<ObjId> = self
                        .creatures()
                        .into_iter()
                        .filter(|id| {
                            self.objects[*id].controller == p
                                && self.can_be_sacrificed(*id)
                                && self.combat_damaged_players_this_turn.contains(&(*id, me))
                        })
                        .collect();
                    gone.extend(self.pick_from(p, &cands));
                }
                self.sacrifice_all(&gone);
            }
            P::MustBeBlockedThisCombat => {
                if let Some(id) = it.filter(|id| self.is_in(*id, Zone::Battlefield)) {
                    self.combat_durations += 1;
                    self.effect_on(
                        ctx,
                        id,
                        smallvec![Modification::AddKeywords(KeywordSet::of([
                            Keyword::MustBeBlocked
                        ]))],
                        Duration::UntilEndOfCombat,
                    );
                }
            }
            P::CombatAfterThisCombat => self.additional_phases_effect(1, false),
            P::PlusCounterOnIt => {
                if let Some(id) = self.source_permanent(ctx) {
                    self.add_counters(id, CounterKind::PlusOnePlusOne, 1);
                }
            }
            P::DrawThreeAndTakeThis => {
                let Some(p) = them else { return };
                for _ in 0..3 {
                    self.draw(p);
                }
                if let Some(id) = self.source_permanent(ctx) {
                    self.hand_over(ctx, id, p, Duration::Permanent);
                    self.cbump();
                    self.sync_control();
                    self.untap(id);
                }
            }
            _ => unreachable!("not a combat procedure"),
        }
    }

    /// The creatures `p` controls that weren't declared as attackers this
    /// turn.
    fn idle_creatures(&self, p: PlayerId) -> Vec<ObjId> {
        self.creatures()
            .into_iter()
            .filter(|id| {
                self.objects[*id].controller == p && !self.attackers_this_turn.contains(id)
            })
            .collect()
    }

    fn non_walls_of(&self, p: PlayerId) -> Vec<ObjId> {
        let wall = self.pool.subtype_lookup("Wall");
        self.creatures()
            .into_iter()
            .filter(|id| {
                self.objects[*id].controller == p
                    && !self
                        .characteristics(*id)
                        .is_some_and(|c| wall.is_some_and(|w| c.has_subtype(w)))
            })
            .collect()
    }

    fn idle_non_walls(&self, p: PlayerId) -> Vec<ObjId> {
        let idle = self.idle_creatures(p);
        self.non_walls_of(p)
            .into_iter()
            .filter(|id| idle.contains(id))
            .collect()
    }

    /// Those of `ids` their controller has controlled since the turn began.
    fn long_controlled(&self, mut ids: Vec<ObjId>) -> Vec<ObjId> {
        ids.retain(|id| self.objects[*id].controlled_since_turn_start);
        ids
    }

    fn demand_attack(&mut self, creature: Option<ObjId>, player: PlayerId, by: PlayerId) {
        self.attack_demands.push(AttackDemand {
            creature,
            group: DemandGroup::Theirs,
            player,
            aim: None,
            span: DemandSpan::ThisTurn,
            by,
            created: self.turn_number,
            started: None,
            those_of: None,
        });
    }

    /// `chooser` may choose another player or permanent for the attacking
    /// creature `id` to attack, not its controller or their permanents;
    /// restrictions, requirements and costs of attacking don't apply
    /// (Portal Mage's rulings), and it doesn't "attack" again.
    fn reselect_attacked(&mut self, chooser: PlayerId, id: ObjId) {
        let Some(now) = self
            .combat
            .as_ref()
            .and_then(|c| c.attacker(id))
            .map(|a| a.attacking)
        else {
            return;
        };
        let Some(controller) = self.objects.get(id).map(|o| o.controller) else {
            return;
        };
        let mut options = vec![Choice::Decline];
        for d in self.in_turn_order() {
            if d == controller {
                continue;
            }
            options.push(Choice::Target(Target::Player(d)));
            options.extend(
                self.planeswalkers_of(d)
                    .chain(self.attackable_battles(d))
                    .map(|o| Choice::Target(Target::Object(o))),
            );
        }
        options.retain(|c| *c != Choice::Target(now));
        if options.len() < 2 {
            return;
        }
        let k = self.choose_mid(chooser, super::DecisionKind::ChooseCard, options.clone());
        if let Some(Choice::Target(at)) = options.get(k)
            && let Some(a) = self.combat.as_mut().and_then(|c| c.attacker_mut(id))
        {
            a.attacking = *at;
            self.combat_bump();
        }
    }
}
