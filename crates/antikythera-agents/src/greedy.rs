//! A one-ply heuristic agent: plays lands, casts the most expensive spell it
//! can, aims removal at the opponent's best creature and help at its own,
//! counters spells, activates abilities that gain more than they cost
//! (fetch lands, cycling a card it can't cast soon, token makers), attacks
//! when the attacker will not lose a trade, and blocks when the block is
//! favourable or necessary. Deterministic. Useful as a stronger baseline
//! than random and as the default opponent in human play. What effects are
//! worth is judged in `worth.rs`.

use antikythera_core::card::{
    AbilityDef, AbilityId, CardDef, CounterKind, Effect, Keyword, Mode, PAY_ANY_ENERGY, Replacement,
};
use antikythera_core::decision::{Choice, ChoiceId, Decision, DecisionKind};
use antikythera_core::ids::{ObjId, PlayerId};
use antikythera_core::state::{Characteristics, GameState, Target};

use crate::worth::{self, Aimed, Impact, NEVER, value};
use crate::{ActivationGuard, Agent};
use antikythera_core::turn::Step;

#[derive(Default)]
pub struct GreedyAgent {
    guard: ActivationGuard,
    /// Abilities found to gain nothing in turn `idle_turn` with nothing
    /// for them in the library, which is not searched again until the
    /// next turn.
    idle: Vec<(ObjId, AbilityId)>,
    idle_turn: u32,
    /// What the ability being activated sacrifices: no target for it.
    gone: Option<ObjId>,
}

/// Whose decision the agent is making and for whom. They differ only
/// while the agent's player controls another player (CR 723.5): the
/// decision is then the controlled player's (`actor`: their cards, their
/// targets, their attackers) and the agent wants what is good for its own
/// player (`side`), so it plays the controlled turn against its owner.
#[derive(Clone, Copy)]
struct Seat {
    /// The player the outcome is judged for (`Decision::player`).
    side: PlayerId,
    /// The player whose decision it is.
    actor: PlayerId,
}

impl Seat {
    fn hostile(self) -> bool {
        self.side != self.actor
    }
}

/// Whether `a` deals lethal damage to `b` in combat, ignoring first strike.
fn kills(a: &Characteristics, b: &Characteristics, b_damage: u32) -> bool {
    if b.has(Keyword::Indestructible) {
        return false;
    }
    if a.power() <= 0 {
        return false;
    }
    a.has(Keyword::Deathtouch) || a.power() >= b.toughness() - i32::try_from(b_damage).unwrap_or(0)
}

/// Whether `blocker` could legally block `attacker` (evasion only).
fn could_block(blocker: &Characteristics, attacker: &Characteristics) -> bool {
    !(attacker.has(Keyword::Flying)
        && !(blocker.has(Keyword::Flying) || blocker.has(Keyword::Reach)))
}

impl GreedyAgent {
    fn chars(state: &GameState, id: ObjId) -> Characteristics {
        state
            .characteristics(id)
            .expect("option refers to an object that exists")
    }

    fn untapped_creatures(state: &GameState, p: PlayerId) -> Vec<ObjId> {
        state
            .creatures_of(p)
            .filter(|id| !state.objects[*id].tapped)
            .collect()
    }

    /// Attack with `id` if no untapped opposing creature can block it
    /// profitably (kill it without dying).
    fn safe_attacker(state: &GameState, id: ObjId, me: PlayerId) -> bool {
        let a = Self::chars(state, id);
        let opp = state.opponent(me);
        Self::untapped_creatures(state, opp).into_iter().all(|b| {
            let bc = Self::chars(state, b);
            !could_block(&bc, &a)
                || !kills(&bc, &a, state.objects[id].damage)
                || kills(&a, &bc, state.objects[b].damage)
        })
    }

