//! Payment by hand in a scenario: `pay with "Plains", pool red` says how
//! the cost of the action above it is paid (CR 601.2g-h), `tap "Forest"`
//! taps a permanent for mana at priority (CR 605.3a).

use antikythera_core::card::{AbilityDef, CardPool, CardRef};
use antikythera_core::decision::{Choice, ChoiceId, Decision};
use antikythera_core::ids::{ObjId, PlayerId};
use antikythera_core::mana::{Color, Mana};
use antikythera_core::state::Zone;

use super::{Res, Runner, fail, idx_u32};
use crate::ast::{Action, PaySource, PayStep, Position, ScriptedAction, player_name};

/// A `pay with` line being carried out.
pub(super) struct Paying {
    line: usize,
    player: PlayerId,
    illegal: bool,
    steps: std::collections::VecDeque<PayStep>,
    /// The untapped permanents and the mana as it began, to tell which of
    /// the steps left the engine made itself, there being no other way.
    untapped: Vec<(ObjId, String)>,
    pool: [u32; 6],
    done: Vec<PayStep>,
}

const SYMBOLS: [&str; 6] = ["{W}", "{U}", "{B}", "{R}", "{G}", "{C}"];

fn kind(m: Mana) -> usize {
    match m {
        Mana::Colored(c) => c as usize,
        _ => 5,
    }
}

/// How many of each mana symbol an option's label names.
fn named_mana(label: &str) -> [usize; 6] {
    SYMBOLS.map(|s| label.matches(s).count())
}

/// Whether the card's activated abilities are all mana abilities.
pub(super) fn only_makes_mana(pool: &CardPool, r: CardRef) -> bool {
    !pool
        .get(r)
        .ability_ids
        .iter()
        .any(|a| matches!(pool.ability(*a), AbilityDef::Activated(ab) if !ab.is_mana_ability()))
}

/// The players a scenario has pay by hand: those with a `pay` or `tap`
/// line, or one that activates a land's own mana ability.
pub(super) fn by_hand(pool: &CardPool, actions: &[ScriptedAction]) -> [bool; 2] {
    let mut out = [false; 2];
    for a in actions {
        let asks = match &a.action {
            Action::Pay(_) | Action::Tap { .. } => true,
            Action::Activate { source, .. } => pool
                .lookup(source)
                .is_some_and(|r| pool.get(r).is_land() && only_makes_mana(pool, r)),
            _ => false,
        };
        out[a.player.index()] |= asks;
    }
    out
}

impl Runner {
    /// Whether each permanent of this name has mana abilities alone.
    pub(super) fn makes_only_mana(&self, name: &str) -> bool {
        let st = self.state();
        st.objects
            .iter()
            .filter(|(id, o)| o.zone == Zone::Battlefield && st.name_of(*id) == name)
            .all(|(_, o)| only_makes_mana(&st.pool, o.def))
    }

    /// The option that taps a permanent of this name for one mana, of the
    /// kind `mana` if any is named: `TapForMana`, or the activation of a
    /// `{T}: Add {G}` offered as one.
    pub(super) fn tap_option(
        &self,
        d: &Decision,
        source: &str,
        mana: Option<Mana>,
    ) -> Option<ChoiceId> {
        let st = self.state();
        d.options
            .iter()
            .position(|c| {
                let (id, makes) = match c {
                    Choice::TapForMana { source, mana } => (*source, *mana),
                    Choice::Activate {
                        source, ability, ..
                    } => match st.pool.ability(*ability) {
                        AbilityDef::Activated(ab) => match ab.plain_tap_mana() {
                            Some(m) => (*source, m),
                            None => return false,
                        },
                        _ => return false,
                    },
                    _ => return false,
                };
                st.name_of(id) == source && mana.is_none_or(|want| want == makes)
            })
            .map(idx_u32)
    }

