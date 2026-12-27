//! Procedures of single Modern-legal cards with no closer family: counters
//! anywhere, blocks changed by an effect, permanents given up for a new one.

use super::{
    Choice, CounterKind, EffectCtx, Event, ObjId, PlayerId, Procedure, Target, Zone,
    instant_or_sorcery,
};
use crate::card::{Keyword, KeywordSet, Modification};
use crate::engine::objects::PlayerCounter;
use crate::state::{BlockRecord, GameState, PlayerRuleEffect};

impl GameState {
    /// The procedures of this module: `named` are the objects and players
    /// `who` names.
    #[allow(clippy::too_many_lines)]
    pub(super) fn tail_procedure(
        &mut self,
        ctx: &mut EffectCtx,
        what: Procedure,
        named: &[Target],
    ) {
        use Procedure as P;
        let me = ctx.controller;
        let first = named.iter().find_map(|t| match t {
            Target::Object(id) => Some(*id),
            Target::Player(_) => None,
        });
        match what {
            P::ExposeOpponents => {
                self.player_rules.push(PlayerRuleEffect {
                    player: me,
                    kind: crate::card::PlayerRuleKind::ExposeToYou,
                    source: None,
                });
                self.bump();
            }
            P::OpponentReturnsTwo => {
                // CR 101.4: with several opponents the engine takes the next
                // in turn order as "an opponent".
                let p = self.next_player_in_game(me);
                let nonland = self.permanents_that(|c| !c.is_land());
                let theirs: Vec<ObjId> = nonland
                    .into_iter()
                    .filter(|id| self.objects[*id].controller == p)
                    .collect();
                let chosen = self.pick_any(p, theirs, 2);
                self.move_all(chosen, Zone::Hand);
            }
            P::TwoTimeCountersOff => {
                for id in self.with_time_counters() {
                    if self.is_in(id, Zone::Battlefield) {
                        self.remove_counters(id, CounterKind::Time, 2);
                    } else {
                        self.remove_exiled_counters(id, CounterKind::Time, 2);
                    }
                }
            }
            P::TwoTimeCountersOn => {
                let all = self.with_time_counters();
                let together = self.begin_together(all.len());
                for id in all {
                    if self.is_in(id, Zone::Battlefield) {
                        self.add_counters(id, CounterKind::Time, 2);
                    } else if let Some(o) = self.objects.get_mut(id) {
                        o.add_counters(CounterKind::Time, 2);
                    }
                }
                self.end_together(together);
                self.bump();
            }
            P::MayRemoveCounter => match named.first() {
                Some(Target::Object(id)) if self.is_in(*id, Zone::Battlefield) => {
                    let kinds = self.counter_kinds_on(&[*id]);
                    if let Some(k) = self.pick_kind(ctx, &kinds, "remove", true) {
                        self.remove_counters(*id, k, 1);
                    }
                }
                Some(Target::Player(p)) => self.may_remove_player_counter(ctx, *p),
                _ => {}
            },
            P::UntapThoseCreatures => {
                for t in named {
                    if let Target::Object(id) = t {
                        self.untap(*id);
                    }
                }
            }
            P::TapThoseItBlocked => {
                // "each creature that was blocked by one of those creatures
                // this turn": whether or not they are still there.
                for id in self.creatures() {
                    if self
                        .blocks_this_turn
                        .iter()
                        .any(|b| b.attacker == id && ctx.trigger_obj == Some(b.blocker))
                    {
                        self.tap(id);
                        self.objects[id].marks |= crate::state::OBJ_SKIP_UNTAP;
                    }
                }
            }
            P::SacrificeForTopCard => self.sacrifice_for_top_card(named),
            P::CombatAfterMain => {
                // CR 500.8, 505.6a: only during your main phase, and then
                // no main phase follows. A new anchor either way: "that
                // combat" is never an earlier one's.
                self.late_combat_count += 1;
                if self.step.is_main() && self.active_player == me {
                    self.extra_phases
                        .insert(0, crate::turn::Step::BeginningOfCombat);
                    let anchor = crate::state::late_combat_anchor(self.late_combat_count);
                    self.late_combats_queued
                        .push((self.extra_phases.len() - 1, anchor));
                }
            }
            P::CounterIfFought => {
                let host = self
                    .objects
                    .get(ctx.source)
                    .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
                    .and_then(|o| o.attached_to);
                let Some(id) = host.filter(|id| self.is_in(*id, Zone::Battlefield)) else {
                    return;
                };
                if self.fought_since_upkeep.contains(&(me, id)) {
                    self.add_counters(id, CounterKind::PlusOnePlusOne, 1);
                } else {
                    self.remove_counters(id, CounterKind::PlusOnePlusOne, 1);
                }
            }
            P::LegendsProtected => {
                let Some(Target::Object(id)) = ctx.targets.first().copied() else {
                    return;
                };
                let Some(colors) = self.characteristics_or_lki(id).map(|c| c.colors) else {
                    return;
                };
                let mut protection = KeywordSet::NONE;
                for c in colors.iter() {
                    protection = protection.with(Keyword::protection_from(c));
                }
                // CR 611.2c: those there as the ability resolves.
                let legends = self.permanents_that(|c| {
                    c.is_creature() && c.supertypes.contains(crate::card::Supertype::Legendary)
                });
                for id in legends {
                    if self.objects[id].controller == me {
                        self.effect_on(
                            ctx,
                            id,
                            smallvec::smallvec![Modification::AddKeywords(protection)],
                            crate::state::Duration::UntilEndOfTurn,
                        );
                    }
                }
            }
            P::ReturnExiledNosferatu => {
                let mut found = Vec::new();
                for p in self.in_turn_order() {
                    found.extend(self.player(p).exile.iter().copied().filter(|id| {
                        let o = &self.objects[*id];
                        o.marks & crate::state::OBJ_FACE_DOWN_EXILE == 0
                            && self.obj_name(o) == "Sengir Nosferatu"
                    }));
                }
                if let Some(c) = self.pick_from(me, &found) {
                    let owner = self.objects[c].owner;
                    self.enter_all(vec![(c, owner)], false);
                }
            }
            P::PassesAlong => {
                let player = named.iter().find_map(|t| match t {
                    Target::Player(p) => Some(*p),
                    Target::Object(_) => None,
                });
                let (Some(p), true) = (player, self.is_in(ctx.source, Zone::Battlefield)) else {
                    return;
                };
                self.hand_over(ctx, ctx.source, p, crate::state::Duration::Permanent);
                self.untap(ctx.source);
                let was = self.effect_controller.replace(p);
                self.add_counters(ctx.source, CounterKind::PlusOnePlusOne, 1);
                self.effect_controller = was;
                self.effect_on(
                    ctx,
                    ctx.source,
                    smallvec::smallvec![Modification::AddKeywords(KeywordSet::of([
                        Keyword::Haste
                    ]))],
                    crate::state::Duration::UntilEndOfTurn,
                );
            }
            P::BlocksAnother => {
                if let Some(id) = first {
                    self.blocks_another(me, id);
                }
            }
            _ => unreachable!("not one of these: {what:?}"),
        }
    }