    fn block_score(state: &GameState, me: PlayerId, blocker: ObjId, attacker: ObjId) -> i32 {
        let b = Self::chars(state, blocker);
        let a = Self::chars(state, attacker);
        let life = state.player(me).life;
        let incoming: i32 = state.combat.as_ref().map_or(0, |c| {
            c.attackers
                .iter()
                .filter_map(|at| state.characteristics(at.id))
                .map(|a| a.power().max(0))
                .sum()
        });
        let mut score = 0;
        if kills(&b, &a, state.objects[attacker].damage) {
            score += value(&a);
        }
        if kills(&a, &b, state.objects[blocker].damage) {
            score -= value(&b);
        }
        if incoming >= life {
            // Chump when it keeps us alive.
            score += a.power().max(0) * 3;
        }
        score
    }

    /// Worth of a division of damage or counters among `spell`'s
    /// targets (CR 601.2d): kills and face damage for harm, counters on
    /// our own creatures for help.
    fn division_score(state: &GameState, me: PlayerId, spell: ObjId, parts: &[u32]) -> i64 {
        let effects = state.effects_of(spell);
        let Some(help) = effects.iter().find_map(|e| match e {
            Effect::DealDamageDivided { .. } => Some(false),
            Effect::DistributeCounters { kind, .. } => Some(*kind == CounterKind::PlusOnePlusOne),
            _ => None,
        }) else {
            return 0;
        };
        let targets = &state.objects[spell].targets;
        let first = targets.len().saturating_sub(parts.len());
        let opp = state.opponent(me);
        let mut score = 0i64;
        for (t, n) in targets[first..].iter().zip(parts) {
            let n = i64::from(*n);
            score += match *t {
                Target::Player(p) if p == opp && !help => {
                    if n >= i64::from(state.player(p).life) {
                        100_000
                    } else {
                        n
                    }
                }
                Target::Player(_) => -10 * n,
                Target::Object(id) => {
                    let Some(c) = state.characteristics(id) else {
                        continue;
                    };
                    let mine = state.objects[id].controller == me;
                    if help {
                        if mine { n * 2 } else { -10 * n }
                    } else if mine {
                        -10 * n
                    } else {
                        let lethal = i64::from(c.toughness()) - i64::from(state.objects[id].damage);
                        if n >= lethal && !c.has(Keyword::Indestructible) {
                            // A kill; less overkill is better.
                            i64::from(value(&c) + 2) * 100 - (n - lethal)
                        } else {
                            0
                        }
                    }
                }
            };
        }
        score
    }

    fn best_by<F: Fn(&Choice) -> i64>(d: &Decision, score: F) -> ChoiceId {
        let mut best = (0usize, i64::MIN);
        for (i, c) in d.options.iter().enumerate() {
            let s = score(c);
            if s > best.1 {
                best = (i, s);
            }
        }
        u32::try_from(best.0).unwrap_or(0)
    }
}

impl Agent for GreedyAgent {
    /// The decision is taken to be `d.player`'s own. A caller that holds
    /// the engine calls `choose_in`, which knows when it is a controlled
    /// player's.
    fn choose(&mut self, state: &GameState, d: &Decision) -> ChoiceId {
        self.choose_for(state, d, d.player)
    }

    fn choose_in(&mut self, engine: &antikythera_core::engine::Engine, d: &Decision) -> ChoiceId {
        let actor = engine.controlled_player().unwrap_or(d.player);
        self.choose_for(engine.state(), d, actor)
    }
}

/// Playing cards and activating abilities.
impl GreedyAgent {
    /// What to do with priority. Costs are paid from the same mana, so
    /// lands and free land searches come first, then spells, then
    /// abilities with what mana is left.
    fn priority(&mut self, state: &GameState, d: &Decision, who: Seat) -> ChoiceId {
        let pass = || {
            let i = d.options.iter().position(|c| *c == Choice::Pass);
            u32::try_from(i.unwrap_or(0)).unwrap_or(0)
        };
        if d.options.len() == 1 || (!who.hostile() && worth::owes_now(state, who.actor)) {
            return pass();
        }
        let mut best = (0usize, i64::MIN);
        for (i, c) in d.options.iter().enumerate() {
            let s = match c {
                Choice::Activate {
                    source,
                    ability,
                    sacrifice,
                    ..
                } => {
                    if best.1 >= 500 {
                        continue;
                    }
                    if self.guard.allows(state, c) {
                        self.activation_score(state, who, *source, *ability, *sacrifice)
                    } else {
                        -100
                    }
                }
                _ => Self::play_score(state, d, who, c, best.1),
            };
            if s > best.1 {
                best = (i, s);
            }
        }
        self.gone = match d.options[best.0] {
            Choice::Activate { sacrifice, .. } => sacrifice,
            _ => None,
        };
        u32::try_from(best.0).unwrap_or(0)
    }

