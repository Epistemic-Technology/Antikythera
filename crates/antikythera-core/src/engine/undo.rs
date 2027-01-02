//! CR 733: an illegal action is reversed. A cast or an activation that is
//! found, once begun, to have no legal target, X or payment is undone: the
//! game is again what it was before it began, nothing has triggered and no
//! effect has applied, and the player may take another action or the same
//! one in another way (CR 733.1, 733.2).
//!
//! The game is copied as the action begins (`GameState::undo`), and the
//! copy put back. The commonest actions change so little before anything is
//! paid that they are taken back in place, without the cost of a copy: a
//! card cast from the hand for its mana cost, and an ability with nothing
//! to use up. What led to the reversal is remembered while nothing
//! else changes, and the last choice that led to it isn't offered again:
//! an agent can't loop on an action that comes to nothing.

use super::Flow;
use crate::decision::{Choice, DecisionKind, StepResult};
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::state::GameState;

/// Ways of taking actions found to be illegal in one position before the
/// whole action is no longer offered there.
const WAYS_TRIED: usize = 16;

/// What reversing the action under way takes, and the ways of acting that
/// have been reversed.
#[derive(Default)]
pub struct Undo {
    /// The game before the action under way; `None` for one taken back in
    /// place, and between actions.
    before: Option<Box<GameState>>,
    /// The choice that began it and those made since; empty between actions
    /// and for a cast an effect offers.
    made: Vec<Choice>,
    /// The players who had passed in succession before it (CR 117.4).
    passes: u8,
    /// The card an effect is having a player cast (`ExileCasts::pending`),
    /// if that is the action under way.
    offered: Option<ObjId>,
    /// The choices of each action reversed at state version `version`.
    reversed: Vec<Vec<Choice>>,
    version: u64,
}

impl Clone for Undo {
    /// The game is copied before every event that may ask something, nearly
    /// always with nothing here to copy.
    #[inline]
    fn clone(&self) -> Self {
        let mut copy = Undo {
            passes: self.passes,
            offered: self.offered,
            version: self.version,
            ..Undo::default()
        };
        if self.before.is_some() || !self.made.is_empty() || !self.reversed.is_empty() {
            copy.before.clone_from(&self.before);
            copy.made.clone_from(&self.made);
            copy.reversed.clone_from(&self.reversed);
        }
        copy
    }
}

impl Undo {
    /// Whether the choices `made` and then `next` are a way already tried.
    fn tried(&self, made: &[Choice], next: &Choice) -> bool {
        self.reversed
            .iter()
            .any(|w| w.split_last() == Some((next, made)))
    }
}

impl GameState {
    /// `choice` is about to be made by `apply_choice`: a cast or an
    /// activation that may turn out to be illegal begins, or goes on.
    #[inline]
    pub(super) fn note_action(&mut self, choice: &Choice) {
        // Between actions, only one taken at priority begins another.
        if self.undo.made.is_empty()
            && self.undo.before.is_none()
            && (matches!(choice, Choice::Pass) || !matches!(self.flow, Flow::Priority))
        {
            return;
        }
        self.note_action_begun(choice);
    }

    /// `note_action` for a choice that begins an action or is part of one.
    fn note_action_begun(&mut self, choice: &Choice) {
        if self.undo.before.is_none() && self.undo.made.is_empty() {
            let Some(copy) = self.may_be_undone(choice) else {
                return;
            };
            if self.undo.version != self.version {
                self.undo.reversed.clear();
            }
            self.undo.passes = self.consecutive_passes;
            if copy {
                self.keep_before();
            }
        }
        self.undo.made.push(choice.clone());
    }

    /// An effect is about to have a player cast `card`.
    pub(super) fn note_offered_cast(&mut self, card: ObjId) {
        self.undo.reversed.clear();
        self.keep_before();
        self.undo.offered = Some(card);
    }

