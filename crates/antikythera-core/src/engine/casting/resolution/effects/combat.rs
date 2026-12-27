//! Tapping and untapping as an effect resolves, and effects on combat:
//! who must or can't attack or block, and permanents put onto the battlefield
//! attacking or blocking.

use super::on_battlefield;
use crate::card::{
    DemandAim, DemandSpan, DemandWho, Effect, Keyword, KeywordSet, Modification, Recipient,
};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::state::{Duration, GameState, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::Tap`.
    pub(in crate::engine::casting) fn tap_effect(&mut self, ctx: &mut EffectCtx, to: Recipient) {
        let mut any = false;
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                let was = self.objects[id].tapped;
                self.tap_by(id, ctx.controller);
                // "creatures tapped this way" (Suppression Ray):
                // only those this tapped, not those already
                // tapped (its ruling; CR 608.2c).
                if !was && self.objects[id].tapped {
                    self.note_tapped_for_cost(id);
                    any = true;
                }
            }
        }
        // "You may tap this creature. If you do, ...": not if it was
        // tapped already or is gone (CR 608.2c, 701.26a).
        if !any {
            ctx.nothing_done();
        }
    }

    /// `Effect::TapOrUntap`.
    pub(in crate::engine::casting) fn tap_or_untap_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
    ) {
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                // Accept taps, Decline untaps; asked as the source's
                // choice.
                let def = self
                    .objects
                    .get(ctx.source)
                    .map(|o| o.def)
                    .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
                    .unwrap_or(self.objects[id].def);
                let k = self.choose_mid(
                    ctx.controller,
                    DecisionKind::YouMay { def },
                    vec![Choice::Accept, Choice::Decline],
                );
                if k == 0 {
                    self.tap_by(id, ctx.controller);
                } else {
                    self.untap(id);
                }
            }
        }
    }

    /// `Effect::Untap`.
    pub(in crate::engine::casting) fn untap_effect(&mut self, ctx: &EffectCtx, to: Recipient) {
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                self.untap(id);
            }
        }
    }

    /// `Effect::RemoveFromCombat`.
    pub(in crate::engine::casting) fn remove_from_combat_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
    ) {
        // CR 506.4.
        for t in self.recipients(ctx, what) {
            if let Some(id) = on_battlefield(self, t) {
                self.remove_from_combat(id);
                self.stop_being_attacked(id);
                self.bump();
            }
        }
    }

    /// `Effect::BecomeBlocked`.
    pub(in crate::engine::casting) fn become_blocked_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
    ) {
        for t in self.recipients(ctx, what) {
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            // CR 702.22i: the whole band becomes blocked.
            let mut newly: SmallVec<[ObjId; 4]> = SmallVec::new();
            if let Some(c) = self.combat.as_mut() {
                for id in c.with_band(id) {
                    if let Some(a) = c.attacker_mut(id)
                        && !std::mem::replace(&mut a.blocked, true)
                    {
                        newly.push(id);
                    }
                }
            }
            if !newly.is_empty() {
                self.bump();
            }
            for attacker in newly {
                self.emit(Event::Blocked { attacker });
            }
        }
    }

    /// `Effect::BlocksIfAble`.
    pub(in crate::engine::casting) fn blocks_if_able_effect(
        &mut self,
        ctx: &EffectCtx,
        blocker: Recipient,
        attacker: Recipient,
    ) {
        let attackers: SmallVec<[ObjId; 2]> = self
            .recipients(ctx, attacker)
            .into_iter()
            .filter_map(|t| on_battlefield(self, t))
            .collect();
        // "blocks it this combat if able": not in a later combat phase.
        let combat = self.lasting == Some(crate::card::Lasting::EndOfCombat);
        for t in self.recipients(ctx, blocker) {
            if let Some(b) = on_battlefield(self, t) {
                for a in &attackers {
                    self.block_demands.push((b, *a, combat));
                }
            }
        }
    }

    /// `Effect::AssignsNoCombatDamage`.
    pub(in crate::engine::casting) fn assigns_no_combat_damage_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        combat: bool,
    ) {
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                self.no_combat_damage.push((id, combat));
            }
        }
    }

    /// `Effect::CantBlockThis`.
    pub(in crate::engine::casting) fn cant_block_this_effect(
        &mut self,
        ctx: &EffectCtx,
        blocker: Recipient,
        attacker: Recipient,
    ) {
        let attackers: SmallVec<[ObjId; 2]> = self
            .recipients(ctx, attacker)
            .into_iter()
            .filter_map(|t| on_battlefield(self, t))
            .collect();
        if let Some(group) = self.lasting_group(ctx, blocker) {
            for a in attackers {
                self.block_group_bans
                    .push((group.clone(), ctx.source, ctx.controller, a));
            }
            return;
        }
        for t in self.recipients(ctx, blocker) {
            if let Some(b) = on_battlefield(self, t) {
                for a in &attackers {
                    self.block_bans.push((b, *a));
                }
            }
        }
    }

    /// `Effect::SkipNextUntap`.
    pub(in crate::engine::casting) fn skip_next_untap_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        whose: crate::card::NextUntap,
    ) {
        let player = match whose {
            crate::card::NextUntap::Controllers => None,
            crate::card::NextUntap::Yours => Some(ctx.controller),
            crate::card::NextUntap::TargetPlayers(n) => match ctx.targets.get(usize::from(n)) {
                Some(Target::Player(p)) => Some(*p),
                _ => None,
            },
        };
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                if let Some(p) = player {
                    self.stays_tapped.push((id, p));
                } else {
                    self.objects[id].marks |= crate::state::OBJ_SKIP_UNTAP;
                }
            }
        }
        // "Creatures and lands target opponent controls", "lands you
        // control": a rule for the next untap step of each player
        // whose permanents the group names, so it holds what they
        // come to control before it too (CR 611.2c; Bontu's Last
        // Reckoning's ruling: "This includes lands that enter the
        // battlefield after this spell resolves.").
        if let Recipient::Group(group) = to {
            let mut players = ctx.targets.iter().filter_map(|t| match t {
                Target::Player(p) => Some(*p),
                Target::Object(_) => None,
            });
            let lock = |player| crate::state::UntapLock {
                player,
                group,
                source: ctx.source,
                controller: ctx.controller,
                targets: ctx.targets.clone(),
            };
            if let (Some(player), None) = (players.next(), players.next()) {
                self.untap_locks.push(lock(player));
            } else {
                for i in 0..self.num_players() {
                    let player = PlayerId(u8::try_from(i).unwrap_or(0));
                    if self.player(player).lost.is_none() {
                        self.untap_locks.push(lock(player));
                    }
                }
            }
        }
    }

    /// `Effect::Goad`.
    pub(in crate::engine::casting) fn goad_effect(&mut self, ctx: &EffectCtx, what: Recipient) {
        for t in self.recipients(ctx, what) {
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            // CR 701.15d: the same player goading it again has no effect.
            if self.goads.contains(&(id, ctx.controller)) {
                continue;
            }
            let d = Duration::UntilYourNextTurn(ctx.controller);
            let must = Modification::AddKeywords(KeywordSet::NONE.with(Keyword::MustAttack));
            self.effect_on(ctx, id, smallvec::smallvec![must], d);
            self.goads.push((id, ctx.controller));
        }
    }

    /// `Effect::AttackDemand`.
    pub(in crate::engine::casting) fn attack_demand_effect(
        &mut self,
        ctx: &EffectCtx,
        who: DemandWho,
        aim: DemandAim,
        span: DemandSpan,
    ) {
        use crate::card::{DemandAim, DemandWho};
        let a_player = aim == DemandAim::Player;
        let aim = match aim {
            DemandAim::Any | DemandAim::Player => None,
            DemandAim::You => Some(Target::Player(ctx.controller)),
            DemandAim::Opponent => Some(Target::Player(self.opponent(ctx.controller))),
            // A planeswalker gone from the battlefield can't be
            // attacked; the requirement then asks nothing.
            DemandAim::Source => Some(Target::Object(ctx.source)),
            DemandAim::Chosen => match ctx.chosen {
                crate::state::Chosen::Player(p) => Some(Target::Player(p)),
                // "Whenever this deals combat damage to a player, ...
                // attacks that player" (Silver Surfer).
                _ => match ctx.trigger_player {
                    Some(p) => Some(Target::Player(p)),
                    None => return,
                },
            },
        };
        let mut binds: Vec<(Option<ObjId>, PlayerId)> = Vec::new();
        match who {
            DemandWho::Creature(r) => {
                for t in self.recipients(ctx, r) {
                    if let Some(id) = on_battlefield(self, t) {
                        binds.push((Some(id), self.objects[id].controller));
                    }
                }
            }
            DemandWho::CreaturesOf(r) => {
                for t in self.recipients(ctx, r) {
                    if let Target::Player(p) = t {
                        binds.push((None, p));
                    }
                }
            }
            DemandWho::Opponents => {
                binds.push((None, self.opponent(ctx.controller)));
            }
            DemandWho::Everyone => binds.push((None, ctx.controller)),
        }
        for (creature, player) in binds {
            self.attack_demands.push(crate::state::AttackDemand {
                creature,
                group: if who == DemandWho::Everyone {
                    crate::state::DemandGroup::Everyones
                } else {
                    crate::state::DemandGroup::Theirs
                },
                player,
                aim,
                a_player,
                span,
                by: ctx.controller,
                created: self.turn_number,
                started: (span == DemandSpan::ThisCombat)
                    .then_some(u32::from(self.combats_this_turn)),
                those_of: None,
            });
        }
    }

    /// `Effect::CantAttackThisTurn`.
    pub(in crate::engine::casting) fn cant_attack_this_turn_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
    ) {
        // Peace in Our Time: nothing at all (CR 508.1c).
        for t in self.recipients(ctx, who) {
            // Any player, planeswalker or battle (`attack_banned`).
            if let Target::Player(p) = t
                && !self.attack_bans.contains(&(p, p))
            {
                self.attack_bans.push((p, p));
            }
        }
    }

    /// `Effect::CantAttackYouThisTurn`.
    pub(in crate::engine::casting) fn cant_attack_you_this_turn_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
    ) {
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                let pair = (p, ctx.controller);
                if !self.attack_bans.contains(&pair) {
                    self.attack_bans.push(pair);
                }
            }
        }
    }

    /// `Effect::ChooseBlocks`.
    pub(in crate::engine::casting) fn choose_blocks_effect(
        &mut self,
        ctx: &EffectCtx,
        combat_only: bool,
        must_block: bool,
    ) {
        self.combat_choosers.push(crate::state::CombatChooser {
            chooser: ctx.controller,
            combat: combat_only.then_some(self.combats_this_turn),
            attackers: false,
            must_block,
        });
    }

    /// `Effect::ChooseAttackers`.
    pub(in crate::engine::casting) fn choose_attackers_effect(&mut self, ctx: &EffectCtx) {
        self.combat_choosers.push(crate::state::CombatChooser {
            chooser: ctx.controller,
            combat: None,
            attackers: true,
            must_block: false,
        });
    }

    /// `Effect::AttackTaxUntilYourNextTurn`.
    pub(in crate::engine::casting) fn attack_tax_until_your_next_turn_effect(
        &mut self,
        ctx: &EffectCtx,
        generic: u32,
    ) {
        // Each such effect is a tax of its own (two Forbidding
        // Spirits ask {4} a creature). Looked for from now on:
        // counted for good, as for a gained "can't attack unless".
        self.attack_you_taxes.push((ctx.controller, generic));
        self.attack_rule_sources += 1;
    }

    /// `Effect::Exert`.
    pub(in crate::engine::casting) fn exert_effect(&mut self, ctx: &EffectCtx) {
        if self
            .objects
            .get(ctx.source)
            .is_some_and(|o| o.zone == Zone::Battlefield)
        {
            self.exerted.push((ctx.source, ctx.controller));
            self.note_exert(ctx.source);
        }
    }

    /// `Effect::CreatedBlock`, `Effect::EnteredBlock`.
    pub(in crate::engine::casting) fn created_block_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
        effect: &Effect,
    ) {
        let attackers: Vec<ObjId> = self
            .recipients(ctx, what)
            .into_iter()
            .filter_map(|t| match t {
                Target::Object(id) => Some(id),
                Target::Player(_) => None,
            })
            .collect();
        // "put ... onto the battlefield blocking that creature"
        // (Aetherplasm): the permanent just put there.
        let entered: SmallVec<[ObjId; 2]> = if matches!(effect, Effect::EnteredBlock { .. }) {
            ctx.created.into_iter().collect()
        } else {
            ctx.created_tokens.iter().copied().collect()
        };
        let tokens: Vec<ObjId> = entered
            .into_iter()
            .filter(|id| {
                // CR 506.3a, 506.3e-f: a creature, no battle, of the player
                // attacked.
                self.is_fighting_creature(*id) && self.objects[*id].controller != self.active_player
            })
            .collect();
        // The new blocking pairs, and the attackers that were unblocked.
        let mut pairs: SmallVec<[(ObjId, ObjId); 2]> = SmallVec::new();
        let mut newly: SmallVec<[ObjId; 1]> = SmallVec::new();
        if let Some(c) = self.combat.as_mut()
            && !tokens.is_empty()
        {
            // CR 702.22h: the others in its band become blocked by the same
            // creature.
            let mut all: SmallVec<[ObjId; 4]> = SmallVec::new();
            for a in attackers {
                all.extend(c.with_band(a));
            }
            for a in all {
                if let Some(at) = c.attackers.iter_mut().find(|x| x.id == a) {
                    for t in &tokens {
                        if !at.blockers.contains(t) {
                            at.blockers.push(*t);
                            pairs.push((*t, a));
                        }
                    }
                    if !std::mem::replace(&mut at.blocked, true) {
                        newly.push(a);
                    }
                }
            }
        }
        if !pairs.is_empty() || !newly.is_empty() {
            self.combat_bump();
        }
        // CR 509.3c-d: the attacker "becomes blocked by a creature" for
        // each, and "becomes blocked" if it wasn't already.
        for (blocker, attacker) in pairs {
            self.emit(Event::EnteredBlocking { blocker, attacker });
        }
        for attacker in newly {
            self.emit(Event::Blocked { attacker });
        }
    }

    /// `Effect::CreatedAttack`, `Effect::EnteredAttack`,
    /// `Effect::CreatedAttackOpponent`, `Effect::EnteredAttackOpponent`.
    pub(in crate::engine::casting) fn created_attack_effect(
        &mut self,
        ctx: &EffectCtx,
        effect: &Effect,
    ) {
        let Some(combat) = self.combat.as_ref() else {
            return;
        };
        // "that opponent" says what it attacks; otherwise its controller
        // chooses the player, planeswalker, or battle (CR 508.4), what the
        // source attacks first.
        let fixed = matches!(
            effect,
            Effect::CreatedAttackOpponent | Effect::EnteredAttackOpponent
        );
        let like = combat
            .attacker(ctx.source)
            .map(|a| a.attacking)
            .filter(|_| !fixed);
        let entered: Vec<ObjId> = if matches!(
            effect,
            Effect::EnteredAttack | Effect::EnteredAttackOpponent
        ) {
            ctx.created.into_iter().collect()
        } else {
            ctx.created_tokens.to_vec()
        };
        for id in entered {
            // CR 506.3a-b: nothing is chosen for one that won't be
            // attacking (Andúril on a creature an opponent controls, a
            // token copy of a land).
            if !self.is_fighting_creature(id) || self.objects[id].controller != self.active_player {
                continue;
            }
            let mut at = self.entering_default(like);
            if !fixed {
                at = self.choose_entering_defender(self.active_player, at);
            }
            self.enter_attacking(id, at);
        }
    }

    /// "Put this card from your hand onto the battlefield tapped and
    /// attacking" (Zareth San): not ninjutsu, so the player or planeswalker
    /// it attacks is chosen as it enters (CR 508.4), what the returned
    /// creature attacked offered first.
    pub(super) fn enter_attacking_anyone(&mut self, ctx: &mut EffectCtx) {
        let at = self
            .stack
            .last()
            .and_then(|ability| self.ninjutsu.iter().position(|(s, _)| s == ability))
            .map(|i| self.ninjutsu.remove(i).1);
        if !self.is_in(ctx.source, Zone::Hand) {
            return;
        }
        let at = at.or_else(|| {
            let other = self.players_in_game().find(|q| *q != ctx.controller);
            other.map(Target::Player)
        });
        let Some(at) = at else { return };
        let at = self.choose_entering_defender(ctx.controller, at);
        let new = self.put_onto_battlefield_with(
            ctx.source,
            ctx.controller,
            crate::engine::replace::Enter {
                tapped: true,
                counters: None,
                attacking_at: Some(at),
                ..crate::engine::replace::Enter::default()
            },
        );
        ctx.created = Some(new);
    }

    /// `Effect::EnterAttacking`.
    pub(in crate::engine::casting) fn enter_attacking_effect(&mut self, ctx: &mut EffectCtx) {
        // CR 702.49c: what the creature returned for this activation was
        // attacking (the ability is still on the stack as it resolves).
        let at = self
            .stack
            .last()
            .and_then(|ability| self.ninjutsu.iter().position(|(s, _)| s == ability))
            .map(|i| self.ninjutsu.remove(i).1);
        // CR 702.49: the card enters only if it's still in the hand.
        let Some(o) = self.objects.get(ctx.source) else {
            return;
        };
        if o.zone != Zone::Hand {
            return;
        }
        let new = self.put_onto_battlefield_with(
            ctx.source,
            ctx.controller,
            crate::engine::replace::Enter {
                tapped: true,
                counters: None,
                attacking_at: at,
                ..crate::engine::replace::Enter::default()
            },
        );
        ctx.created = Some(new);
    }
}