    /// Worth of playing a card in the way `c` says; `beat` is the best
    /// option so far, and a card that could not beat it is not looked at.
    fn play_score(state: &GameState, d: &Decision, who: Seat, c: &Choice, beat: i64) -> i64 {
        let cast = |id: ObjId, face: Option<u8>, base: i64| {
            let def = state.def_of(id).expect("card offered to be cast");
            let def = match face {
                None => def,
                Some(f) => match def.faces.get(usize::from(f)) {
                    Some(face) => state.pool.get(*face),
                    None => return -10,
                },
            };
            if def.is_land() {
                // A modal double-faced card's land face, while lands are
                // short.
                let short = worth::Sources::of(state, who.actor).total < 4;
                return if short && !who.hostile() { 900 } else { -1 };
            }
            let score = base + i64::from(def.mana_cost.mana_value());
            if score <= beat {
                return -1;
            }
            // Not for an X of 0.
            let cost = &def.mana_cost;
            if cost.has_x() && (base == 200 || !worth::affords_x(state, who.actor, cost)) {
                return -1;
            }
            if Self::worth_casting(state, who, def) {
                score
            } else {
                -1
            }
        };
        match c {
            // A controlled player's land stays in their hand.
            Choice::PlayLand(_) => {
                if who.hostile() {
                    -10
                } else {
                    1_000
                }
            }
            Choice::Cast(id) => cast(*id, None, 100),
            // A plotted card, or another permitted for free, before what
            // costs mana.
            Choice::CastFree(id) => cast(*id, None, 200),
            Choice::CastFaceFree { card, face } => cast(*card, Some(*face), 200),
            Choice::CastPermitted(id) | Choice::CastFlashback(id) | Choice::CastEscaped(id) => {
                cast(*id, None, 99)
            }
            Choice::CastFace { card, face } => cast(*card, Some(*face), 99),
            // The alternative often costs a card: only when the spell
            // can't be cast for its mana.
            Choice::CastAlt(id) if !d.options.contains(&Choice::Cast(*id)) => cast(*id, None, 90),
            Choice::Plot(id) if !who.hostile() => Self::plot_score(state, d, *id),
            Choice::Pass => 0,
            _ => -10,
        }
    }

    /// Plot what can't be cast now, and a creature with haste that has
    /// little to attack with yet: it loses nothing by coming later, and
    /// comes free beside that turn's other spells.
    fn plot_score(state: &GameState, d: &Decision, id: ObjId) -> i64 {
        let Some(def) = state.def_of(id) else {
            return -10;
        };
        let Some(cost) = def.plot.as_deref() else {
            return -10;
        };
        let (plot, mana) = (cost.mana_value(), def.mana_cost.mana_value());
        if !d.options.contains(&Choice::Cast(id)) {
            return 60;
        }
        let c = state.printed(state.objects[id].def);
        if plot <= mana && c.is_creature() && c.has(Keyword::Haste) && c.power() <= 1 {
            101 + i64::from(mana)
        } else {
            -10
        }
    }

