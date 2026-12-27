//! The procedures about seats at the table, life totals compared, and the
//! command zone (`card/procedures.rs`).

use crate::card::{AbilityDef, Keyword, KeywordSet, Modification, Procedure, TriggerSpec};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, PlayerId};
use crate::state::{Duration, GameState, LossReason, Target, Zone};

impl GameState {
    #[allow(clippy::too_many_lines)] // one arm per procedure
    pub(super) fn seat_procedure(
        &mut self,
        ctx: &mut EffectCtx,
        what: Procedure,
        it: Option<ObjId>,
        named: Option<Target>,
    ) {
        use Procedure as P;
        let me = ctx.controller;
        match what {
            P::ThatMuchToOthers | P::FourToOthers => {
                // "It" is the creature that dealt the damage.
                let (from, n) = if what == P::ThatMuchToOthers {
                    (ctx.trigger_obj.unwrap_or(ctx.source), ctx.trigger_amount)
                } else {
                    (ctx.source, 4)
                };
                let others: Vec<PlayerId> = self
                    .players_in_game()
                    .filter(|p| *p != me && Some(*p) != ctx.trigger_player)
                    .collect();
                for p in others {
                    self.deal_damage(from, Target::Player(p), n, false);
                }
            }
            // CR 903.3: the game has no commanders and no command zone to
            // take one from. CR 103.1: with two players the turn order is
            // the same in both directions.
            P::CommanderToHand
            | P::CommandersToHand
            | P::CommanderCounter
            | P::ReverseTurnOrder => {}
            P::PermanentsPassed => {
                // With two players the next player is the same one in
                // either direction.
                let ids: Vec<ObjId> = self
                    .players_in_game()
                    .flat_map(|p| self.permanents_of(p))
                    .filter(|id| {
                        *id != ctx.source && self.characteristics(*id).is_some_and(|c| !c.is_land())
                    })
                    .collect();
                for id in ids {
                    let from = self.objects[id].controller;
                    let to = self.players_in_game().find(|p| *p != from);
                    if let Some(to) = to {
                        self.hand_over(ctx, id, to, Duration::Permanent);
                    }
                }
                self.cbump();
            }
            P::OnePassedEach => {
                let seats: Vec<PlayerId> = self.players_in_game().collect();
                let mut moves = Vec::new();
                for from in &seats {
                    let theirs: Vec<ObjId> = self
                        .permanents_of(*from)
                        .filter(|id| self.characteristics(*id).is_some_and(|c| !c.is_land()))
                        .collect();
                    if let Some(id) = self.pick_from(me, &theirs)
                        && let Some(to) = seats.iter().find(|p| *p != from)
                    {
                        moves.push((id, *to));
                    }
                }
                for (id, to) in moves {
                    self.hand_over(ctx, id, to, Duration::Permanent);
                }
                self.cbump();
            }
            P::DoubleItsX => {
                let spell = ctx.trigger_obj;
                if let Some(x) = self.x_values.iter_mut().find(|(s, _)| Some(*s) == spell) {
                    x.1 = x.1.saturating_mul(2);
                    // Its own "when you cast this spell" abilities still on
                    // the stack use the spell's X as they resolve (CR
                    // 107.3m; Unbound Flourishing's ruling).
                    for (s, n) in &mut self.x_values {
                        let of_spell = self
                            .objects
                            .get(*s)
                            .and_then(|o| o.ability.as_ref())
                            .is_some_and(|a| {
                                Some(a.source) == spell
                                    && matches!(self.pool.ability(a.ability),
                                        AbilityDef::Triggered(t)
                                            if t.trigger == TriggerSpec::CastThis)
                            });
                        if of_spell {
                            *n = n.saturating_mul(2);
                        }
                    }
                    self.cbump();
                }
            }
            P::RichestTakesThis => {
                // CR 608.2: if no one player has the most as it resolves,
                // the intervening "if" has already stopped it.
                if let [p] = self.richest()[..]
                    && self.is_in(ctx.source, Zone::Battlefield)
                {
                    self.hand_over(ctx, ctx.source, p, Duration::Permanent);
                    self.cbump();
                }
            }
            P::RichestWins => {
                if self
                    .objects
                    .get(ctx.source)
                    .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
                    .is_some_and(|o| o.counters(crate::card::CounterKind::Omen) > 0)
                {
                    return;
                }
                match self.richest()[..] {
                    [p] => self.win_game(p),
                    // CR 104.4c: the game is a draw, whoever can't lose.
                    _ => {
                        for p in &mut self.players {
                            p.lost.get_or_insert(LossReason::Effect);
                        }
                    }
                }
            }
            P::DrainCapped => {
                let Some(t) = named else { return };
                // What the gain may not exceed, before the damage.
                let cap = match t {
                    Target::Player(p) => self.player(p).life.max(0).unsigned_abs(),
                    Target::Object(id) => self.characteristics(id).map_or(0, |c| {
                        if c.is_creature() {
                            u32::try_from(c.toughness().max(0)).unwrap_or(0)
                        } else if c.types.contains(crate::card::CardType::Planeswalker) {
                            self.objects[id].counters(crate::card::CounterKind::Loyalty)
                        } else {
                            // A battle: no cap names it.
                            u32::MAX
                        }
                    }),
                };
                self.deal_damage(ctx.source, t, ctx.x, false);
                let dealt = self.this_way.as_ref().map_or(0, |log| log.damage);
                self.gain_life(me, dealt.min(cap));
            }
            P::AttackersDrawToo => {
                let cursed = ctx.trigger_player;
                self.draw_cards_by(me, 1);
                let others: Vec<PlayerId> = self
                    .players_in_game()
                    .filter(|p| {
                        *p != me
                            && self.combat.as_ref().is_some_and(|c| {
                                c.attackers.iter().any(|a| {
                                    Some(a.attacking) == cursed.map(Target::Player)
                                        && self
                                            .objects
                                            .get(a.id)
                                            .is_some_and(|o| o.controller == *p)
                                })
                            })
                    })
                    .collect();
                for p in others {
                    self.draw_cards_by(p, 1);
                }
            }
            P::TeamRummages => {
                if !self.player(me).hand.is_empty() && self.asks_may(me, ctx) {
                    for c in self.discard_picks(me, 1) {
                        self.discard_card(me, c);
                    }
                    self.draw_cards_by(me, 1);
                }
            }
            P::AttackerRummages => {
                let Some(p) = ctx.trigger_player else { return };
                if self.can_discard(p, 1) && self.asks_may(p, ctx) {
                    for c in self.discard_picks(p, 1) {
                        self.discard_card(p, c);
                    }
                    self.draw_cards_by(p, 1);
                }
            }
            P::AttackerBoosted => {
                let Some(p) = ctx.trigger_player else { return };
                let ids: Vec<ObjId> = self
                    .combat
                    .as_ref()
                    .map(|c| c.attackers.iter().map(|a| a.id).collect())
                    .unwrap_or_default();
                if let Some(id) = self.pick_from(p, &ids) {
                    self.effect_until_end_of_turn(
                        ctx,
                        id,
                        smallvec::smallvec![Modification::ModifyPt {
                            power: 2,
                            toughness: 0,
                        }],
                    );
                }
            }
            P::OthersAtThatPlayer => {
                let at = ctx.trigger_player.map(Target::Player);
                let ids: Vec<ObjId> = self
                    .combat
                    .iter()
                    .flat_map(|c| &c.attackers)
                    .filter(|a| Some(a.attacking) == at && a.id != ctx.source)
                    .map(|a| a.id)
                    .filter(|id| self.objects.get(*id).is_some_and(|o| o.controller == me))
                    .collect();
                for id in ids {
                    self.effect_until_end_of_turn(
                        ctx,
                        id,
                        smallvec::smallvec![Modification::ModifyPt {
                            power: 2,
                            toughness: 0,
                        }],
                    );
                }
            }
            P::FirstStrikeAtThatPlayer => {
                if let Some(id) = it {
                    self.effect_until_end_of_turn(
                        ctx,
                        id,
                        smallvec::smallvec![Modification::AddKeywords(KeywordSet::of([
                            Keyword::FirstStrike
                        ]))],
                    );
                }
            }
            P::ThrowSacrificed => {
                // As it last existed on the battlefield (CR 608.2h).
                let Some((c, _)) = self.sacrificed_last() else {
                    return;
                };
                let x = u32::try_from(c.power.max(0)).unwrap_or(0);
                let hamster = self
                    .pool
                    .subtype_lookup("Hamster")
                    .is_some_and(|s| c.has_subtype(s));
                if let Some(t) = named {
                    self.deal_damage(ctx.source, t, x, false);
                }
                if hamster {
                    self.draw_cards_by(me, x as usize);
                }
            }
            P::CopiesAtOthers => {
                // Another opponent would be a third player.
                debug_assert!(self.players.len() == 2, "written for two players");
            }
            P::EvadesRichest => {
                let most = self.richest();
                let chosen = if let [p] = most[..] {
                    p
                } else {
                    let options = most
                        .iter()
                        .map(|p| Choice::Target(Target::Player(*p)))
                        .collect();
                    let def = self.source_def(ctx);
                    let k = self.choose_mid(me, DecisionKind::ChooseOption { def }, options);
                    most[k]
                };
                // Whoever controls the creature now: either may change
                // hands before blockers are declared.
                if let Some(id) = it {
                    self.player_block_bans.push((id, chosen));
                }
            }
            _ => unreachable!("not one of these: {what:?}"),
        }
    }

    /// The players with the most life or tied for it.
    fn richest(&self) -> Vec<PlayerId> {
        let most = self.players_in_game().map(|p| self.player(p).life).max();
        self.players_in_game()
            .filter(|p| Some(self.player(*p).life) == most)
            .collect()
    }
}
