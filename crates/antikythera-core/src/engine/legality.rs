//! Legality consistency: what a priority decision offers and what carrying
//! an action out accepts must agree (repository review of 2026-12-23,
//! §3.4). `Engine::legality_disagreements` checks one priority decision,
//! on clones of the game:
//!
//! - every action offered can be finished: begun and answered through its
//!   announcement, it is not undone (CR 726) by every way of answering
//!   that is tried, and it doesn't panic;
//! - a card in the hand that is not offered, with nothing that forbids
//!   casting or playing it now, is not one that carrying the cast out
//!   would accept.
//!
//! Nothing in a game calls this. `aky legality` runs it over seeded games,
//! `aky scenario --legality` over scenarios, and
//! `crates/antikythera-sim/tests/legality.rs` in the test suite.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::Engine;
use crate::decision::{Choice, ChoiceId, DecisionKind, StepResult};
use crate::ids::{ObjId, PlayerId};

/// How an offer and the execution of an action disagree.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DisagreementKind {
    /// Offered, but every way tried of answering its announcement ended
    /// with the cast or activation undone.
    Undone,
    /// Offered, and carrying it out panicked.
    Panicked,
    /// Not offered, though nothing forbids it now and carrying it out
    /// casts the spell or plays the land.
    Unoffered,
}

/// One disagreement at a priority decision.
#[derive(Clone, Debug)]
pub struct Disagreement {
    pub kind: DisagreementKind,
    /// The player with priority.
    pub player: PlayerId,
    pub choice: Choice,
    /// The choice, the turn and the step, in words.
    pub text: String,
}

/// Ways of answering an announcement that are tried before an offered
/// action counts as having no legal continuation: the first option of each
/// question, the last, then seeded picks.
const POLICIES: u64 = 6;
/// Ways tried of an action that the first `POLICIES` all ended undone,
/// before it is reported: an X and a target that must match are found by
/// few seeds.
const POLICIES_WHEN_UNDONE: u64 = 40;
/// Answers given to one action before the check gives up on it (neither
/// finished nor undone: not counted).
const MAX_ANSWERS: u32 = 300;

enum End {
    Done,
    Undone,
    Unfinished,
}

impl Engine {
    /// The disagreements between the current decision's options and what
    /// execution accepts; empty unless a player has priority. Works on
    /// clones: the game is not changed.
    pub fn legality_disagreements(&self) -> Vec<Disagreement> {
        let mut out = Vec::new();
        let StepResult::Decision(d) = &self.current else {
            return out;
        };
        if !matches!(d.kind, DecisionKind::PriorityAction) || self.snapshot.is_some() {
            return out;
        }
        // The player acting, when another decides for them (CR 723.5).
        let player = self.controlled.unwrap_or(d.player);
        let mut note = |kind, choice: &Choice| {
            out.push(Disagreement {
                kind,
                player,
                choice: choice.clone(),
                text: format!(
                    "{} (turn {}, {:?}, stack {})",
                    choice.describe(&self.state),
                    self.state.turn_number,
                    self.state.step,
                    self.state.stack.len()
                ),
            });
        };
        for (i, choice) in d.options.iter().enumerate() {
            if *choice == Choice::Pass {
                continue;
            }
            let Ok(i) = ChoiceId::try_from(i) else {
                continue;
            };
            match self.try_action(|e| e.step(i).is_ok()) {
                Ok(End::Undone) => note(DisagreementKind::Undone, choice),
                Err(()) => note(DisagreementKind::Panicked, choice),
                Ok(End::Done | End::Unfinished) => {}
            }
        }
        for choice in self.state.unoffered_hand_actions(player, &d.options) {
            let c = choice.clone();
            let begun = self.try_action(move |e| {
                e.current = StepResult::Over(crate::state::GameResult::Draw);
                e.controlled = None;
                e.advance(Some((player, c.clone())), Vec::new());
                true
            });
            // A panic here is execution refusing an action it was never
            // offered: not a disagreement.
            if matches!(begun, Ok(End::Done)) {
                note(DisagreementKind::Unoffered, &choice);
            }
        }
        out
    }

    /// Begin an action on a clone with `begin` and answer what it asks:
    /// `Done` if some way of answering finishes it, `Undone` if every way
    /// tried ends with it undone, `Err` if it panics.
    fn try_action(&self, begin: impl Fn(&mut Engine) -> bool) -> Result<End, ()> {
        let before = self.state.undone_actions;
        let mut worst = End::Unfinished;
        for policy in 0..POLICIES_WHEN_UNDONE {
            if policy >= POLICIES && !matches!(worst, End::Undone) {
                break;
            }
            let end = catch_unwind(AssertUnwindSafe(|| {
                let mut e = self.clone();
                if !begin(&mut e) {
                    return End::Unfinished;
                }
                e.answer_through(before, policy)
            }))
            .map_err(|_| ())?;
            match end {
                End::Done => return Ok(End::Done),
                End::Undone => worst = End::Undone,
                End::Unfinished => {}
            }
        }
        Ok(worst)
    }

    /// Answer decisions until a player has priority again, the game ends,
    /// or the action is undone.
    fn answer_through(&mut self, undone_before: u32, policy: u64) -> End {
        let mut rng = (policy.wrapping_add(1)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        for _ in 0..MAX_ANSWERS {
            if self.state.undone_actions != undone_before {
                return End::Undone;
            }
            let n = match &self.current {
                StepResult::Over(_) => return End::Done,
                StepResult::Decision(d) => {
                    // A loop is asked about once the action is done.
                    if matches!(d.kind, DecisionKind::PriorityAction) || self.loop_question() {
                        return End::Done;
                    }
                    d.options.len() as u64
                }
            };
            let pick = match policy {
                0 => 0,
                1 => n - 1,
                _ => {
                    rng ^= rng << 13;
                    rng ^= rng >> 7;
                    rng ^= rng << 17;
                    rng % n
                }
            };
            if self.step(ChoiceId::try_from(pick).unwrap_or(0)).is_err() {
                return End::Unfinished;
            }
        }
        End::Unfinished
    }
}

impl crate::state::GameState {
    /// `Choice::Cast` or `Choice::PlayLand` for each card in `p`'s hand
    /// that `offered` has no way to cast or play, and that no timing rule
    /// or prohibition keeps from being cast or played now.
    fn unoffered_hand_actions(&self, p: PlayerId, offered: &[Choice]) -> Vec<Choice> {
        let named = |id: ObjId| offered.iter().any(|c| c.card() == Some(id));
        self.player(p)
            .hand
            .iter()
            .copied()
            .filter(|id| !named(*id) && !self.hand_action_barred(p, *id))
            .map(|id| {
                if self.pool.get(self.objects[id].def).is_land() {
                    Choice::PlayLand(id)
                } else {
                    Choice::Cast(id)
                }
            })
            .collect()
    }
}
