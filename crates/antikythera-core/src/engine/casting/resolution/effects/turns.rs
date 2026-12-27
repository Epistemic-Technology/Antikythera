//! Effects on the turn structure and the rules of the game as they resolve:
//! extra and skipped turns, phases and steps, rule-changing effects, and
//! replacement effects created on resolution.

use crate::card::{
    Affects, Num, PlayerRuleKind, Recipient, Replacement, ReplacementAbility, Replaces, RuleKind,
    SkipWhat,
};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, PlayerId};
use crate::state::{
    Duration, GameState, HeldCreatures, ObjKind, ReplacementEffect, RuleEffect, SkipPart, SkipSpan,
    StepSkip, Target, Zone,
};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::CreateReplacementNext`.
    pub(in crate::engine::casting) fn create_replacement_next_effect(
        &mut self,
        ctx: &EffectCtx,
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
        ctx: &EffectCtx,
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
    pub(in crate::engine::casting) fn rule_effect(&mut self, ctx: &EffectCtx, kind: RuleKind) {
        let duration = self.lasting_or(Duration::UntilEndOfTurn, ctx, ctx.source);
        self.rules.push(RuleEffect { kind, duration });
        self.bump();
    }

    /// `Effect::SkipNext`.
    pub(in crate::engine::casting) fn skip_next_effect(
        &mut self,
        ctx: &EffectCtx,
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
            let (part, span) = match what {
                crate::card::SkipWhat::DrawStep => (SkipPart::Draw, SkipSpan::Next),
                crate::card::SkipWhat::CombatPhase => (SkipPart::Combat, SkipSpan::Next),
                crate::card::SkipWhat::CombatPhaseThisTurn => {
                    (SkipPart::Combat, SkipSpan::NextThisTurn)
                }
                crate::card::SkipWhat::CombatsNextTurn => (SkipPart::Combat, SkipSpan::NextTurn),
                crate::card::SkipWhat::CreatureUntap => {
                    ps.creatures_held = HeldCreatures::All;
                    continue;
                }
                crate::card::SkipWhat::ControlledCreatureUntap => {
                    ps.creatures_held = ps.creatures_held.max(HeldCreatures::Own);
                    continue;
                }
                crate::card::SkipWhat::UntapStep => {
                    ps.skip_untap = ps.skip_untap.saturating_add(1);
                    continue;
                }
                // The extra turn this spell has just made, wherever in the
                // order it comes (CR 500.7), or skipped with it.
                crate::card::SkipWhat::UntapOfThatTurn => {
                    if self.extra_turns.last() == Some(&p) {
                        self.skip_untap_extra.push(self.extra_turns.len() - 1);
                    }
                    continue;
                }
                crate::card::SkipWhat::Turns(_) => {
                    ps.skip_turns = ps.skip_turns.saturating_add(turns);
                    continue;
                }
            };
            self.skip_part(ctx, p, part, span);
        }
    }

    /// Notes a step or phase `p` skips (`GameState::step_skips`).
    fn skip_part(&mut self, ctx: &EffectCtx, p: PlayerId, part: SkipPart, span: SkipSpan) {
        let def = self
            .objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def));
        debug_assert!(def.is_some(), "a skip effect without a source");
        if let Some(def) = def {
            self.step_skips.push(StepSkip {
                player: p,
                part,
                span,
                def,
            });
        }
    }

    /// `Effect::ExtraTurns`.
    pub(in crate::engine::casting) fn extra_turns_effect(
        &mut self,
        ctx: &EffectCtx,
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
    pub(in crate::engine::casting) fn additional_phases_effect(
        &mut self,
        combats: u8,
        main: bool,
        main_phase: bool,
    ) {
        // "After this main phase": there isn't one to follow in any other
        // phase (Full Throttle's and Seize the Day's rulings).
        if main_phase && !self.step.is_main() {
            return;
        }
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
        ctx: &EffectCtx,
        step: crate::turn::Step,
        n: Num,
        after_phase: bool,
        yours: bool,
    ) {
        // CR 500.10a: "you get" adds nothing to another player's turn.
        if yours && self.active_player != ctx.controller {
            return;
        }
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
        ctx: &EffectCtx,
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
            let part = match k {
                0 => SkipPart::Draw,
                1 => SkipPart::Main,
                _ => SkipPart::Combat,
            };
            self.skip_part(ctx, p, part, SkipSpan::ThisTurn);
        }
    }

    /// `Effect::LoyaltyAgain`.
    pub(in crate::engine::casting) fn loyalty_again_effect(&mut self, ctx: &EffectCtx) {
        // The Chain Veil (CR 606.3, 611.2c): it changes the rules of the
        // game, so a planeswalker its controller gets later in the turn is
        // covered too (its ruling).
        self.loyalty_again.push(ctx.controller);
    }

    /// `Effect::RestartGame`.
    pub(in crate::engine::casting) fn restart_game_effect(&mut self, ctx: &EffectCtx) {
        // CR 727: done once this resolution has finished
        // (`restart_game`). What stays in exile is chosen now: the
        // non-Aura permanent cards linked to the source (CR 607.2a,
        // 727.5), whether or not the source is still on the battlefield.
        // Any other card exiled with it goes into its owner's deck like
        // the rest (CR 727.2; Karn Liberated's ruling: "Only non-Aura
        // permanent cards ... will remain in exile").
        let keep: Vec<ObjId> = self
            .exiled_by(ctx.source, ctx.lent)
            .filter(|id| self.objects[*id].kind == ObjKind::Card)
            .filter(|id| {
                let d = self.pool.get(self.objects[*id].card);
                d.types.is_permanent_type() && !d.subtypes.iter().any(|t| t == "Aura")
            })
            .collect();
        self.restart = Some(Box::new(crate::state::Restart {
            by: ctx.controller,
            keep,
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

/// What only this family calls.
impl GameState {
    #[allow(clippy::too_many_lines)] // one case per way an effect is locked
    pub(in crate::engine::casting) fn create_replacement(
        &mut self,
        ctx: &EffectCtx,
        r: &crate::card::ReplacementAbility,
    ) {
        // "Until end of turn, if you tap a land you control for mana, it
        // produces {U} instead of any other type." (Deep Water).
        if let Replaces::TappedForMana { what, .. } = &r.replaces {
            self.turn_mana_shifts
                .push((ctx.controller, what.clone(), r.replacement));
            self.eot_mana_triggers += 1;
            self.mana_trigger_sources += 1;
            self.cbump();
            return;
        }
        // A group of targets: one effect per still-legal target, locked to
        // it, a divided shield holding that target's share (CR 601.2d).
        if let Replaces::Damage {
            to: Affects::Targets(first, count),
            ..
        }
        | Replaces::Damage {
            from: Some(Affects::Targets(first, count)),
            ..
        } = r.replaces
        {
            let first = usize::from(first);
            let end = ctx
                .targets
                .len()
                .min(first.saturating_add(usize::from(count)));
            for i in first..end {
                if !ctx.legal.get(i).copied().unwrap_or(false) {
                    continue;
                }
                let share = if count == u8::MAX && !ctx.division.is_empty() {
                    let n = ctx.division.get(i - first).copied().unwrap_or(0);
                    if n == 0 {
                        continue;
                    }
                    Some(n)
                } else {
                    None
                };
                self.store_replacement(ctx, r, Some(ctx.targets[i]), share);
            }
            return;
        }
        // "Prevent the next 1 damage that would be dealt to each creature
        // you control this turn." (Samite Censer-Bearer): a shield for each
        // permanent the group holds as it resolves, locked to it (CR
        // 615.7, 611.2c), not one shared by all of them. ("... to you
        // and/or permanents you control", Divine Deflection, is one.)
        if let Replaces::Damage {
            from: None,
            to: Affects::Objects(f),
            combat,
        } = &r.replaces
            && matches!(r.replacement, Replacement::PreventNext(_))
            && !f.enchanted
            && r.then.is_empty()
        {
            let locked: Vec<ObjId> = self
                .battlefield
                .iter()
                .copied()
                .filter(|id| self.filter_matches(f, *id, ctx.source, ctx.controller))
                .collect();
            let each = crate::card::ReplacementAbility {
                replaces: Replaces::Damage {
                    from: None,
                    to: Affects::Target(0),
                    combat: *combat,
                },
                ..r.clone()
            };
            for id in locked {
                self.store_replacement(ctx, &each, Some(Target::Object(id)), None);
            }
            return;
        }
        // "Prevent the next 1 damage that would be dealt to target creature
        // and each other creature that shares a color with it this turn."
        // (Wojek Apothecary): a shield for the target and one for each
        // object of the group as it resolves, each locked to it (CR 615.7,
        // 611.2c).
        if let Replaces::Damage {
            to: Affects::TargetAndGroup(t, g),
            ..
        } = r.replaces
        {
            for x in self.recipients(ctx, crate::card::Recipient::TargetAndGroup(t, g)) {
                self.store_replacement(ctx, r, Some(x), None);
            }
            return;
        }
        // "Prevent the next 1 damage that would be dealt to each creature
        // and each player this turn." (Kitsune Palliator): a shield for
        // each player, locked to them.
        if let Replaces::Damage {
            from: None,
            to: Affects::Players(who),
            combat,
        } = &r.replaces
            && matches!(r.replacement, Replacement::PreventNext(_))
            && r.then.is_empty()
        {
            let each = crate::card::ReplacementAbility {
                replaces: Replaces::Damage {
                    from: None,
                    to: Affects::Target(0),
                    combat: *combat,
                },
                ..r.clone()
            };
            let players: Vec<_> = self
                .players_in_game()
                .filter(|p| match who {
                    crate::card::Who::Any => true,
                    crate::card::Who::You => *p == ctx.controller,
                    crate::card::Who::Opponents => *p != ctx.controller,
                })
                .collect();
            for p in players {
                self.store_replacement(ctx, &each, Some(Target::Player(p)), None);
            }
            return;
        }
        // "If a creature dealt damage this way would die this turn" (CR
        // 608.2c): one effect locked to each permanent dealt damage so far.
        if let Replaces::Dies {
            to: Affects::DamagedThisWay | Affects::PermanentsDamagedThisWay,
        } = r.replaces
        {
            let damaged = self
                .this_way
                .as_ref()
                .map_or_else(Vec::new, |log| log.damaged.clone());
            for id in damaged {
                self.store_replacement(ctx, r, Some(Target::Object(id)), None);
            }
            return;
        }
        // "until your next turn, if a source would deal damage to that
        // player or a permanent that player controls" (Lightning, Army of
        // One): locked to the triggering player.
        if let Replaces::Damage {
            to: Affects::TriggerPlayerAnd,
            ..
        } = r.replaces
        {
            if let Some(p) = ctx.trigger_player {
                self.store_replacement(ctx, r, Some(Target::Player(p)), None);
            }
            return;
        }
        // The one target the effect is locked to (CR 608.2b: an illegal
        // target means that part of the spell does nothing).
        let target = match &r.replaces {
            Replaces::Damage {
                to: Affects::Target(i),
                ..
            }
            | Replaces::Damage {
                from: Some(Affects::Target(i) | Affects::OtherThanTarget(_, i)),
                ..
            }
            | Replaces::DamageToAndBy {
                what: Affects::Target(i),
                ..
            }
            | Replaces::Dies {
                to: Affects::Target(i),
            } => {
                if !ctx.legal.get(*i).copied().unwrap_or(false) {
                    return;
                }
                ctx.targets.get(*i).copied()
            }
            // "Until end of turn, if target player would draw a card"
            // (Plagiarize).
            Replaces::Draw {
                target: Some(crate::card::DRAW_THAT_PLAYER),
                ..
            } => match ctx.trigger_player {
                Some(p) => Some(Target::Player(p)),
                None => return,
            },
            Replaces::Draw {
                target: Some(i), ..
            } => {
                let i = usize::from(*i);
                if !ctx.legal.get(i).copied().unwrap_or(false) {
                    return;
                }
                ctx.targets.get(i).copied()
            }
            _ => None,
        };
        self.store_replacement(ctx, r, target, None);
    }

    /// Fix what the damage event's filters leave to the resolution, as the
    /// effect is created. `false` if one names a player there isn't.
    fn fix_replaced(&self, replaces: &mut Replaces, ctx: &EffectCtx) -> bool {
        // "Prevent all damage that sources of the color of your choice
        // would deal this turn" (Prismatic Strands): the color chosen as
        // the spell resolved (CR 608.2d), locked into the effect.
        if ctx.chosen != crate::state::Chosen::None {
            replaces.fill_chosen(ctx.chosen, &self.pool);
        }
        // "... by creatures target opponent controls" (Encircling
        // Fissure): an illegal target's creatures aren't affected (CR
        // 608.2b).
        for f in replaces.damage_filters_mut() {
            if f.that_player.is_some() {
                let Some(player) = self.that_player_in(f, ctx) else {
                    return false;
                };
                f.controlled_by = player;
                f.that_player = None;
            }
        }
        true
    }

    /// Store `r` until end of turn, locked to `target`; `share` is a
    /// divided shield's part (CR 601.2d).
    pub(in crate::engine::casting) fn store_replacement(
        &mut self,
        ctx: &EffectCtx,
        r: &crate::card::ReplacementAbility,
        target: Option<Target>,
        share: Option<u32>,
    ) {
        // CR 614.9 and 608.2b: a redirection to a target that became
        // illegal does nothing.
        let redirect = match r.replacement {
            Replacement::Redirect {
                to: crate::card::RedirectTo::Target(i),
                ..
            } => {
                if !ctx.legal.get(i).copied().unwrap_or(false) {
                    return;
                }
                ctx.targets.get(i).copied()
            }
            // "Choose a creature or planeswalker you control." (Gideon's
            // Sacrifice): with none, the effect does nothing.
            Replacement::Redirect {
                to: crate::card::RedirectTo::ChosenCreatureOrPlaneswalker,
                ..
            } => match self.choose_own_creature_or_planeswalker(ctx) {
                Some(id) => Some(Target::Object(id)),
                None => return,
            },
            _ => None,
        };
        // CR 609.7a: a source of the controller's choice is chosen as the
        // effect is created.
        let chosen = match &r.replaces {
            Replaces::Damage {
                from: Some(Affects::Chosen(f)),
                ..
            } => match self.choose_damage_source(ctx, f) {
                Some(id) => Some(id),
                None => return,
            },
            _ => None,
        };
        let remaining = match r.replacement {
            Replacement::PreventNext(n) => self.eval_num(n, ctx),
            Replacement::Redirect {
                next: Some(crate::card::REDIRECT_NEXT_X),
                ..
            } => ctx.x,
            Replacement::Redirect { next: Some(n), .. } => n,
            Replacement::PreventNextTime
            | Replacement::PreventHalfDownNextTime
            | Replacement::DestroyNextTime => 1,
            _ if matches!(r.replaces, Replaces::Draw { next: true, .. }) => 1,
            _ => 0,
        };
        let remaining = share.unwrap_or(remaining);
        let def = self
            .objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
            .expect("a resolving spell or its last known information exists");
        let timestamp = self.tick();
        let duration = self.lasting_or(Duration::UntilEndOfTurn, ctx, ctx.source);
        let mut ability = r.clone();
        // "{X}, {T}: If a source you control would deal noncombat damage
        // ... this turn, it deals that much damage plus X instead." (Taii
        // Wakeen): X as the ability resolved.
        if ability.replacement == Replacement::PlusCount(crate::card::Num::X) {
            ability.replacement = Replacement::PlusN {
                n: ctx.x,
                to_that: false,
            };
        }
        if !self.fix_replaced(&mut ability.replaces, ctx) {
            return;
        }
        // The quality asked of the chosen source is checked again as it
        // would deal damage (CR 609.7b): "that shares a color with the
        // exiled card" (Mourner's Shield) as the source was chosen by it.
        if let Replaces::Damage {
            from: Some(Affects::Chosen(f)),
            ..
        } = &mut ability.replaces
        {
            *f = self.chosen_filter(f, ctx).into_owned();
        }
        // "If damage is prevented this way, Divine Deflection deals that
        // much damage to any target." (CR 615.5): the targets chosen as
        // the spell was cast, for the effects that follow.
        // "Prevent the next X damage that would be dealt to target creature
        // this turn. If damage is prevented this way, Acolyte's Reward
        // deals that much damage to any target.": a shield locked to its
        // first target keeps the others too.
        let single = matches!(
            ability.replaces,
            Replaces::Damage {
                to: Affects::Target(_),
                ..
            }
        );
        let then_targets = if (target.is_none() || single) && !r.then.is_empty() {
            ctx.targets
                .iter()
                .enumerate()
                .map(|(i, t)| (*t, ctx.legal.get(i).copied().unwrap_or(false)))
                .collect()
        } else {
            Vec::new()
        };
        self.replacements.push(ReplacementEffect {
            next_batch: false,
            used_in: None,
            source: Some(ctx.source),
            def,
            controller: ctx.controller,
            timestamp,
            duration,
            ability,
            target,
            remaining,
            chosen,
            redirect,
            then_targets,
        });
        self.bump();
    }

    /// The controller chooses a creature or planeswalker they control (not
    /// a target): `None` if they control none.
    fn choose_own_creature_or_planeswalker(&mut self, ctx: &EffectCtx) -> Option<ObjId> {
        let cands: Vec<ObjId> = self
            .battlefield
            .iter()
            .copied()
            .filter(|id| {
                self.objects[*id].controller == ctx.controller
                    && self
                        .characteristics(*id)
                        .is_some_and(|c| c.is_creature() || c.is_planeswalker())
            })
            .collect();
        match cands.len() {
            0 => None,
            1 => Some(cands[0]),
            _ => {
                let options: Vec<Choice> = cands.iter().map(|id| Choice::Sacrifice(*id)).collect();
                let k = self.choose_mid(ctx.controller, DecisionKind::ChooseCard, options);
                cands.get(k).copied()
            }
        }
    }

    /// CR 609.7a: the controller chooses a source of damage matching `f`:
    /// a permanent, a spell on the stack, or an object an ability on the
    /// stack or a delayed triggered ability refers to (its source, or what
    /// triggered it), even one that has left the zone it was in, as it last
    /// existed there (a Mogg Fanatic sacrificed for its ability). `None` if
    /// there is none.
    fn choose_damage_source(
        &mut self,
        ctx: &EffectCtx,
        f: &crate::card::ObjFilter,
    ) -> Option<ObjId> {
        let f = self.chosen_filter(f, ctx);
        let spells = self
            .stack
            .iter()
            .copied()
            .filter(|id| self.objects.get(*id).is_some_and(|o| o.ability.is_none()));
        let mut all: Vec<ObjId> = self.battlefield.iter().copied().chain(spells).collect();
        // "any object referred to by an object on the stack, by a prevention
        // or replacement effect that's waiting to apply, or by a delayed
        // triggered ability that's waiting to trigger (even if that object
        // is no longer in the zone it used to be in); or a face-up object
        // in the command zone" (CR 120.7, 609.7a).
        let object = |t: &Target| match t {
            Target::Object(id) => Some(*id),
            Target::Player(_) => None,
        };
        let mut referred: Vec<ObjId> = Vec::new();
        for o in self.stack.iter().filter_map(|id| self.objects.get(*id)) {
            referred.extend(
                o.ability
                    .iter()
                    .flat_map(|sa| std::iter::once(sa.source).chain(sa.trigger_obj)),
            );
            referred.extend(o.targets.iter().filter_map(object));
        }
        for d in &self.delayed_triggers {
            referred.extend(std::iter::once(d.ability.source).chain(d.ability.trigger_obj));
        }
        for r in self.replacements.iter().filter(|r| r.remaining > 0) {
            referred.extend(r.chosen);
            referred.extend(r.target.iter().chain(&r.redirect).filter_map(object));
            referred.extend(r.then_targets.iter().filter_map(|(t, _)| object(t)));
        }
        referred.extend(&self.emblems);
        for id in referred {
            if !all.contains(&id) {
                all.push(id);
            }
        }
        let def_of = |st: &Self, id: ObjId| {
            st.objects
                .get(id)
                .or_else(|| st.lki.get(&id).map(|l| &l.object))
                .map(|o| o.def)
        };
        let cands: Vec<ObjId> = all
            .into_iter()
            .filter(|id| {
                let (o, c) = match (self.objects.get(*id), self.lki.get(id)) {
                    (Some(o), _) => (o, self.characteristics(*id)),
                    (None, Some(l)) => (&l.object, Some(l.characteristics)),
                    (None, None) => return false,
                };
                // An ability is not itself a source (CR 113.7).
                o.kind != ObjKind::Ability
                    && c.is_some_and(|c| {
                        f.matches(
                            *id,
                            o.controller,
                            &c,
                            Some(ctx.source),
                            Some(ctx.controller),
                        )
                    })
            })
            .collect();
        match cands.len() {
            0 => None,
            1 => Some(cands[0]),
            _ => {
                // Offered like other objects an effect acts on as it
                // resolves: a permanent, or a card (a spell on the stack).
                let options: Vec<Choice> = cands
                    .iter()
                    .filter_map(|id| {
                        Some(match self.objects.get(*id).map(|o| o.zone) {
                            Some(Zone::Battlefield) => Choice::Sacrifice(*id),
                            _ => Choice::Discard {
                                card: *id,
                                def: def_of(self, *id)?,
                            },
                        })
                    })
                    .collect();
                let k = self.choose_mid(ctx.controller, DecisionKind::ChooseCard, options);
                cands.get(k).copied()
            }
        }
    }
}