    /// Cast creatures freely; hold targeted spells for a worthwhile
    /// target, and a spell to be paid for next upkeep until it can be.
    fn worth_casting(state: &GameState, who: Seat, def: &CardDef) -> bool {
        let spell = def.spell_ability();
        let untargeted = spell.is_none_or(|(specs, _)| specs.is_empty());
        // Of a controlled player's spells, only one that can be aimed at
        // their own side is cast.
        if who.hostile() && untargeted {
            return false;
        }
        if let Some(modes) = def.modes() {
            return modes
                .iter()
                .any(|m| m.targets.is_empty() || Self::mode_worth(state, who, m, true).is_some());
        }
        let Some((specs, effects)) = spell else {
            return true;
        };
        if let Some(owed) = worth::debt(state, effects) {
            // In one's own turn, so that the mana is used in between, and
            // with nothing on the stack that may yet take a land away.
            let now = !untargeted || (state.active_player == who.actor && state.stack.is_empty());
            if !now || !worth::can_owe(state, who.actor, owed) {
                return false;
            }
        }
        untargeted
            || Aimed {
                source: None,
                specs,
                effects,
                splits: &[],
                aura: def.is_aura().then(|| worth::aura_impact(def)),
                gone: None,
            }
            .worth(state, who.side, who.actor, true)
            .is_some_and(|w| w > 0)
    }

    fn mode_worth(state: &GameState, who: Seat, mode: &Mode, quick: bool) -> Option<i32> {
        let at = |(effect, target): (u16, u16)| (usize::from(effect), usize::from(target));
        let splits: Vec<(usize, usize)> = mode
            .split
            .into_iter()
            .chain(mode.split2)
            .chain(mode.more.iter().copied())
            .map(at)
            .collect();
        Aimed {
            source: None,
            specs: &mode.targets,
            effects: &mode.effects,
            splits: &splits,
            aura: None,
            gone: None,
        }
        .worth(state, who.side, who.actor, quick)
        .filter(|w| *w > 0)
    }

    /// Worth of an activation: what it does for the agent against what it
    /// gives up. Effects that aren't judged (firebreathing, most
    /// sacrifice outlets) count for nothing, so they are left alone.
    fn activation_score(
        &mut self,
        state: &GameState,
        who: Seat,
        source: ObjId,
        ability: AbilityId,
        sacrifice: Option<ObjId>,
    ) -> i64 {
        const NO: i64 = -5;
        let AbilityDef::Activated(a) = state.pool.ability(ability) else {
            return NO;
        };
        if a.is_mana_ability() {
            return NO;
        }
        let p = who.actor;
        if !a.targets.is_empty() {
            let cost = if who.hostile() {
                0
            } else {
                match worth::activation_cost(state, p, source, a, sacrifice) {
                    Ok(n) | Err(n) => n,
                }
            };
            let aimed = Aimed {
                source: Some(source),
                specs: &a.targets,
                effects: &a.effects,
                splits: &[],
                aura: None,
                gone: sacrifice,
            };
            let good = match aimed.worth(state, who.side, p, cost == 0) {
                None => false,
                Some(w) if cost == 0 => w > 0,
                // What it does besides counts too ("... and draw a card").
                Some(w) => 3 * w + worth::untargeted_gain(state, p, &a.effects).0.max(0) > cost,
            };
            // Costs are paid from the same mana as spells: use spare mana
            // after casting.
            return if good { 50 } else { NO };
        }
        if who.hostile() {
            return NO;
        }
        // Loyalty abilities are free value; use the untargeted ones every
        // turn.
        if a.is_loyalty() {
            return 10;
        }
        if self.idle_turn != state.turn_number {
            self.idle_turn = state.turn_number;
            self.idle.clear();
        }
        let spends = !a.cost.mana.is_empty();
        let attacker = a.cost.tap && state.is_creature_on_battlefield(source);
        if (spends || attacker) && !Self::spare_time(state, p, attacker)
            || self.idle.contains(&(source, ability))
        {
            return NO;
        }
        let (gain, ramps) = worth::untargeted_gain(state, p, &a.effects);
        if gain <= 0 {
            self.idle.push((source, ability));
            return NO;
        }
        match worth::activation_cost(state, p, source, a, sacrifice) {
            Ok(cost) if gain > cost => {
                if ramps && !spends {
                    500
                } else {
                    20 + i64::from((gain - cost).min(25))
                }
            }
            _ => NO,
        }
    }