    /// A question about how to pay: what the player's next `pay` line
    /// says, or the engine's way.
    pub(super) fn choose_payment(&mut self, d: &Decision, pos: Position) -> Res<ChoiceId> {
        if self.paying.is_none() {
            let next = self
                .matching(d.player, pos, true, |a| matches!(a, Action::Pay(_)))
                .into_iter()
                .next();
            // It belongs to the action above it: not to one before that.
            let next = next.filter(|i| {
                !self.actions[..*i].iter().enumerate().any(|(j, a)| {
                    !self.fired[j]
                        && !a.illegal
                        && a.player == d.player
                        && a.turn == pos.turn
                        && matches!(
                            a.action,
                            Action::Cast { .. }
                                | Action::Activate { .. }
                                | Action::Trigger { .. }
                                | Action::YouMay { .. }
                                | Action::TurnFaceUp(..)
                                | Action::Suspend(..)
                                | Action::Foretell(_)
                                | Action::Plot(_)
                                | Action::Unlock(_)
                        )
                })
            });
            let Some(i) = next else {
                return Ok(0);
            };
            self.fired[i] = true;
            let a = &self.actions[i];
            let Action::Pay(steps) = &a.action else {
                unreachable!()
            };
            let st = self.state();
            self.paying = Some(Paying {
                line: a.line,
                player: d.player,
                illegal: a.illegal,
                steps: steps.iter().cloned().collect(),
                untapped: st
                    .objects
                    .iter()
                    .filter(|(_, o)| o.zone == Zone::Battlefield && !o.tapped)
                    .map(|(id, _)| (id, st.name_of(id).to_string()))
                    .collect(),
                pool: self.mana_held(d.player),
                done: Vec::new(),
            });
        }
        let Some(mut paying) = self.paying.take() else {
            return Ok(0);
        };
        // Another player's payment within this one: the engine's way.
        if paying.player != d.player {
            self.paying = Some(paying);
            return Ok(0);
        }
        let Some(step) = paying.steps.pop_front() else {
            self.paying = Some(paying);
            return Ok(0);
        };
        let found = d
            .options
            .iter()
            .enumerate()
            .position(|(i, c)| self.pays_step(d, i, c, &step));
        let last = paying.steps.is_empty();
        match (found, paying.illegal && last) {
            (Some(k), false) => {
                paying.done.push(step);
                self.paying = Some(paying);
                Ok(idx_u32(k))
            }
            (None, true) => Ok(0),
            (Some(_), true) => fail(
                paying.line,
                format!(
                    "paying with {step} was legal for {} but the scenario says it must not be",
                    player_name(d.player)
                ),
            ),
            (None, false) => fail(
                paying.line,
                format!(
                    "{} can't pay with {step} there; legal options: {}",
                    player_name(d.player),
                    self.describe_options(d)
                ),
            ),
        }
    }

    /// Whether option `i` of a payment decision is this step.
    fn pays_step(&self, d: &Decision, i: usize, c: &Choice, step: &PayStep) -> bool {
        let st = self.state();
        let named = |id: ObjId| step.source == PaySource::Permanent(st.name_of(id).to_string());
        let makes = || {
            step.mana.is_empty() || {
                let mut want = [0; 6];
                for m in &step.mana {
                    want[kind(*m)] += 1;
                }
                d.labels.get(i).is_some_and(|l| named_mana(l) == want)
            }
        };
        match c {
            Choice::TapForMana { source, .. } => step.giving.is_none() && named(*source) && makes(),
            Choice::ActivateForMana(a) => {
                named(a.source)
                    && makes()
                    && step
                        .giving
                        .as_ref()
                        .is_none_or(|g| a.given.is_some_and(|x| st.name_of(x) == *g))
            }
            Choice::SpendMana { mana, restricted } => {
                step.source
                    == PaySource::Pool {
                        restricted: *restricted,
                    }
                    && step.mana.first() == Some(mana)
            }
            _ => false,
        }
    }

    fn mana_held(&self, p: PlayerId) -> [u32; 6] {
        let st = self.state();
        let (free, held) = (&st.player(p).mana_pool, st.restricted_pool_of(p));
        let mut out = [0; 6];
        for c in Color::ALL {
            out[c as usize] = free.colored[c as usize] + held.colored[c as usize];
        }
        out[5] = free.colorless + held.colorless;
        out
    }

    /// The payment is over: every step of its `pay` line was made, by the
    /// line or, where there was no other way to go on, by the engine.
    pub(super) fn check_payment_done(&mut self) -> Res<()> {
        let Some(p) = self.paying.take() else {
            return Ok(());
        };
        if p.illegal {
            return Ok(());
        }
        let st = self.state();
        let held = self.mana_held(p.player);
        for step in &p.steps {
            let made = match &step.source {
                PaySource::Permanent(name) => {
                    let used = p
                        .untapped
                        .iter()
                        .filter(|(id, n)| {
                            n == name
                                && st
                                    .objects
                                    .get(*id)
                                    .is_none_or(|o| o.tapped || o.zone != Zone::Battlefield)
                        })
                        .count();
                    let listed = p
                        .done
                        .iter()
                        .chain(&p.steps)
                        .filter(|s| s.source == step.source)
                        .count();
                    used >= listed
                }
                PaySource::Pool { .. } => step
                    .mana
                    .first()
                    .is_some_and(|m| held[kind(*m)] < p.pool[kind(*m)]),
            };
            if !made {
                return fail(p.line, format!("the cost was paid before {step} was used"));
            }
        }
        Ok(())
    }
}
