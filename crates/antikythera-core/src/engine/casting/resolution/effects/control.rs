//! Effects that change who controls a permanent, or a player's turn, as
//! they resolve.

use super::on_battlefield;
use crate::card::{Modification, Recipient};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::state::{Affected, ContinuousEffect, Duration, GameState, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::GainControl`.
    pub(in crate::engine::casting) fn gain_control_effect(
        &mut self,
        ctx: &EffectCtx,
        of: Recipient,
        forever: bool,
    ) {
        let duration = if forever {
            Duration::Permanent
        } else {
            Duration::UntilEndOfTurn
        };
        for t in self.recipients(ctx, of) {
            // "Gain control of target spell." (Aethersnatch): the
            // spell's controller changes; a permanent spell enters
            // under its new controller's control (CR 608.3a).
            if let Target::Object(t) = t
                && self
                    .objects
                    .get(t)
                    .is_some_and(|o| o.zone == Zone::Stack && o.controller != ctx.controller)
            {
                self.note_caster(t);
                let o = &mut self.objects[t];
                let from = o.controller;
                o.controller = ctx.controller;
                // CR 702.62a: haste "until you lose control of the spell".
                if o.alt == crate::state::AltCast::Suspend {
                    o.alt = crate::state::AltCast::Free;
                }
                self.cbump();
                self.emit(Event::ControlChanged {
                    obj: t,
                    from,
                    to: ctx.controller,
                });
                continue;
            }
            if let Some(id) = on_battlefield(self, t) {
                let was = self.objects[id].controller;
                if let Some(log) = self.this_way.as_mut() {
                    log.control_was.push((id, was));
                }
                self.effect_on(
                    ctx,
                    id,
                    smallvec::smallvec![Modification::Control],
                    duration,
                );
                self.control_effects += 1;
            }
        }
        // Later effects of the same spell ("untap it") see the new
        // controller.
        self.sync_control();
    }

    /// `Effect::ScrambleControl`.
    pub(in crate::engine::casting) fn scramble_control_effect(
        &mut self,
        ctx: &EffectCtx,
        of: Recipient,
    ) {
        // Scrambleverse (CR 613.1b): a random player gains control of
        // each, then each untaps.
        let players: Vec<PlayerId> = self.players_in_game().collect();
        if players.is_empty() {
            return;
        }
        let ids: Vec<ObjId> = self
            .recipients(ctx, of)
            .into_iter()
            .filter_map(|t| on_battlefield(self, t))
            .collect();
        let mut given = false;
        for id in &ids {
            let p = players[rand::Rng::random_range(&mut self.rng, 0..players.len())];
            given |= self.control_for_good(ctx, *id, p);
        }
        if given {
            self.cbump();
            self.sync_control();
        }
        for id in ids {
            if self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
            {
                self.untap(id);
            }
        }
    }

    /// `Effect::ExchangeControl`.
    pub(in crate::engine::casting) fn exchange_control_effect(
        &mut self,
        ctx: &mut EffectCtx,
        a: Recipient,
        b: Option<Recipient>,
    ) {
        let mut objs: SmallVec<[ObjId; 2]> = SmallVec::new();
        for r in std::iter::once(a).chain(b) {
            for t in self.recipients(ctx, r) {
                // CR 701.12a: if the whole exchange can't be
                // completed, none of it happens.
                let Some(id) = on_battlefield(self, t) else {
                    ctx.did = false;
                    return;
                };
                objs.push(id);
            }
        }
        let [x, y] = objs[..] else {
            ctx.did = false;
            return;
        };
        let (cx, cy) = (self.objects[x].controller, self.objects[y].controller);
        // CR 701.12b: the same controller: nothing happens.
        if cx == cy {
            ctx.did = false;
            return;
        }
        // "If you do, ..." (Volatile Stormdrake): the exchange
        // happened.
        ctx.did = true;
        for (id, to) in [(x, cy), (y, cx)] {
            self.control_for_good(ctx, id, to);
        }
        self.cbump();
        self.sync_control();
    }

    /// `Effect::ControlPlayer`.
    pub(in crate::engine::casting) fn control_player_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
        combat_only: bool,
        then_extra: bool,
    ) {
        let Some(p) = self.recipients(ctx, who).into_iter().find_map(|t| match t {
            Target::Player(p) if self.player(p).lost.is_none() => Some(p),
            _ => None,
        }) else {
            return;
        };
        // CR 723.1a: the latest effect for that player's next turn
        // is the one that works.
        self.player_control
            .retain(|c| !(c.controlled == p && c.turn.is_none()));
        self.player_control.push(crate::state::PlayerControl {
            controller: ctx.controller,
            controlled: p,
            combat_only,
            turn: None,
            combat: 0,
        });
        // "After that turn, that player takes an extra turn.": one
        // for each such effect, whichever controls the turn.
        if then_extra {
            self.extra_after_next.push((p, None));
        }
    }

    /// `Effect::GiveControl`.
    pub(in crate::engine::casting) fn give_control_effect(
        &mut self,
        ctx: &mut EffectCtx,
        of: Recipient,
        to: Recipient,
        to_owners: bool,
    ) {
        ctx.did = false;
        let players: Vec<PlayerId> = self
            .recipients(ctx, to)
            .into_iter()
            .filter_map(|t| match t {
                Target::Player(p) if self.player(p).lost.is_none() => Some(p),
                _ => None,
            })
            .collect();
        let Some(&first) = players.first() else {
            return;
        };
        // "If two or more players are tied for lowest life total,
        // you choose one of them, and that player gains control"
        // (Loxodon Peacekeeper).
        let first = if !to_owners
            && players.len() > 1
            && matches!(
                to,
                Recipient::PlayersWhere {
                    test: crate::card::PlayerTest::LowestLife,
                    ..
                }
            ) {
            let def = self.source_def(ctx);
            let options: Vec<Choice> = players
                .iter()
                .map(|q| Choice::Target(Target::Player(*q)))
                .collect();
            let k = self.choose_mid(ctx.controller, DecisionKind::ChooseOption { def }, options);
            players.get(k).copied().unwrap_or(first)
        } else {
            first
        };
        let mut given = false;
        let mut gained: Vec<ObjId> = Vec::new();
        for t in self.recipients(ctx, of) {
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            // CR 613.1b: "each player gains control of all
            // permanents they own": each to its owner.
            let p = if to_owners {
                let owner = self.objects[id].owner;
                if !players.contains(&owner) {
                    continue;
                }
                owner
            } else {
                first
            };
            if self.objects[id].controller != p {
                gained.push(id);
            }
            given |= self.control_for_good(ctx, id, p);
        }
        let changed = !gained.is_empty();
        if given {
            self.cbump();
            self.sync_control();
        }
        // "Draw a card for each one they gained control of this
        // way." (Coveted Falcon): the permanents given, as a group
        // (`CountExpr::ThoseObjects`).
        if let Some(log) = self.this_way.as_mut() {
            log.group = gained;
        }
        // "If they do, you draw a card.": whether it changed hands.
        ctx.did = changed;
    }

    /// `p` gains control of `id` with no duration (`sync_control` after).
    /// Also when `p` controls it already: the new effect outlasts the one
    /// that gave them control until end of turn (Bazaar Trader's ruling, CR
    /// 613.7). Only with no control effect at all in the game is there
    /// nothing to outlast; then it returns `false` and makes none.
    fn control_for_good(&mut self, ctx: &EffectCtx, id: ObjId, p: PlayerId) -> bool {
        if self.objects[id].controller == p
            && self.control_sources == 0
            && self.control_effects == 0
        {
            return false;
        }
        // An older one like it never decides again: dropped, so that a
        // repeated "each player gains control of all permanents they own"
        // doesn't pile them up.
        let before = self.effects.len();
        self.effects.retain(|e| {
            !(e.duration == Duration::Permanent
                && matches!(e.parts[..], [Modification::Control])
                && matches!(&e.affected, Affected::Objects(set) if set[..] == [id]))
        });
        let dropped = u32::try_from(before - self.effects.len()).unwrap_or(0);
        self.control_effects = self.control_effects.saturating_sub(dropped) + 1;
        let timestamp = self.tick();
        self.effects.push(ContinuousEffect {
            source: Some(ctx.source),
            controller: p,
            timestamp,
            duration: Duration::Permanent,
            affected: Affected::Objects(smallvec::smallvec![id]),
            parts: smallvec::smallvec![Modification::Control],
        });
        true
    }
}