    /// When mana, or a creature that could attack, can be spared for an
    /// ability: in one's main phases, where spells were weighed first, and
    /// at the end of an opponent's turn.
    fn spare_time(state: &GameState, p: PlayerId, attacker: bool) -> bool {
        state.stack.is_empty()
            && if state.active_player == p {
                state.step == Step::PostcombatMain
                    || (state.step == Step::PrecombatMain && !attacker)
            } else {
                state.step == Step::End
            }
    }

    /// The largest X the mana allows; of energy, what kills the target and
    /// no more (none if it can't), or all of it when it isn't damage.
    fn choose_x(state: &GameState, d: &Decision, spell: ObjId) -> ChoiceId {
        let last = u32::try_from(d.options.len() - 1).unwrap_or(0);
        // That question lists the whole of the energy first. (What the
        // spell has just given isn't in the state shown.)
        if last == 0 || d.options.first() != Some(&Choice::X(last)) {
            return last;
        }
        let any = |effects: &[Effect], test: &dyn Fn(&Effect) -> bool| {
            let mut found = false;
            for e in effects {
                e.visit(&mut |e| found |= test(e));
            }
            found
        };
        let effects = state.effects_of(spell);
        let pays = |e: &Effect| matches!(e, Effect::PayEnergy(PAY_ANY_ENERGY));
        let from_def = || {
            state.def_of(spell).is_some_and(|def| {
                let mut found = false;
                for a in &def.abilities {
                    a.visit(&mut |e| found |= pays(e));
                }
                found
            })
        };
        if !any(effects, &pays) && !from_def() {
            return last;
        }
        let harms = |e: &Effect| {
            matches!(
                e,
                Effect::DealDamage { .. } | Effect::DealDamageDivided { .. }
            )
        };
        if !any(effects, &harms) {
            return 0;
        }
        let Some(Target::Object(id)) = state.objects[spell].targets.first().copied() else {
            return 0;
        };
        let Some(c) = state.characteristics(id) else {
            return last;
        };
        let o = &state.objects[id];
        let needed = if c.is_creature() {
            u32::try_from(c.toughness())
                .unwrap_or(0)
                .saturating_sub(o.damage)
        } else {
            o.counters(CounterKind::Loyalty)
        };
        d.options
            .iter()
            .position(|c| *c == Choice::X(needed))
            .map_or(last, |i| u32::try_from(i).unwrap_or(last))
    }
}

impl GreedyAgent {
    fn choose_for(&mut self, state: &GameState, d: &Decision, actor: PlayerId) -> ChoiceId {
        let who = Seat {
            side: d.player,
            actor,
        };
        let choice = self.choose_inner(state, d, who);
        if let Some(c) = d.options.get(choice as usize) {
            self.guard.note(c);
        }
        choice
    }