    /// Every permanent with a time counter on it, then every suspended card.
    fn with_time_counters(&self) -> Vec<ObjId> {
        let mut out: Vec<ObjId> = self
            .battlefield
            .iter()
            .copied()
            .filter(|id| self.objects[*id].counters(CounterKind::Time) > 0)
            .collect();
        for p in self.in_turn_order() {
            out.extend(
                self.player(p)
                    .exile
                    .iter()
                    .copied()
                    .filter(|id| self.is_suspended(&self.objects[*id])),
            );
        }
        out
    }

    /// "you may remove a counter from ... opponent" (CR 122.1): of a kind
    /// the controller of the ability chooses.
    fn may_remove_player_counter(&mut self, ctx: &EffectCtx, p: PlayerId) {
        let kinds: Vec<PlayerCounter> = self.player_counters(p).iter().map(|(k, _)| *k).collect();
        if kinds.is_empty() {
            return;
        }
        let mut options: Vec<Choice> = (0..kinds.len()).map(Choice::Mode).collect();
        options.push(Choice::Done);
        let mut labels: Vec<String> = kinds
            .iter()
            .map(|k| {
                match k {
                    PlayerCounter::Poison => "remove a poison counter",
                    PlayerCounter::Energy => "remove an energy counter",
                    PlayerCounter::Rad => "remove a rad counter",
                }
                .to_string()
            })
            .collect();
        labels.push(String::new());
        let def = self.source_def(ctx);
        let i = self.choose_mid_labeled(
            ctx.controller,
            super::DecisionKind::ChooseOption { def },
            options,
            labels,
        );
        if let Some(k) = kinds.get(i) {
            self.remove_player_counters(p, *k, 1);
        }
    }