    /// Whether `choice` begins an action that may turn out to be illegal,
    /// and if so whether reversing it takes a copy of the game.
    fn may_be_undone(&self, choice: &Choice) -> Option<bool> {
        if !matches!(self.flow, Flow::Priority) {
            return None;
        }
        match *choice {
            // The commonest actions, and no cast (`spell_cast_by`).
            Choice::Pass | Choice::PlayLand(_) => None,
            Choice::Cast(id) if self.is_in(id, crate::state::Zone::Hand) => Some(false),
            Choice::Activate {
                source, ability, ..
            } => match self.pool.ability(ability) {
                // With no X, mode or target to choose, nothing the player
                // is asked can prove it illegal.
                crate::card::AbilityDef::Activated(a)
                    if a.targets.is_empty()
                        && !a.cost.asks_x()
                        && !matches!(a.effects[..], [crate::card::Effect::Modes(_)]) =>
                {
                    None
                }
                crate::card::AbilityDef::Activated(a) => Some(
                    a.is_loyalty()
                        || a.per_turn > 0
                        || a.once_ever
                        || a.counted
                        || a.cost.waterbend
                        || a.keyword.is_some()
                        || self.once_granted(source, ability),
                ),
                _ => None,
            },
            Choice::CastFace { card, face } if self.land_face(card, face).is_none() => Some(true),
            // One of a permanent is its prepare spell (CR 722.3c).
            Choice::CastFaceAlt { .. } => Some(true),
            _ => self.spell_cast_by(choice).map(|_| true),
        }
    }

    /// Copy the game (but for its log, which only grows).
    fn keep_before(&mut self) {
        let log = std::mem::take(&mut self.log);
        self.undo.made.clear();
        self.undo.offered = None;
        let before = Box::new(self.clone());
        self.log = log;
        self.undo.before = Some(before);
    }

    /// The action under way is finished: it can't be undone any more.
    #[inline]
    pub(super) fn action_done(&mut self) {
        if !self.undo.made.is_empty() || self.undo.before.is_some() {
            self.undo.before = None;
            self.undo.made.clear();
        }
    }

    /// Hidden cards are redealt for a search: in the copy too.
    pub(crate) fn determinize_before(&mut self, viewer: PlayerId, seed: u64) {
        if let Some(b) = &mut self.undo.before {
            b.determinize(viewer, seed);
        }
    }

    /// CR 733.1: the action under way, the spell or ability `on_stack`, is
    /// reversed. Whether there was one.
    pub(super) fn reverse_action(&mut self, on_stack: ObjId) -> bool {
        self.tops_before = None;
        let Some(mut before) = self.undo.before.take() else {
            if self.undo.made.is_empty() {
                return false;
            }
            self.reverse_in_place(on_stack);
            return true;
        };
        let mut undo = std::mem::take(&mut self.undo);
        // What isn't part of the game's position goes on: the log, the
        // question being answered, the count of reversals, how the players
        // pay, and the version, which no two positions share.
        before.log = std::mem::take(&mut self.log);
        before.mid = std::mem::take(&mut self.mid);
        before.pay_asks = self.pay_asks;
        before.undone_actions = self.undone_actions + 1;
        before.version = self.version + 1;
        before.flow = Flow::Priority;
        if self.logging
            && let Some((spell, card, from)) = self.cast_origin
            && let Some(o) = self.objects.get(spell)
        {
            before.log.push(Event::ZoneChange {
                old: spell,
                new: card,
                def: o.card,
                from: crate::state::Zone::Stack,
                to: from,
            });
        }
        std::mem::swap(self, &mut *before);
        if let Some(card) = undo.offered.take() {
            // Not cast, a copy of a card ceases to exist (CR 707.12).
            if self.objects.get(card).is_some_and(|o| o.cast.copy()) {
                self.remove_from_game(card);
            }
            self.not_cast(card);
            return true;
        }
        self.undo = undo;
        self.note_reversed();
        true
    }

    /// The choices made led to a reversal, and the game is as it was.
    fn note_reversed(&mut self) {
        let mut way = std::mem::take(&mut self.undo.made);
        if self.undo.reversed.len() >= WAYS_TRIED {
            way.truncate(1);
        }
        self.undo.reversed.push(way);
        self.undo.version = self.version;
    }

