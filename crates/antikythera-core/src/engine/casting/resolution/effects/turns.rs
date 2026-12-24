//! Effects on the turn structure and the rules of the game as they resolve:
//! extra and skipped turns, phases and steps, rule-changing effects, and
//! replacement effects created on resolution.

use crate::card::{Num, PlayerRuleKind, Recipient, ReplacementAbility, RuleKind, SkipWhat};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::ids::ObjId;
use crate::state::{Duration, GameState, ObjKind, RuleEffect, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::CreateReplacementNext`.
    pub(in crate::engine::casting) fn create_replacement_next_effect(
        &mut self,
        ctx: &mut EffectCtx,
        r: &ReplacementAbility,
    ) {
        let before = self.replacements.len();
        self.create_replacement(ctx, r);
        // "Choose target nonlegendary creature. ... they enter as
        // copies of the chosen creature.": the target, as it is now.
        let chosen = (r.replacement == crate::card::Replacement::EnterAsCopyOfChosen)
            .then(|| {
                ctx.targets
                    .first()
                    .copied()
                    .filter(|_| ctx.legal.first().copied().unwrap_or(false))
            })
            .flatten();
        if let Some(e) = self.replacements.get_mut(before) {
            e.next_batch = true;
            e.remaining = 1;
            if chosen.is_some() {
                e.redirect = chosen;
            }
        }
    }

    /// `Effect::PlayerRule`.
    pub(in crate::engine::casting) fn player_rule_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        kind: PlayerRuleKind,
    ) {
        for t in self.recipients(ctx, who) {
            // "that player or that planeswalker's controller"
            // (Flames of the Blood Hand).
            let t = match t {
                Target::Object(id) if kind == crate::card::PlayerRuleKind::GainsNoLife => {
                    match self.objects.get(id) {
                        Some(o) => Target::Player(o.controller),
                        None => continue,
                    }
                }
                t => t,
            };
            if let Target::Player(p) = t {
                self.player_rules.push(crate::state::PlayerRuleEffect {
                    player: p,
                    kind,
                    source: (kind == crate::card::PlayerRuleKind::CantGetCountersWhileSource)
                        .then_some(ctx.source),
                });
            }
        }
        self.bump();
    }

    /// `Effect::Rule`.
    pub(in crate::engine::casting) fn rule_effect(&mut self, ctx: &mut EffectCtx, kind: RuleKind) {
        let duration = self.lasting_or(Duration::UntilEndOfTurn, ctx, ctx.source);
        self.rules.push(RuleEffect { kind, duration });
        self.bump();
    }

    /// `Effect::SkipNext`.
    pub(in crate::engine::casting) fn skip_next_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        what: SkipWhat,
    ) {
        let turns = match what {
            crate::card::SkipWhat::Turns(n) => self.eval_num(n, ctx),
            _ => 0,
        };
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            let ps = self.player_mut(p);
            match what {
                crate::card::SkipWhat::DrawStep => ps.skip_draw += 1,
                crate::card::SkipWhat::CombatPhase => ps.skip_combat += 1,
                crate::card::SkipWhat::CombatPhaseThisTurn => {
                    ps.skip_combat_this_turn += 1;
                }
                crate::card::SkipWhat::CreatureUntap
                | crate::card::SkipWhat::ControlledCreatureUntap => {
                    ps.skip_creature_untap = ps.skip_creature_untap.saturating_add(1);
                }
                crate::card::SkipWhat::UntapStep => {
                    ps.skip_untap = ps.skip_untap.saturating_add(1);
                }
                crate::card::SkipWhat::Turns(_) => {
                    ps.skip_turns = ps.skip_turns.saturating_add(turns);
                }
            }
        }
    }

    /// `Effect::ExtraTurns`.
    pub(in crate::engine::casting) fn extra_turns_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        n: Num,
        no_powerup: bool,
        unpreventable: bool,
    ) {
        // CR 500.7: the most recently created extra turn comes first,
        // so each goes on top of the stack of turns to come.
        let n = self.eval_num(n, ctx);
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                for _ in 0..n {
                    if no_powerup {
                        self.no_powerup_extra.push(self.extra_turns.len());
                    }
                    if unpreventable {
                        self.unpreventable_extra.push(self.extra_turns.len());
                    }
                    self.extra_turns.push(p);
                }
            }
        }
    }

    /// `Effect::AdditionalPhases`.
    pub(in crate::engine::casting) fn additional_phases_effect(&mut self, combats: u8, main: bool) {
        // CR 500.8: added directly after the current phase; phases
        // added later come before those added earlier.
        let mut added: SmallVec<[crate::turn::Step; 4]> = SmallVec::new();
        for _ in 0..combats {
            added.push(crate::turn::Step::BeginningOfCombat);
        }
        if main {
            added.push(crate::turn::Step::PostcombatMain);
        }
        self.extra_phases.splice(0..0, added);
    }

    /// `Effect::ExtraSteps`.
    pub(in crate::engine::casting) fn extra_steps_effect(
        &mut self,
        ctx: &mut EffectCtx,
        step: crate::turn::Step,
        n: Num,
        after_phase: bool,
    ) {
        // CR 500.8, 500.10: added directly after the current step or
        // phase, the most recently added first.
        let n = self.eval_num(n, ctx) as usize;
        let added = std::iter::repeat_n(step, n.min(64));
        if after_phase {
            self.extra_phases.splice(0..0, added);
        } else {
            self.extra_steps.splice(0..0, added);
        }
    }

    /// `Effect::ChooseSkipThisTurn`.
    pub(in crate::engine::casting) fn choose_skip_this_turn_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
    ) {
        // Fatespinner: the player's choice, as it resolves.
        let def = self
            .objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def));
        for t in self.recipients(ctx, who) {
            let (Target::Player(p), Some(def)) = (t, def) else {
                continue;
            };
            let k = self.choose_mid_labeled(
                p,
                DecisionKind::ChooseOption { def },
                vec![Choice::Mode(0), Choice::Mode(1), Choice::Mode(2)],
                vec![
                    "draw step".to_string(),
                    "main phase".to_string(),
                    "combat phase".to_string(),
                ],
            );
            self.player_mut(p).fate_skip |= match k {
                0 => crate::state::FATE_SKIP_DRAW,
                1 => crate::state::FATE_SKIP_MAIN,
                _ => crate::state::FATE_SKIP_COMBAT,
            };
        }
    }

    /// `Effect::LoyaltyAgain`.
    pub(in crate::engine::casting) fn loyalty_again_effect(&mut self, ctx: &mut EffectCtx) {
        // The Chain Veil (CR 606.3): each planeswalker the controller
        // controls now.
        let walkers: SmallVec<[ObjId; 4]> = self
            .permanents_of(ctx.controller)
            .filter(|id| {
                self.characteristics(*id)
                    .is_some_and(|c| c.is_planeswalker())
            })
            .collect();
        self.loyalty_again.extend(walkers);
    }

    /// `Effect::RestartGame`.
    pub(in crate::engine::casting) fn restart_game_effect(&mut self, ctx: &mut EffectCtx) {
        // CR 727: done once this resolution has finished
        // (`restart_game`). What stays in exile is chosen now: every
        // card linked to the source (CR 607.2a, 727.5), whether or not
        // the source is still on the battlefield; its non-Aura
        // permanent cards then enter, and the rest remain in exile
        // (Karn Liberated's rulings).
        let (keep, stay): (Vec<ObjId>, Vec<ObjId>) = self
            .exiled_with(ctx.source)
            .filter(|id| self.objects[*id].kind == ObjKind::Card)
            .partition(|id| {
                let d = self.pool.get(self.objects[*id].card);
                d.types.is_permanent_type() && !d.subtypes.iter().any(|t| t == "Aura")
            });
        self.restart = Some(Box::new(crate::state::Restart {
            by: ctx.controller,
            keep,
            stay,
        }));
    }

    /// `Effect::EndTurn`.
    pub(in crate::engine::casting) fn end_turn_effect(&mut self) {
        // CR 724.1a: triggered abilities not yet on the stack cease
        // to exist.
        self.pending_triggers.clear();
        // CR 724.1b: every object on the stack is exiled, the
        // resolving one included; an ability or a copy of a spell
        // ceases to exist.
        for id in self.stack.clone().into_iter().rev() {
            let o = &self.objects[id];
            if o.kind == ObjKind::Ability || o.cast.copy() {
                self.remove_from_game(id);
            } else {
                self.move_object(id, Zone::Exile, true);
            }
        }
        self.end_turn = true;
    }
}