    #[allow(clippy::too_many_lines)] // one arm per decision kind
    fn choose_inner(&mut self, state: &GameState, d: &Decision, who: Seat) -> ChoiceId {
        // Worth is judged for `me`; legality is the acting player's.
        let me = who.side;
        let actor = who.actor;
        let hostile = who.hostile();
        match d.kind {
            DecisionKind::Mulligan => Self::best_by(d, |c| i64::from(*c == Choice::Keep)),
            // Life for a land to enter untapped, unless it is short.
            DecisionKind::YouMay { def } => {
                let short = state.pool.get(def).abilities.iter().any(|a| {
                    matches!(a, AbilityDef::Replacement(r) if matches!(
                        r.replacement,
                        Replacement::EnterTappedUnlessPay(life)
                            if state.player(actor).life < i32::try_from(life).unwrap_or(0) + 3
                    ))
                });
                u32::from(short && !hostile && d.options.get(1) == Some(&Choice::Decline))
            }
            // "You may": yes (the first option).
            // Scry keeps, surveil keeps (in their order), and a counter's
            // ransom is paid.
            DecisionKind::Bottom
            | DecisionKind::AssignCombatDamage { .. }
            | DecisionKind::OrderTriggers
            | DecisionKind::ChooseReplacement
            | DecisionKind::CastFromExile { .. }
            | DecisionKind::Scry { .. }
            | DecisionKind::Surveil { .. }
            | DecisionKind::ScryOrder { .. }
            | DecisionKind::ChooseColor
            | DecisionKind::ChooseType
            | DecisionKind::SearchLibrary
            | DecisionKind::PayOrCounter { .. }
            | DecisionKind::TopOrBottom { .. }
            | DecisionKind::Kicker { .. }
            | DecisionKind::Buyback { .. }
            | DecisionKind::ChooseCard
            | DecisionKind::ChooseOption { .. }
            | DecisionKind::Offspring { .. }
            | DecisionKind::Bargain { .. }
            | DecisionKind::Casualty { .. }
            | DecisionKind::Teamwork { .. }
            | DecisionKind::Gift { .. }
            | DecisionKind::OptionalCost { .. }
            | DecisionKind::Splice { .. }
            | DecisionKind::Conspire { .. }
            | DecisionKind::CopyTarget { .. }
            | DecisionKind::FormBand { .. }
            | DecisionKind::ChooseAdditionalCost { .. }
            // Phyrexian symbols paid with mana where it can.
            | DecisionKind::PhyrexianLife { .. }
            // The engine pays the rest.
            | DecisionKind::PayMana { .. }
            | DecisionKind::PutFromHand
            // Whatever a player would respond with, they had their chance.
            | DecisionKind::LoopResponse { .. }
            | DecisionKind::LoopPlace { .. }
            | DecisionKind::RevealHandOrTop => 0,
            // Keep the newest (the engine lists them oldest first).
            // The newest legend, and the largest X the mana allows.
            // Enough of a loop to win by, once a turn.
            DecisionKind::LoopCount => self.guard.repetitions(state, d),
            DecisionKind::ChooseX { spell } => Self::choose_x(state, d, spell),
            DecisionKind::LegendRule
            | DecisionKind::Replicate { .. }
            | DecisionKind::Multikicker { .. } => u32::try_from(d.options.len() - 1).unwrap_or(0),
            // Attack a planeswalker the attacker can finish; otherwise the player.
            DecisionKind::ChooseAttackTarget { attacker } => Self::best_by(d, |c| match c {
                Choice::AttackTarget(Target::Player(_)) => 5,
                Choice::AttackTarget(Target::Object(pw)) => {
                    let power = Self::chars(state, attacker).power.max(0);
                    let loyalty = state
                        .objects
                        .get(*pw)
                        .map_or(0, |o| o.counters(CounterKind::Loyalty));
                    if u32::try_from(power).unwrap_or(0) >= loyalty {
                        10
                    } else {
                        2
                    }
                }
                _ => i64::MIN,
            }),
            // Sacrifice the cheapest permanent (a controlled player's
            // dearest).
            DecisionKind::ChooseSacrifice { .. } | DecisionKind::Edict => {
                Self::best_by(d, |c| match c {
                    Choice::Sacrifice(id) => {
                        // A token the resolving effect has just made isn't
                        // in the state shown (Lithobraking): worth nothing.
                        let mv = state
                            .def_of(*id)
                            .map_or(0, |def| i64::from(def.mana_cost.mana_value()));
                        if hostile { mv } else { -mv }
                    }
                    _ => i64::MIN,
                })
            }
            // Copy the biggest creature on offer.
            DecisionKind::ChooseCopy => Self::best_by(d, |c| match c {
                Choice::CopyOf { def, .. } => {
                    let p = state.printed(*def);
                    i64::from(value(&p))
                }
                Choice::NoCopy => -1,
                _ => i64::MIN,
            }),
            // A mode with a worthwhile target beats one without; untargeted
            // modes are fine.
            DecisionKind::ChooseMode { spell } => Self::best_by(d, |c| match c {
                Choice::Mode(i) => {
                    let Some(mode) = state.modes_of(spell).and_then(|m| m.get(*i)) else {
                        return i64::MIN;
                    };
                    if mode.targets.is_empty() {
                        return 5;
                    }
                    Self::mode_worth(state, who, mode, false).map_or(-1, |w| 10 + i64::from(w))
                }
                _ => i64::MIN,
            }),
            DecisionKind::PriorityAction => self.priority(state, d, who),
            DecisionKind::ChooseTarget { spell, index } => {
                let effects = state.effects_of(spell);
                // A divided spell spreads thinner with each target: stop
                // unless the next one is worth it.
                let divided = effects.iter().any(|e| {
                    matches!(
                        e,
                        Effect::DealDamageDivided { .. } | Effect::DistributeCounters { .. }
                    )
                });
                let impact = state.def_of(spell).filter(|def| def.is_aura()).map_or_else(
                    || Impact::on(effects, &state.mode_splits_of(spell), index),
                    worth::aura_impact,
                );
                let gone = self.gone.filter(|_| state.objects[spell].ability.is_some());
                Self::best_by(d, |c| match c {
                    Choice::Target(Target::Object(id)) if gone == Some(*id) => i64::from(NEVER) - 1,
                    Choice::Target(t) => i64::from(impact.score(state, me, *t)),
                    // Declining an optional target ("up to two").
                    Choice::Done => i64::from(divided),
                    _ => i64::MIN,
                })
            }
            DecisionKind::Divide { spell } => Self::best_by(d, |c| match c {
                Choice::Divide(parts) => Self::division_score(state, me, spell, parts),
                _ => i64::MIN,
            }),
            DecisionKind::DeclareAttackers => {
                let opp = state.opponent(actor);
                let eligible: Vec<ObjId> = d
                    .options
                    .iter()
                    .flat_map(|c| match c {
                        Choice::Attackers(set) => set.clone(),
                        Choice::AddAttacker(id) => vec![*id],
                        _ => Vec::new(),
                    })
                    .collect();
                let total_power: i32 = eligible
                    .iter()
                    .map(|id| Self::chars(state, *id).power().max(0))
                    .sum();
                let alpha = total_power >= state.player(opp).life
                    && Self::untapped_creatures(state, opp).is_empty();
                // A controlled player's creatures stay home.
                let wanted: Vec<ObjId> = eligible
                    .iter()
                    .copied()
                    .filter(|id| !hostile && (alpha || Self::safe_attacker(state, *id, actor)))
                    .collect();
                Self::best_by(d, |c| match c {
                    Choice::Attackers(set) => {
                        let hits = set.iter().filter(|id| wanted.contains(id)).count();
                        let misses = set.len() - hits;
                        i64::try_from(hits).unwrap_or(0) * 10
                            - i64::try_from(misses).unwrap_or(0) * 10
                    }
                    Choice::AddAttacker(id) => {
                        if wanted.contains(id) {
                            1
                        } else {
                            -1
                        }
                    }
                    Choice::Done => 0,
                    _ => i64::MIN,
                })
            }
            // A controlled player blocks nothing.
            DecisionKind::DeclareBlockers => Self::best_by(d, |c| match c {
                Choice::Blocks(set) if hostile => -i64::try_from(set.len()).unwrap_or(0),
                Choice::AddBlock { .. } if hostile => i64::MIN / 2,
                Choice::Blocks(set) => set
                    .iter()
                    .map(|(b, a)| i64::from(Self::block_score(state, me, *b, *a)))
                    .sum(),
                Choice::AddBlock { blocker, attacker } => {
                    let s = i64::from(Self::block_score(state, me, *blocker, *attacker));
                    if s > 0 { s } else { i64::MIN / 2 }
                }
                Choice::Done => 0,
                _ => i64::MIN,
            }),
            DecisionKind::Discard | DecisionKind::ChooseDiscardCost { .. } => {
                Self::best_by(d, |c| match c {
                    Choice::Discard { def, .. } => {
                        let def = state.pool.get(*def);
                        // A spare land first; of a controlled player's
                        // hand, the dearest spell.
                        let keep = if def.is_land() {
                            -10
                        } else {
                            i64::from(def.mana_cost.mana_value())
                        };
                        if hostile { keep } else { -keep }
                    }
                    _ => i64::MIN,
                })
            }
        }
    }
}