    /// `reverse_action` for an action that began without a copy: a card
    /// cast from the hand for its mana cost goes back there, an ability
    /// leaves the stack. Nothing has been paid.
    fn reverse_in_place(&mut self, on_stack: ObjId) {
        self.undone_actions += 1;
        let o = &self.objects[on_stack];
        let player = o.controller;
        if o.kind == crate::state::ObjKind::Ability {
            self.remove_from_game(on_stack);
        } else {
            self.forget_choices_for(on_stack);
            let card = self.move_object(on_stack, crate::state::Zone::Hand, false);
            // The card is a new object there: the ways tried are its.
            if let Some(&Choice::Cast(was)) = self.undo.made.first() {
                let firsts = self.undo.reversed.iter_mut().filter_map(|w| w.first_mut());
                for c in firsts.chain(self.undo.made.first_mut()) {
                    if *c == Choice::Cast(was) {
                        *c = Choice::Cast(card);
                    }
                }
            }
        }
        self.give_priority(player);
        self.consecutive_passes = self.undo.passes;
        self.note_reversed();
    }

    /// Drop what is kept by spell of the choices made for `spell`.
    fn forget_choices_for(&mut self, spell: ObjId) {
        self.x_values.retain(|(id, _)| *id != spell);
        self.divisions.retain(|(id, _)| *id != spell);
        self.bargains.retain(|(id, _)| *id != spell);
        self.casualties.retain(|(id, _)| *id != spell);
        self.more_replicates.retain(|(id, ..)| *id != spell);
        self.conspire_taps.retain(|(id, _)| *id != spell);
        self.hand_exile_picks.retain(|(id, _)| *id != spell);
        self.phyrexian_life.retain(|(id, _)| *id != spell);
        self.uncounterable_answers.retain(|(id, _)| *id != spell);
        self.splices.retain(|s| s.spell != spell);
    }

    /// `card`, which an effect had a player cast, isn't cast after all.
    pub(super) fn not_cast(&mut self, card: ObjId) {
        self.take_own_way(card);
        self.put_uncast(card);
        if let Some(e) = self.exile_casts.as_mut() {
            e.effect_riders.retain(|r| r.1 != card);
        }
    }

    /// Whether some way of acting was reversed in this very position.
    #[inline]
    pub(super) fn any_just_reversed(&self) -> bool {
        self.undo.version == self.version && !self.undo.reversed.is_empty()
    }

    /// Whether the priority action `c` was found to be illegal in this
    /// very position.
    #[inline]
    pub(super) fn just_reversed(&self, c: &Choice) -> bool {
        self.undo.version == self.version && self.undo.tried(&[], c)
    }

    /// Whether some way of casting `card` was reversed in this position.
    pub(super) fn cast_just_reversed(&self, card: ObjId) -> bool {
        self.any_just_reversed()
            && self
                .undo
                .reversed
                .iter()
                .any(|w| w.first().and_then(Choice::card) == Some(card))
    }

    /// Run to the next decision, leaving out of one about the action under
    /// way the choices that already led to its reversal here. With none
    /// left, this way of taking it is illegal too.
    #[inline]
    pub(super) fn run(&mut self) -> StepResult {
        // With no way reversed there is none to leave out: a reversal on
        // the way to the decision ends the action it was of, and an effect
        // that has a player cast another card forgets it
        // (`note_offered_cast`).
        if self.undo.reversed.is_empty() {
            return self.run_on();
        }
        self.run_past_reversed()
    }

    #[cold]
    #[inline(never)]
    fn run_past_reversed(&mut self) -> StepResult {
        loop {
            let mut result = self.run_on();
            let StepResult::Decision(d) = &mut result else {
                return result;
            };
            if self.undo.reversed.is_empty()
                || self.undo.made.is_empty()
                || self.mid.pending.is_some()
                || matches!(d.kind, DecisionKind::PriorityAction)
            {
                return result;
            }
            let keep: Vec<bool> = d
                .options
                .iter()
                .map(|c| !self.undo.tried(&self.undo.made, c))
                .collect();
            if keep.iter().all(|k| *k) {
                return result;
            }
            if keep.iter().any(|k| *k) {
                let labelled = d.labels.len() == d.options.len();
                let mut k = keep.iter();
                d.options.retain(|_| *k.next().expect("one for each"));
                if labelled {
                    let mut k = keep.iter();
                    d.labels.retain(|_| *k.next().expect("one for each"));
                }
                return result;
            }
            let under_way = self.stack.last().copied();
            if !under_way.is_some_and(|s| self.reverse_action(s)) {
                return result;
            }
        }
    }
}