    /// Vaevictis Asmadi, the Dire: the controllers of `named` sacrifice
    /// them, and each who did reveals the top card of their library and
    /// puts it onto the battlefield if it's a permanent card.
    fn sacrifice_for_top_card(&mut self, named: &[Target]) {
        let there: Vec<(ObjId, PlayerId)> = named
            .iter()
            .filter_map(|t| match t {
                Target::Object(id) => self
                    .objects
                    .get(*id)
                    .filter(|o| o.zone == Zone::Battlefield)
                    .map(|o| (*id, o.controller)),
                Target::Player(_) => None,
            })
            .collect();
        let ids: Vec<ObjId> = there.iter().map(|(id, _)| *id).collect();
        self.sacrifice_all(&ids);
        let gave: Vec<PlayerId> = there
            .iter()
            .filter(|(id, _)| !self.is_in(*id, Zone::Battlefield))
            .map(|(_, p)| *p)
            .collect();
        let mut entering = Vec::new();
        for p in self.in_turn_order() {
            if !gave.contains(&p) {
                continue;
            }
            for c in self.reveal_top_of(p, 1) {
                if !instant_or_sorcery(self.card_chars(c).types) {
                    entering.push((c, p));
                }
            }
        }
        self.enter_all(entering, false);
    }

    /// Balduvian Warlord: `id` stops blocking, and blocks an attacking
    /// creature `chooser` picks. An attacker no other creature has blocked
    /// this combat becomes unblocked (CR 509.1h is what this overrides).
    fn blocks_another(&mut self, chooser: PlayerId, id: ObjId) {
        let combat = self.combats_this_turn;
        let was: Vec<ObjId> = self
            .combat
            .iter()
            .flat_map(|c| &c.attackers)
            .filter(|a| a.blockers.contains(&id))
            .map(|a| a.id)
            .collect();
        self.remove_from_combat(id);
        for a in was {
            let by_another = self
                .blocks_this_turn
                .iter()
                .any(|b| b.combat == combat && b.attacker == a && b.blocker != id);
            if let Some(at) = self.combat.as_mut().and_then(|c| c.attacker_mut(a))
                && !by_another
                && at.blockers.is_empty()
            {
                at.blocked = false;
            }
        }
        self.combat_bump();
        let attackers: Vec<ObjId> = self
            .combat
            .iter()
            .flat_map(|c| &c.attackers)
            .map(|a| a.id)
            .collect();
        let Some(attacker) = self.pick_from(chooser, &attackers) else {
            return;
        };
        let mut newly = false;
        if let Some(c) = self.combat.as_mut() {
            c.left.retain(|x| *x != id);
            if let Some(at) = c.attacker_mut(attacker) {
                at.blockers.push(id);
                newly = !std::mem::replace(&mut at.blocked, true);
            }
        }
        self.combat_bump();
        if let (Some(blocker_c), Some(attacker_c)) =
            (self.characteristics(id), self.characteristics(attacker))
        {
            self.blocks_this_turn.push(BlockRecord {
                blocker: id,
                attacker,
                combat,
                blocker_c,
                attacker_c,
            });
        }
        self.note_fought(id);
        self.first_block_event = true;
        self.emit(Event::Block {
            blocker: id,
            attacker,
        });
        self.first_block_event = false;
        if newly {
            self.emit(Event::Blocked { attacker });
        }
    }
}
