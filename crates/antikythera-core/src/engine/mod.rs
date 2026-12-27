//! The engine: a resumable step function over `GameState` (design §4.6–4.7).
//! `Engine::new` runs until the first decision; `Engine::step` applies a
//! choice and runs until the next one or the end of the game.

mod ability_mana;
mod cache_check;
mod cast_way;
mod casting;
mod combat;
mod control;
mod designations;
pub mod legality;
mod loops;
mod mutate;
mod objects;
mod replace;
mod sba;
mod seats;
mod text;
mod triggers;

pub(crate) use replace::Key as ReplacementKey;

use combat::{block_assignments, block_choices, subsets};
pub use loops::MAX_REPETITIONS;

use std::sync::Arc;

use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};
use slotmap::SlotMap;
use thiserror::Error;

use crate::card::{CardPool, CardRef, Keyword, Layout, SacCost, TargetSpec};
use crate::decision::{Choice, ChoiceId, Decision, DecisionKind, StepResult};
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::state::ObjKind;
use crate::state::{
    CombatState, DamageAssignment, Duration, Flow, GameResult, GameState, PlayerState, Target, Zone,
};
use crate::turn::Step;

/// Above this many enumerated options, attacker and blocker declarations
/// fall back to incremental mode (design §4.7, open question 2).
pub const MAX_SET_OPTIONS: usize = 1024;
/// Above this many combat damage divisions, only canonical divisions are
/// offered.
pub const MAX_DIVISION_OPTIONS: usize = 512;
const MAX_MULLIGANS: u8 = 7;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GameConfig {
    /// One deck per player, as card references into the pool.
    pub decks: Vec<Vec<CardRef>>,
    pub starting_life: i32,
    pub seed: u64,
    /// Record events in `GameState::log`.
    pub logging: bool,
    /// Each player's sideboard, their cards outside the game (CR 400.11a,
    /// 100.4a), for "a card you own from outside the game" (Karn, the
    /// Great Creator). Empty, or missing for a player, means none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sideboards: Vec<Vec<CardRef>>,
    /// The player who takes the first turn, where something outside the
    /// game settled it (a match's play/draw choice, CR 103.1). `None`: the
    /// seed settles it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starting_player: Option<PlayerId>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum EngineError {
    #[error("game is over")]
    GameOver,
    #[error("choice {choice} out of range (decision has {options} options)")]
    BadChoice { choice: ChoiceId, options: usize },
}

/// A prepared game position for scenario tests. See `Engine::from_setup`.
#[derive(Clone, Debug)]
pub struct Setup {
    pub players: Vec<PlayerSetup>,
    pub turn_number: u32,
    /// The active player; also treated as the starting player.
    pub active_player: PlayerId,
    /// Play begins with this step's turn-based actions.
    pub step: Step,
    pub seed: u64,
    pub logging: bool,
    /// Ask about "If this card is in your opening hand, ..." cards in the
    /// hands set up before play begins (CR 103.6a).
    pub opening_hand: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PlayerSetup {
    pub life: i32,
    /// Starting poison counters (scenarios).
    pub poison: u32,
    /// Starting rad counters (scenarios).
    pub rad: u32,
    /// Starting energy counters (scenarios).
    pub energy: u32,
    /// Starting speed (scenarios; CR 702.179).
    pub speed: u8,
    /// Bottom first; the last card is on top. Not shuffled.
    pub library: Vec<CardRef>,
    pub hand: Vec<CardRef>,
    pub battlefield: Vec<SetupPermanent>,
    pub graveyard: Vec<CardRef>,
    pub exile: Vec<CardRef>,
    /// Cards outside the game (CR 400.11a), for "a card you own from
    /// outside the game" (scenarios: `sideboard A: ...`).
    pub sideboard: Vec<CardRef>,
}

#[derive(Clone, Debug)]
pub struct SetupPermanent {
    pub def: CardRef,
    pub tapped: bool,
    /// For Auras: the name of a permanent (either player's) to attach to.
    /// Resolved after every permanent is placed; the first match wins.
    pub attached_to: Option<String>,
    /// Counters already on the permanent.
    pub counters: Vec<(crate::card::CounterKind, u32)>,
}

impl SetupPermanent {
    pub fn new(def: CardRef) -> Self {
        SetupPermanent {
            def,
            tapped: false,
            attached_to: None,
            counters: Vec::new(),
        }
    }
}

/// An action that met a decision in the middle of an event (CR 616.1),
/// kept so it can be replayed with the answer. The state before the
/// action is the engine's own while the question is open (`advance`
/// restores it, and nothing changes it until `step`), so the replay
/// starts from that: no second copy is kept.
#[derive(Clone)]
struct Snapshot {
    action: Option<(PlayerId, Choice)>,
    answers: Vec<ChoiceId>,
}

#[derive(Clone)]
pub struct Engine {
    state: GameState,
    current: StepResult,
    history: Vec<ChoiceId>,
    /// The action being answered mid-event, if any.
    snapshot: Option<Box<Snapshot>>,
    /// The player whose decision `current` is when another player makes
    /// it for them (CR 723.5: `current` names the controlling player).
    controlled: Option<PlayerId>,
    /// State copies taken before an action, and how many of them met a
    /// question (`snapshot_counts`).
    snapshots: (u32, u32),
    /// The turn's decisions, once they may be a loop (CR 732).
    loops: loops::LoopWatch,
}

impl Engine {
    /// Start a game and run until the first decision.
    pub fn new(pool: Arc<CardPool>, config: &GameConfig) -> Engine {
        assert_eq!(config.decks.len(), 2, "M1 supports exactly two players");
        let mut rng = ChaCha8Rng::seed_from_u64(config.seed);
        // The coin is flipped even when it decides nothing, so that a seed
        // shuffles the same either way.
        let flipped = PlayerId(u8::from(rand::Rng::random_bool(&mut rng, 0.5)));
        let starting_player = config.starting_player.unwrap_or(flipped);
        assert!(starting_player.0 < 2, "no such starting player");
        let mut state = GameState::blank(
            pool,
            starting_player,
            &[config.starting_life; 2],
            rng,
            config.logging,
        );
        state.starting_life = config.starting_life;
        state.flow = Flow::Mulligan {
            kept: [false; 2],
            mulled: [false; 2],
            decided: [false; 2],
            current: starting_player,
        };
        // Sized up front: the decks, and a few tokens.
        state
            .objects
            .reserve(config.decks.iter().map(Vec::len).sum::<usize>() + 16);
        for (i, deck) in config.decks.iter().enumerate() {
            let p = PlayerId(u8::try_from(i).unwrap_or(0));
            state.player_mut(p).library.reserve(deck.len());
            for def in deck {
                let id = state.new_object(*def, p, Zone::Library);
                state.player_mut(p).library.push(id);
            }
            state.shuffle_library(p);
        }
        for (i, side) in config.sideboards.iter().enumerate().take(2) {
            let p = PlayerId(u8::try_from(i).unwrap_or(0));
            // CR 400.11a: cards outside the game a permission may play
            // (The Holodeck) are objects, judged as any other card.
            if state.pool.outside_play {
                for def in side {
                    let id = state.new_object(*def, p, Zone::Command);
                    state.player_mut(p).outside.push(id);
                }
            }
            state.player_mut(p).sideboard.clone_from(side);
        }
        state.emit(Event::GameStart { starting_player });
        for p in [PlayerId(0), PlayerId(1)] {
            for _ in 0..7 {
                state.draw(p);
            }
        }
        let mut engine = Engine {
            state,
            current: StepResult::Over(GameResult::Draw),
            // A game takes a few hundred decisions.
            history: Vec::with_capacity(512),
            snapshot: None,
            controlled: None,
            snapshots: (0, 0),
            loops: loops::LoopWatch::default(),
        };
        engine.advance(None, Vec::new());
        engine
    }

    /// Start from a prepared position (design §7.1): objects are placed
    /// directly in their zones, there are no mulligans, and play begins with
    /// the turn-based actions of `setup.step`. Permanents placed on the
    /// battlefield count as controlled since the turn began.
    #[allow(clippy::too_many_lines)] // one line per setup field
    pub fn from_setup(pool: Arc<CardPool>, setup: &Setup) -> Engine {
        assert_eq!(setup.players.len(), 2, "M1 supports exactly two players");
        let lives: Vec<i32> = setup.players.iter().map(|p| p.life).collect();
        let rng = ChaCha8Rng::seed_from_u64(setup.seed);
        let mut state = GameState::blank(pool, setup.active_player, &lives, rng, setup.logging);
        for (i, p) in setup.players.iter().enumerate() {
            state.players[i].poison = p.poison;
            state.players[i].rad = p.rad;
            state.desig.live |= p.rad > 0;
            state.players[i].energy = p.energy;
            if p.speed > 0 {
                state.desig.speed[i.min(3)] = p.speed.min(4);
                state.desig.live = true;
            }
        }
        let mut attachments: Vec<(ObjId, String)> = Vec::new();
        for (i, ps) in setup.players.iter().enumerate() {
            let p = PlayerId(u8::try_from(i).unwrap_or(0));
            for def in &ps.library {
                let id = state.new_object(*def, p, Zone::Library);
                state.player_mut(p).library.push(id);
            }
            for def in &ps.hand {
                let id = state.new_object(*def, p, Zone::Hand);
                state.player_mut(p).hand.push(id);
            }
            for def in &ps.graveyard {
                let id = state.new_object(*def, p, Zone::Graveyard);
                state.player_mut(p).graveyard.push(id);
            }
            for def in &ps.exile {
                let id = state.new_object(*def, p, Zone::Exile);
                state.player_mut(p).exile.push(id);
            }
            state.player_mut(p).sideboard.clone_from(&ps.sideboard);
            // CR 400.11a: cards outside the game a permission may play
            // (The Holodeck) as objects, judged as any other card.
            if state.pool.outside_play {
                for def in &ps.sideboard {
                    let id = state.new_object(*def, p, Zone::Command);
                    state.player_mut(p).outside.push(id);
                }
            }
            for perm in &ps.battlefield {
                // A Room set up by its full name has neither door unlocked,
                // as one put onto the battlefield by an effect (CR 709.5d).
                let placed = match state.pool.get(perm.def).doors.as_deref() {
                    Some(d) if d.root == perm.def => d.none,
                    _ => perm.def,
                };
                let id = state.new_object(placed, p, Zone::Battlefield);
                // A Room set up by a half's name is that card with the
                // half's door unlocked (CR 709.5).
                if let Some(d) = state.pool.get(placed).doors.as_deref() {
                    let root = d.root;
                    state.objects[id].card = root;
                }
                // A back face set up by its own name is that card, transformed:
                // its front face again in any other zone (CR 712.8a), as is a
                // flip card's flipped half (CR 710.4). Back
                // faces are registered just before their card.
                let d = state.pool.get(placed);
                let front = match d.faces[..] {
                    [front]
                        if placed.0 < front.0
                            && matches!(
                                d.layout,
                                Layout::Transform | Layout::ModalDfc | Layout::Flip
                            ) =>
                    {
                        Some(front)
                    }
                    _ => None,
                };
                if let Some(front) = front {
                    state.objects[id].card = front;
                }
                // Likewise a flip card's flipped half: that card, flipped.
                if let Some(card) = state.pool.flip_card(placed) {
                    state.objects[id].card = card;
                    state.face_status_mut(id).flipped = true;
                }
                let printed_loyalty = {
                    let d = state.pool.get(placed);
                    d.types
                        .contains(crate::card::CardType::Planeswalker)
                        .then_some(d.loyalty)
                };
                // A token definition set up on the battlefield is a token
                // (CR 111.1), not a card.
                let token = state.pool.get(placed).token;
                let o = &mut state.objects[id];
                if token {
                    o.kind = crate::state::ObjKind::Token;
                }
                o.tapped = perm.tapped;
                o.controlled_since_turn_start = true;
                for (kind, n) in &perm.counters {
                    o.add_counters(*kind, *n);
                    state.shield_counters |= *kind == crate::card::CounterKind::Shield;
                    state.trigger_counters |= kind.triggers();
                }
                // CR 306.5b: a planeswalker set up on the battlefield has its
                // printed loyalty unless the scenario gives it loyalty.
                if let Some(l) = printed_loyalty
                    && !perm
                        .counters
                        .iter()
                        .any(|(k, _)| *k == crate::card::CounterKind::Loyalty)
                {
                    o.add_counters(crate::card::CounterKind::Loyalty, l);
                }
                // CR 310.4b: a battle likewise has its printed defense.
                let printed_defense = state.pool.get(placed).defense;
                let o = &mut state.objects[id];
                if printed_defense > 0
                    && !perm
                        .counters
                        .iter()
                        .any(|(k, _)| *k == crate::card::CounterKind::Defense)
                {
                    o.add_counters(crate::card::CounterKind::Defense, printed_defense);
                }
                state.battlefield.push(id);
                state.note_legend_shift(id);
                let def = state.pool.get(placed);
                state.trigger_sources += u32::from(def.has_triggers());
                state.replacement_sources += u32::from(def.has_replacements());
                state.control_sources += u32::from(def.has_control_static());
                state.legendary_count += u32::from(def.is_legendary());
                state.activated_sources += u32::from(def.has_activated());
                state.life_cda_sources += u32::from(def.flags().has_life_cda());
                state.tap_static_sources += u32::from(def.flags().has_tap_static());
                state.cost_change_sources += u32::from(def.flags().has_cost_change());
                state.restricted_mana_sources += u32::from(def.flags().has_restricted_mana());
                state.mana_trigger_sources += u32::from(def.flags().has_mana_trigger());
                state.turn_static_sources += u32::from(def.flags().has_turn_static());
                state.attack_rule_sources += u32::from(def.flags().has_attack_rule());
                state.grant_sources += u32::from(def.flags().grants_abilities());
                state.trigger_grant_sources += u32::from(def.flags().grants_triggers());
                state.spent_watchers += u32::from(def.flags().watches_spent());
                state.valiant_watchers += u32::from(def.flags().has_valiant());
                state.player_target_watchers += u32::from(def.flags().watches_player_targets());
                state.counter_deniers += u32::from(def.flags().denies_counters());
                state.state_trigger_sources += u32::from(def.flags().has_state_trigger());
                state.mark_sources += u32::from(def.flags().has_marks());
                state.banding_sources += u32::from(def.flags().has_banding());
                state.room_count += u32::from(def.flags().has_room());
                state.saga_count += u32::from(def.flags().has_saga());
                state.text_active |= def.flags().has_player_static();
                state.player_static_sources += u32::from(def.flags().has_player_static());
                state.top_play_sources += u32::from(def.flags().has_top_play());
                state.top_static_sources += u32::from(def.flags().has_top_static());
                state.zone_type_sources += u32::from(def.flags().has_zone_types());
                state.type_static_sources += u32::from(def.flags().has_type_statics());
                state.exile_static_sources += u32::from(def.flags().has_exile_static());
                state.library_static_sources += u32::from(def.flags().has_library_static());
                state.counter_play_sources += u32::from(def.flags().has_counter_play());
                if def.flags().has_counter_play() {
                    state.exile_casts.get_or_insert_with(Box::default).riders = true;
                }
                state.foreign_activated_sources += u32::from(def.flags().has_foreign_activated());
                state.mana_from_watchers += u32::from(def.flags().watches_mana_from());
                state.granted_once_sources += u32::from(def.flags().has_granted_once());
                state.renamed |= def.flags().has_renames();
                state.token_copy_sources += u32::from(def.flags().has_token_copies());
                state.cant_sac_sources += u32::from(def.flags().has_cant_sac());
                if let Some(name) = &perm.attached_to {
                    attachments.push((id, name.clone()));
                }
            }
        }
        for (aura, name) in attachments {
            let target = state
                .battlefield
                .iter()
                .copied()
                // The card's own name: a name an effect gives would read
                // characteristics before the attachments are made.
                .find(|id| *id != aura && state.obj_name(&state.objects[*id]) == name)
                .unwrap_or_else(|| panic!("setup: no \"{name}\" on the battlefield to attach to"));
            state.objects[aura].attached_to = Some(target);
        }
        // Yixlid Jailer, Swirl the Mists.
        state.sync_text();
        state.cbump();
        state.turn_number = setup.turn_number;
        state.step = setup.step;
        state.set_up_in_first_draw = setup.step == Step::Draw && setup.turn_number == 1;
        // The turns each player has begun, taking turns in order with the
        // active player's being this one ("your first, second, or third
        // turn of the game").
        let n = state.players.len();
        let mut p = setup.active_player;
        for k in 0..n {
            let k32 = u32::try_from(k).unwrap_or(u32::MAX);
            let n32 = u32::try_from(n).unwrap_or(u32::MAX);
            state.player_mut(p).turns_begun = if setup.turn_number > k32 {
                (setup.turn_number - 1 - k32) / n32 + 1
            } else {
                0
            };
            p = PlayerId(u8::try_from((p.index() + n - 1) % n).unwrap_or(0));
        }
        // Permanents set up count as controlled since the turn began, so
        // they did not enter this turn either (power-up, CR 702.193a).
        state.turn_started_at = state.next_timestamp;
        state.record_turn_start_hands();
        // An Aura set up with "You control enchanted creature" has had its
        // effect all along (CR 613.1b): settled before the first step's
        // triggers are gathered.
        state.sync_control();
        state.emit(Event::GameStart {
            starting_player: setup.active_player,
        });
        state.emit(Event::TurnBegin {
            turn: setup.turn_number,
            player: setup.active_player,
        });
        state.flow = if setup.opening_hand {
            Flow::OpeningHand { asked: Vec::new() }
        } else {
            Flow::BeginStep
        };
        let mut engine = Engine {
            state,
            current: StepResult::Over(GameResult::Draw),
            history: Vec::new(),
            snapshot: None,
            controlled: None,
            snapshots: (0, 0),
            loops: loops::LoopWatch::default(),
        };
        engine.advance(None, Vec::new());
        engine
    }

    pub fn current(&self) -> &StepResult {
        &self.current
    }

    pub fn state(&self) -> &GameState {
        &self.state
    }

    /// Whether the current decision was met in the middle of an event (its
    /// answer replays the event; a search should not determinize here).
    pub fn mid_decision(&self) -> bool {
        self.snapshot.is_some()
    }

    /// When another player makes the current decision for its player (CR
    /// 723.5: `Decision::player` is the controlling player), whose decision
    /// it is.
    pub fn controlled_player(&self) -> Option<PlayerId> {
        self.controlled
    }

    pub fn history(&self) -> &[ChoiceId] {
        &self.history
    }

    /// For measurement: how many times the state was copied before an
    /// action in case it asked a question in the middle of an event, and
    /// how many of those copies were needed (a question was asked, the
    /// state rolled back and the action later replayed).
    pub fn snapshot_counts(&self) -> (u32, u32) {
        self.snapshots
    }

    pub fn is_over(&self) -> bool {
        self.current.is_over()
    }

    /// Resample the information hidden from `viewer` (design §4.8) and
    /// re-enumerate the current decision. Meant for search at a point
    /// where `viewer` is to act; a pending mid-event snapshot is dropped.
    pub fn determinize(&mut self, viewer: PlayerId, seed: u64) {
        self.snapshot = None;
        self.state.determinize(viewer, seed);
        if self.state.mid.pending.is_none() {
            let asked = std::mem::replace(&mut self.current, StepResult::Over(GameResult::Draw));
            self.current = self.state.run();
            self.redirect();
            self.loop_after_determinize(asked);
        }
    }

    /// CR 723.5: a decision of a player another player controls is put to
    /// the controlling player (`Decision::player`); `controlled` keeps
    /// whose it is.
    fn redirect(&mut self) {
        self.controlled = None;
        // "You choose which creatures block this turn and how those
        // creatures block." (Master Warcraft): that player declares them.
        if !self.state.combat_choosers.is_empty()
            && let StepResult::Decision(d) = &mut self.current
            && matches!(
                d.kind,
                DecisionKind::DeclareAttackers | DecisionKind::DeclareBlockers
            )
        {
            let by = self
                .state
                .combat_decider(d.player, d.kind == DecisionKind::DeclareAttackers);
            if by != d.player {
                // Still that player's declaration, made by another (as
                // for CR 723.5).
                self.controlled = Some(d.player);
                d.player = by;
                return;
            }
        }
        if self.state.player_control.is_empty() {
            return;
        }
        // CR 723.4: the controlling player sees what the controlled one
        // does, whoever's decision this is.
        self.state.share_controlled_view();
        if let StepResult::Decision(d) = &mut self.current {
            let by = self.state.decider(d.player);
            if by != d.player {
                self.controlled = Some(d.player);
                d.player = by;
            }
        }
    }

    /// Apply the chosen option of the current decision and run to the next.
    pub fn step(&mut self, choice: ChoiceId) -> Result<&StepResult, EngineError> {
        let StepResult::Decision(d) = &self.current else {
            return Err(EngineError::GameOver);
        };
        let Some(option) = d.options.get(choice as usize) else {
            return Err(EngineError::BadChoice {
                choice,
                options: d.options.len(),
            });
        };
        let may_loop = self.may_loop(d.kind, option);
        self.history.push(choice);
        if may_loop && self.loop_question() {
            self.answer_loop(choice as usize);
            return Ok(&self.current);
        }
        if may_loop {
            self.note_for_loops(choice as usize);
        }
        self.take(choice);
        if may_loop {
            self.look_for_loop();
        }
        Ok(&self.current)
    }

    /// Take option `choice`, which the current decision has.
    #[inline(always)]
    #[allow(clippy::inline_always)] // every step
    fn take(&mut self, choice: ChoiceId) {
        // The decision is taken, not its option cloned: `advance` always
        // sets `current` anew.
        let StepResult::Decision(decision) =
            std::mem::replace(&mut self.current, StepResult::Over(GameResult::Draw))
        else {
            return;
        };
        let player = self.controlled.take().unwrap_or(decision.player);
        let mut options = decision.options;
        let option = options.swap_remove(choice as usize);
        // The emptied list is kept for the next priority listing (one
        // allocation fewer per decision); a very long one is let go.
        options.clear();
        if options.capacity() <= 64 {
            self.state.spare_options = options;
        }
        if let Some(snap) = self.snapshot.take() {
            // Answering a question met in the middle of an event: replay the
            // action that raised it from the state before it (the current
            // one), with the answer appended.
            let snap = *snap;
            let mut answers = snap.answers;
            answers.push(choice);
            self.advance(snap.action, answers);
        } else {
            self.advance(Some((player, option)), Vec::new());
        }
    }

    /// Apply `action` (if any) and run to the next decision. If a decision
    /// is needed in the middle of an event (CR 616.1) the state is rolled
    /// back to before the action and that decision is returned; `step`
    /// replays the action once it is answered. The snapshot this needs is
    /// taken only when such a decision is possible.
    fn advance(&mut self, action: Option<(PlayerId, Choice)>, answers: Vec<ChoiceId>) {
        self.advance_raw(action, answers);
        self.redirect();
    }

    fn advance_raw(&mut self, action: Option<(PlayerId, Choice)>, answers: Vec<ChoiceId>) {
        // The common case: no replacement effects in play, nothing to
        // snapshot or record.
        if !self
            .state
            .may_need_mid_decision(action.as_ref().map(|(_, c)| c))
            && answers.is_empty()
        {
            if let Some((p, c)) = action {
                self.state.apply_choice(p, c);
            }
            self.current = self.state.run();
            debug_assert!(
                self.state.mid.pending.is_none(),
                "mid-event decision without a snapshot: {:?}",
                self.state.mid.pending
            );
            return;
        }
        let (snapshot, log_len) = self.snapshot();
        self.snapshots.0 += 1;
        let saved_action = action.clone();
        self.state.mid = crate::state::MidDecision {
            answers,
            next: 0,
            pending: None,
            armed: true,
            seen: Vec::new(),
        };
        if let Some((p, c)) = action {
            self.state.apply_choice(p, c);
        }
        let result = self.state.run();
        if let Some(mut pending) = self.state.mid.pending.take() {
            pending.label_new_objects(&snapshot, &self.state);
            let answers = std::mem::take(&mut self.state.mid.answers);
            let zones = std::mem::take(&mut self.state.mid.seen);
            self.restore(snapshot, log_len);
            self.snapshots.1 += 1;
            // The cards the action showed the player before asking stay
            // known while the question is open (the state is the one
            // before the action): the same card in the same zone.
            let bit = 1u8 << pending.player.index().min(7);
            for (id, zone) in zones {
                if let Some(o) = self.state.objects.get_mut(id)
                    && o.zone == zone
                {
                    o.revealed |= bit;
                }
            }
            self.snapshot = Some(Box::new(Snapshot {
                action: saved_action,
                answers,
            }));
            self.current = StepResult::Decision(pending);
            return;
        }
        debug_assert_eq!(
            self.state.mid.next,
            self.state.mid.answers.len(),
            "recorded answers were not all consumed on replay"
        );
        self.state.mid = crate::state::MidDecision::default();
        self.current = result;
    }

    /// The state without its event log (restored separately).
    fn snapshot(&mut self) -> (GameState, usize) {
        let log = std::mem::take(&mut self.state.log);
        let copy = self.state.clone();
        let log_len = log.len();
        self.state.log = log;
        (copy, log_len)
    }

    fn restore(&mut self, state: GameState, log_len: usize) {
        let mut log = std::mem::take(&mut self.state.log);
        log.truncate(log_len);
        self.state = state;
        self.state.log = log;
    }
}

impl GameState {
    /// An empty game: players with the given life totals, no objects, turn 0
    /// at the untap step, flow unset (`BeginStep`).
    #[allow(clippy::too_many_lines)] // one line per state field
    fn blank(
        pool: Arc<CardPool>,
        starting_player: PlayerId,
        lives: &[i32],
        rng: ChaCha8Rng,
        logging: bool,
    ) -> GameState {
        GameState {
            pool,
            version: 0,
            cversion: 0,
            sba_dirty: true,
            stray_tokens: Vec::new(),
            emblems: Vec::new(),
            loyalty_activated: Vec::new(),
            walkers_activated: Vec::new(),
            replacing_draw: Vec::new(),
            activated_once: Vec::new(),
            borrowed_uses: Vec::new(),
            grave_types_used: Vec::new(),
            top_counter_spells: Vec::new(),
            resolved_this_turn: Vec::new(),
            copy_counters: Vec::new(),
            trigger_again_links: Vec::new(),
            resolution_number: 0,
            put_on_top: None,
            put_on_bottom: None,
            limited_this_turn: Vec::new(),
            done_this_turn: Vec::new(),
            limited_granted_this_turn: Vec::new(),
            doing_once: None,
            token_pt: None,
            token_sizes: Vec::new(),
            activated_ever: Vec::new(),
            modes_chosen: Vec::new(),
            attackers_this_turn: Vec::new(),
            battle_attackers_this_turn: Vec::new(),
            player_attackers_this_turn: Vec::new(),
            combat_attacks_from: 0,
            attacked_last_turn: Vec::new(),
            blockers_this_turn: Vec::new(),
            blocks_this_turn: Vec::new(),
            dealt_damage_this_turn: Vec::new(),
            damaged_players_this_turn: Vec::new(),
            combat_damaged_players_this_turn: Vec::new(),
            pirate_hits_this_turn: Vec::new(),
            fought_since_upkeep: Vec::new(),
            combat_hits_this_turn: Vec::new(),
            creature_damaged_players_this_turn: Vec::new(),
            counters_put_this_turn: Vec::new(),
            lore_put_this_turn: Vec::new(),
            remembered_exiles: Vec::new(),
            exiled_by: Vec::new(),
            noted_types: Vec::new(),
            counter_kinds: Vec::new(),
            life_paid_round: Vec::new(),
            delayed_groups: Vec::new(),
            resolving_group: None,
            dealt_damage_ever: Vec::new(),
            noncombat_last_turn: 0,
            lost_life_last_turn: 0,
            hand_empty_at_turn_start: 0,
            combat_damaged_since_turn: 0,
            creature_entered_last_turn: 0,
            creatures_entered: Vec::new(),
            creatures_entered_last: Vec::new(),
            mains_begun: 0,
            untap_locks: Vec::new(),
            entered_this_turn: Vec::new(),
            entered_as: Vec::new(),
            damaged_by_this_turn: Vec::new(),
            damage_dealt_to_this_turn: Vec::new(),
            token_copy_host: None,
            damaged_by_player_this_turn: Vec::new(),
            combat_damaged_creature_this_turn: Vec::new(),
            noncombat_damaged_this_turn: Vec::new(),
            damage_to_players_this_turn: Vec::new(),
            damage_by_source_this_turn: Vec::new(),
            saddled: Vec::new(),
            exploited: Vec::new(),
            crewed: Vec::new(),
            phased_out: Vec::new(),
            last_phased: Vec::new(),
            copy_eot_pending: Vec::new(),
            encoded: Vec::new(),
            turn_started_at: 0,
            combat_started_at: 0,
            last_turn_ended_at: Vec::new(),
            x_values: Vec::new(),
            attached_at: Vec::new(),
            trigger_others: Vec::new(),
            entered_x: Vec::new(),
            reflexive_x: Vec::new(),
            reflexive_moved: Vec::new(),
            batch_kept: Vec::new(),
            attack_caused: Vec::new(),
            stack_batches: Vec::new(),
            reflexive_revealed: Vec::new(),
            stack_revealed: Vec::new(),
            pending_granters: Vec::new(),
            granters: Vec::new(),
            ninjutsu: Vec::new(),
            harmonized: Vec::new(),
            offered: Vec::new(),
            conspire_taps: Vec::new(),
            exerted: Vec::new(),
            stays_tapped: Vec::new(),
            aura_hosted: false,
            shield_batch: Vec::new(),
            combat_redirects: Vec::new(),
            damage_riders: Vec::new(),
            shield_counter_batch: Vec::new(),
            next_time_batch: Vec::new(),
            after_damage_depth: 0,
            after_damage_waiting: std::collections::VecDeque::new(),
            bottomed: Vec::new(),
            hand_exile_picks: Vec::new(),
            phyrexian_life: Vec::new(),
            uncounterable_answers: Vec::new(),
            bargains: Vec::new(),
            casualties: Vec::new(),
            divisions: Vec::new(),
            pairs: Vec::new(),
            splices: Vec::new(),
            goads: Vec::new(),
            drawn_this_turn: smallvec::SmallVec::new(),
            source_broke: Vec::new(),
            control_changes: Vec::new(),
            control_before: Vec::new(),
            attack_demands: Vec::new(),
            turn_number: 0,
            resolutions_this_turn: 0,
            trigger_rounds: (0, 0),
            next_spell_less: [0; 4],
            next_spell_free: Vec::new(),
            outside_plays: Vec::new(),
            next_uncounterable: 0,
            spell_gains: Vec::new(),
            spell_counters: Vec::new(),
            spell_bloodthirst: Vec::new(),
            turn_spell_changes: Vec::new(),
            mana_spent_this_turn: [0; 4],
            mana_spent_before_cast: [0; 4],
            block_demands: Vec::new(),
            block_bans: Vec::new(),
            block_group_bans: Vec::new(),
            player_block_bans: Vec::new(),
            no_regen: Vec::new(),
            no_combat_damage: Vec::new(),
            died_this_turn: Vec::new(),
            sacrificed_this_turn: Vec::new(),
            prowl_damage: Vec::new(),
            enter_notes: Vec::new(),
            mayhem_discarded: Vec::new(),
            discarded_this_turn: Vec::new(),
            granted_flashback: Vec::new(),
            granted_flashback_free: Vec::new(),
            granted_graveyard_cast: Vec::new(),
            granted_graveyard_play: Vec::new(),
            granted_harmonize: Vec::new(),
            granted_embalm: Vec::new(),
            cast_this_turn: smallvec::SmallVec::new(),
            cast_this_game: Vec::new(),
            cast_as: Vec::new(),
            turn_log: crate::state::TurnLog::default(),
            desig: crate::state::Designations::default(),
            exile_casts: None,
            suspended_count: 0,
            graveyard_trigger_cards: 0,
            graveyard_static_cards: 0,
            exile_works_cards: 0,
            dredge_cards: 0,
            grave_order_cards: 0,
            graved: Vec::new(),
            cycling_now: None,
            pick_cost_cards: 0,
            attack_cost_cards: 0,
            attack_option_cards: 0,
            hand_mana_cards: 0,
            enters_choice_cards: 0,
            own_graveyard_replacers: 0,
            discard_top_cards: 0,
            off_battlefield_cards: 0,
            shield_counters: false,
            trigger_counters: false,
            prepared_ever: 0,
            spells_last_turn: [0; 4],
            active_player: starting_player,
            starting_player,
            step: Step::Untap,
            priority: starting_player,
            consecutive_passes: 0,
            players: lives
                .iter()
                .map(|life| PlayerState {
                    life: *life,
                    sideboard: Vec::new(),
                    outside: Vec::new(),
                    library: Vec::new(),
                    hand: Vec::new(),
                    graveyard: Vec::new(),
                    exile: Vec::new(),
                    mana_pool: crate::mana::ManaPool::default(),
                    poison: 0,
                    rad: 0,
                    energy: 0,
                    adventures_in_exile: 0,
                    exile_cast_cards: 0,
                    lands_played_this_turn: 0,
                    turns_begun: 0,
                    began_extra_turn: false,
                    extra_land_plays: 0,
                    flashback_in_graveyard: 0,
                    hand_size_effects: Vec::new(),
                    first_spell: None,
                    drew_from_empty_library: false,
                    lost: None,
                    mulligans_taken: 0,
                    skip_draw: 0,
                    skip_combat: 0,
                    skip_creature_untap: 0,
                    skip_untap: 0,
                    skip_turns: 0,
                    skip_combat_this_turn: 0,
                    skip_combats_turns: 0,
                    fate_skip: 0,
                    combat_mana: 0,
                    turn_mana: crate::mana::ManaPool::default(),
                    treasure_mana: crate::mana::ManaPool::default(),
                    keep_red_turn: false,
                })
                .collect(),
            objects: SlotMap::with_key(),
            battlefield: Vec::new(),
            stack: Vec::new(),
            combat: None,
            effects: Vec::new(),
            replacements: Vec::new(),
            rules: Vec::new(),
            player_rules: Vec::new(),
            cast_bans: Vec::new(),
            cast_caps: Vec::new(),
            name_rules: Vec::new(),
            player_control: Vec::new(),
            extra_after_next: Vec::new(),
            restart: None,
            restart_return: None,
            restarts: 0,
            hand_only_casts: Vec::new(),
            attacked_this_turn: Vec::new(),
            attack_bans: Vec::new(),
            attack_you_bans: Vec::new(),
            attack_bans_until: Vec::new(),
            attack_you_taxes: Vec::new(),
            turn_combat_taxes: Vec::new(),
            turn_mana_shifts: Vec::new(),
            combat_choosers: Vec::new(),
            search_ban_ignored: Vec::new(),
            licids: Vec::new(),
            untargetable: Vec::new(),
            untargetable_groups: Vec::new(),
            player_grants: Vec::new(),
            loyalty_any_time: Vec::new(),
            loyalty_twice: Vec::new(),
            loyalty_again: Vec::new(),
            loyalty_twice_walkers: Vec::new(),
            replacement_sources: 0,
            drawn_before_draw_step: 0,
            set_up_in_first_draw: false,
            control_sources: 0,
            control_effects: 0,
            entered_under: Vec::new(),
            cast_by_other: Vec::new(),
            spell_colors: Vec::new(),
            text_changes: Vec::new(),
            text_active: false,
            kept_at_three: None,
            token_makers: Vec::new(),
            control_dirty: false,
            legendary_count: 0,
            legends: false,
            legends_shift: false,
            renamed: false,
            token_copy_sources: 0,
            cant_sac_sources: 0,
            activated_sources: 0,
            life_cda_sources: 0,
            tap_static_sources: 0,
            cost_change_sources: 0,
            restricted_mana_sources: 0,
            restricted_pool: Vec::new(),
            spent_riders: Vec::new(),
            spent_uncounterable: false,
            uncounterable_spells: Vec::new(),
            mana_trigger_sources: 0,
            eot_mana_triggers: 0,
            tapped_produced: crate::mana::ManaPool::default(),
            turn_static_sources: 0,
            state_trigger_sources: 0,
            mark_sources: 0,
            banding_sources: 0,
            attack_rule_sources: 0,
            grant_sources: 0,
            trigger_grant_sources: 0,
            eot_grants: 0,
            lasting_grants: 0,
            lasting: None,
            linked_durations: 0,
            combat_durations: 0,
            undone_cast: None,
            cast_origin: None,
            undone_actions: 0,
            top_hidden: None,
            exile_abilities: Vec::new(),
            face_down_count: 0,
            turned_face_down: Vec::new(),
            face_statuses: Vec::new(),
            placed_together: Vec::new(),
            room_count: 0,
            top_play_sources: 0,
            top_static_sources: 0,
            zone_type_sources: 0,
            type_static_sources: 0,
            exile_static_sources: 0,
            library_static_sources: 0,
            counter_play_sources: 0,
            exile_on_resolve: Vec::new(),
            exile_then_on_resolve: Vec::new(),
            top_grants: Vec::new(),
            grave_turn_grants: Vec::new(),
            grave_cast_spells: Vec::new(),
            starting_life: 20,
            foreign_activated_sources: 0,
            mana_from_watchers: 0,
            granted_once_sources: 0,
            cast_sources: Vec::new(),
            spell_grants: Vec::new(),
            saga_count: 0,
            player_static_sources: 0,
            granted_player_statics: 0,
            granted_state_triggers: 0,
            mid: crate::state::MidDecision::default(),
            lki: std::collections::HashMap::default(),
            this_way: None,
            paid_costs: Vec::new(),
            craft_exiled: Vec::new(),
            exile_cast_costs: Vec::new(),
            linked_exiles: Vec::new(),
            exile_piles: Vec::new(),
            play_emblems: Vec::new(),
            delve_exiled: Vec::new(),
            melded: Vec::new(),
            merged: Vec::new(),
            merged_left: Vec::new(),
            merged_leaving: false,
            prepared_spells: Vec::new(),
            temp_copies: Vec::new(),
            counter_cap: None,
            except_pairs: Vec::new(),
            linking: None,
            spent_mana: Vec::new(),
            convoked: Vec::new(),
            distributing: Vec::new(),
            moved_source_known: Vec::new(),
            counter_stamps: Vec::new(),
            suspect_stamps: Vec::new(),
            spending: None,
            helped: None,
            convoking: None,
            spent_watchers: 0,
            valiant_watchers: 0,
            player_target_watchers: 0,
            counter_deniers: 0,
            entering_chosen: None,
            unattached_from: Vec::new(),
            secret_choosers: Vec::new(),
            watch_chosen: None,
            object_events: Vec::new(),
            targeted_by_controller: Vec::new(),
            targeted_this_turn: Vec::new(),
            cast_held: Vec::new(),
            delayed_after_move: Vec::new(),
            pending_triggers: Vec::new(),
            delayed_triggers: Vec::new(),
            chosen_links: Vec::new(),
            paradigms: Vec::new(),
            epics: Vec::new(),
            epic_made: Vec::new(),
            trigger_sources: 0,
            lookback: None,
            rng,
            next_timestamp: 1,
            batch_from: 0,
            damage_from: 0,
            damage_totals: Vec::new(),
            damage_run: false,
            damage_ahead: Vec::new(),
            batch_kind: 0,
            held_enters: None,
            entering: Vec::new(),
            entered_at_once: Vec::new(),
            worlds_at_once: Vec::new(),
            world_since: Vec::new(),
            worlds_judged: 0,
            left_until: Vec::new(),
            held_keep: false,
            failed_batches: Vec::new(),
            flow: Flow::BeginStep,
            cleanup_repeat: false,
            end_turn: false,
            extra_turns: Vec::new(),
            no_powerup_extra: Vec::new(),
            skip_untap_extra: Vec::new(),
            skip_untap_turn: false,
            no_powerup_turn: false,
            unpreventable_extra: Vec::new(),
            unpreventable_turn: false,
            extra_turn_now: false,
            effect_controller: None,
            paying_cost: false,
            damage_counters: false,
            life_source: None,
            lifelink_batch: None,
            wither_batch: Vec::new(),
            damage_sacrificed: Vec::new(),
            damage_batch_from: 0,
            damage_results: crate::state::DamageResults::default(),
            damage_open: false,
            damage_frozen: Vec::new(),
            damage_judging: false,
            life_results: None,
            modular_putting: false,
            resume_player: None,
            extra_phases: Vec::new(),
            pending_combat_attackers: None,
            combat_attackers: None,
            resume_step: None,
            combats_this_turn: 0,
            end_steps_this_turn: 0,
            upkeeps_this_turn: 0,
            mains_this_turn: 0,
            late_combats: smallvec::SmallVec::new(),
            late_combats_queued: smallvec::SmallVec::new(),
            late_combat_count: 0,
            no_phase_out: smallvec::SmallVec::new(),
            untapped_lands_at_start: [0; 4],
            declaring_attackers: false,
            first_block_event: false,
            coins_heads: 0,
            extra_steps: Vec::new(),
            upkeep_phase: false,
            result: None,
            log: Vec::new(),
            logging,
            cache: crate::state::DerivedCache::default(),
            casting_face: std::cell::Cell::new(None),
            mana_cache: std::cell::RefCell::new(Default::default()),
            tap_epoch: [0; 2],
            spare_options: Vec::new(),
        }
    }

    // ----- the main loop -------------------------------------------------------

    /// A copy of `flow` to match on. The common steps carry no data and
    /// are made in place; the rest go through the derived `clone` (an
    /// out-of-line match over every variant, 2% of a game when it took
    /// them all).
    #[inline]
    fn flow_now(&self) -> Flow {
        match self.flow {
            Flow::Priority => Flow::Priority,
            Flow::BeginStep => Flow::BeginStep,
            Flow::EndStep => Flow::EndStep,
            _ => self.flow.clone(),
        }
    }

    /// Advance until a decision is needed or the game ends.
    #[allow(clippy::too_many_lines)] // one arm per `Flow` variant
    fn run(&mut self) -> StepResult {
        loop {
            // A decision was needed in the middle of an event: stop here;
            // the `Engine` rolls back and asks (see `Engine::advance`).
            if self.mid.pending.is_some() {
                return StepResult::Decision(self.mid.pending.clone().expect("checked"));
            }
            // CR 727: an ability that restarts the game has finished its
            // resolution's part in this one.
            if self.restart.is_some() {
                self.restart_game();
            }
            if let Some(result) = self.check_game_over() {
                return StepResult::Over(result);
            }
            match self.flow_now() {
                Flow::GameOver => {
                    return StepResult::Over(self.result.unwrap_or(GameResult::Draw));
                }
                Flow::Mulligan { current, .. } => {
                    let mut options = vec![Choice::Keep];
                    let mut labels = Vec::new();
                    if self.player(current).mulligans_taken < MAX_MULLIGANS {
                        options.push(Choice::Mulligan);
                    }
                    // Serum Powder (CR 103.5): `Accept` exiles the hand and
                    // draws that many.
                    if self.mulligan_exile_in_hand(current) {
                        labels = options
                            .iter()
                            .map(|c| {
                                if *c == Choice::Keep {
                                    "keep".to_string()
                                } else {
                                    "mulligan".to_string()
                                }
                            })
                            .collect();
                        options.push(Choice::Accept);
                        labels.push(
                            "exile your hand, then draw that many cards (Serum Powder)".to_string(),
                        );
                    }
                    return StepResult::Decision(Decision {
                        player: current,
                        kind: DecisionKind::Mulligan,
                        options,
                        labels,
                    });
                }
                Flow::Bottoming { current, remaining } => {
                    if remaining == 0 || self.player(current).hand.is_empty() {
                        let bottomed = self.player(current).mulligans_taken;
                        self.emit(Event::HandKept {
                            player: current,
                            bottomed,
                        });
                        let next = self.next_player(current);
                        if next == self.starting_player {
                            self.flow = Flow::OpeningHand { asked: Vec::new() };
                        } else {
                            self.flow = Flow::Bottoming {
                                current: next,
                                remaining: self.player(next).mulligans_taken,
                            };
                        }
                        continue;
                    }
                    let options = self
                        .player(current)
                        .hand
                        .iter()
                        .map(|id| Choice::Bottom(*id))
                        .collect();
                    return StepResult::Decision(Decision {
                        player: current,
                        kind: DecisionKind::Bottom,
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::OpeningHand { asked } => {
                    // CR 103.6a: after mulligans, starting with the starting
                    // player, each player may put cards with such an
                    // ability from their opening hand onto the battlefield.
                    if let Some((player, card)) = self.next_opening_hand_card(&asked) {
                        return StepResult::Decision(Decision {
                            player,
                            kind: DecisionKind::YouMay {
                                def: self.objects[card].def,
                            },
                            options: vec![Choice::Accept, Choice::Decline],
                            labels: Vec::new(),
                        });
                    }
                    if self.turn_number == 0 {
                        self.begin_game();
                    } else {
                        // A set-up position: play begins at its step.
                        self.flow = Flow::BeginStep;
                    }
                }
                Flow::OpeningHandExile { asked, player } => {
                    // "If you do, exile a card from your hand." (Gemstone
                    // Caverns): with an empty hand, nothing.
                    if self.player(player).hand.is_empty() {
                        self.flow = Flow::OpeningHand { asked };
                        continue;
                    }
                    let options = self
                        .player(player)
                        .hand
                        .iter()
                        .map(|id| Choice::Discard {
                            card: *id,
                            def: self.objects[*id].def,
                        })
                        .collect();
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::ChooseCard,
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingUntapType { chosen } => {
                    let active = self.active_player;
                    if chosen.len() < self.untap_type_choices()
                        && let Some(src) = self.untap_type_source()
                    {
                        let def = self.objects[src].def;
                        return StepResult::Decision(Decision {
                            player: active,
                            kind: DecisionKind::ChooseOption { def },
                            options: vec![Choice::Mode(0), Choice::Mode(1), Choice::Mode(2)],
                            labels: vec![
                                "artifact".to_string(),
                                "creature".to_string(),
                                "land".to_string(),
                            ],
                        });
                    }
                    // Those without every chosen type stay tapped.
                    let keep: Vec<ObjId> = self
                        .permanents_of(active)
                        .filter(|id| {
                            self.objects[*id].tapped
                                && self
                                    .characteristics(*id)
                                    .is_some_and(|c| !chosen.iter().all(|t| c.types.contains(*t)))
                        })
                        .collect();
                    if self.next_may_not_untap(active, &[], &keep).is_some() {
                        self.flow = Flow::ChoosingUntap {
                            asked: keep.clone(),
                            keep,
                        };
                        continue;
                    }
                    self.finish_untap(active, &keep, &keep);
                }
                Flow::ChoosingUntap { asked, keep } => {
                    let active = self.active_player;
                    // CR 502.3: under an untap limit the player chooses
                    // which untaps, the first in order first (as unasked).
                    if self.next_may_not_untap_kw(active, &asked).is_none()
                        && let Some(cands) = self.untap_limit_choice(active, &asked, &keep)
                    {
                        return StepResult::Decision(Decision {
                            player: active,
                            kind: DecisionKind::ChooseCard,
                            options: cands
                                .into_iter()
                                .map(|id| Choice::Target(crate::state::Target::Object(id)))
                                .collect(),
                            labels: Vec::new(),
                        });
                    }
                    if let Some(id) = self.next_may_not_untap(active, &asked, &keep) {
                        // "Unscripted" (the first option) untaps it.
                        return StepResult::Decision(Decision {
                            player: active,
                            kind: DecisionKind::YouMay {
                                def: self.objects[id].def,
                            },
                            options: vec![Choice::Decline, Choice::Accept],
                            labels: Vec::new(),
                        });
                    }
                    self.finish_untap(active, &asked, &keep);
                }
                Flow::BeginStep => self.begin_step(),
                Flow::Priority => {
                    // Spells cast while an effect resolved ("you may cast
                    // it without paying its mana cost") are cast now,
                    // before anything else happens.
                    if let Some((p, card, alt)) =
                        self.exile_casts.as_mut().and_then(|e| e.pending.pop())
                    {
                        let uncast = |s: &mut Self| {
                            s.take_own_way(card);
                            s.put_uncast(card, card);
                        };
                        // From exile, the hand (Mad Wizard's Lair), a
                        // graveyard (The Dawning Archaic), or the top of a
                        // library looked at (Planetarium of Wan Shi Tong), or
                        // outside the game (Spawnsire of Ulamog).
                        if self.objects.get(card).is_some_and(|o| {
                            matches!(
                                o.zone,
                                Zone::Exile | Zone::Hand | Zone::Graveyard | Zone::Library
                            ) || o.zone == Zone::Command && self.player(p).outside.contains(&card)
                        }) && !self.cast_forbidden(p)
                        {
                            // CR 712.11a: cast transformed, back face up.
                            let face = self.exile_casts.as_mut().and_then(|e| {
                                let i = e.transformed.iter().position(|(c, _)| *c == card)?;
                                Some(e.transformed.swap_remove(i).1)
                            });
                            // Several paid for at once ("You may cast any
                            // number of the copies.", The Tale of Tamiyo):
                            // one cast first may have spent the mana the
                            // next needed; that one can't be cast now.
                            // Not cast, a copy of a card ceases to exist
                            // (CR 707.12).
                            let def = face.unwrap_or(self.objects[card].def);
                            // Targets are judged again as it is cast (CR
                            // 601.2c): a spell cast before it may have
                            // taken its only one away.
                            // Nor with a split second spell cast before
                            // it on the stack (CR 702.61a).
                            // Nor with what it needs gone to a spell cast
                            // before it (the only creature, sacrificed for
                            // the first of two Village Rites).
                            if self.split_second_on_stack()
                                || !self.pending_castable(p, card, alt, def)
                            {
                                if self.objects[card].cast.copy() {
                                    self.remove_from_game(card);
                                }
                                uncast(self);
                                continue;
                            }
                            // CR 400.11a: a card cast from outside the game
                            // leaves the sideboard.
                            if self.objects[card].zone == Zone::Command {
                                let ps = self.player_mut(p);
                                if let Some(i) = ps.outside.iter().position(|c| *c == card) {
                                    ps.outside.remove(i);
                                    ps.sideboard.remove(i);
                                }
                            }
                            // An Adventure or Omen chosen for it (CR 715.3).
                            let adventure = face.is_some()
                                && matches!(
                                    self.pool.get(self.objects[card].def).layout,
                                    crate::card::Layout::Adventure | crate::card::Layout::Omen
                                );
                            // "by discarding a card rather than paying its
                            // mana cost" for a spell that may give up more:
                            // its own costs are chosen as for a spell cast
                            // without paying its mana cost, the discard
                            // paid beside them (CR 118.9d).
                            let beside = alt == crate::state::AltCast::DiscardCost
                                && self.pool.get(def).may_give_up_more();
                            let alt = if beside {
                                crate::state::AltCast::Free
                            } else {
                                alt
                            };
                            // CR 118.9a: for the alternative cost chosen.
                            let own = self
                                .take_own_way(card)
                                .and_then(|c| self.effect_own_way(p, &c));
                            let spell = self.begin_way(
                                p,
                                own.unwrap_or(cast_way::CastWay {
                                    face,
                                    adventure,
                                    ..cast_way::CastWay::new(card, alt)
                                }),
                            );
                            if beside {
                                self.cast_beside(spell, crate::card::GraveRider::a_discard());
                            }
                        } else {
                            uncast(self);
                        }
                        // The effect's rider went with the cast
                        // (`begin_way` kept it for the payment).
                        if let Some(e) = self.exile_casts.as_mut()
                            && !e.effect_riders.is_empty()
                        {
                            e.effect_riders.retain(|r| r.1 != card);
                        }
                        continue;
                    }
                    if let Some(e) = self.exile_casts.as_mut() {
                        e.if_uncast.clear();
                    }
                    if let Some(e) = self.exile_casts.as_mut()
                        && !e.then_graveyard.is_empty()
                    {
                        let mut rest = std::mem::take(&mut e.then_graveyard);
                        rest.retain(|c| self.is_in(*c, Zone::Library));
                        self.move_all(rest, Zone::Graveyard);
                        continue;
                    }
                    if self.finish_held_resolution() {
                        continue;
                    }
                    if self.sba_loop() {
                        continue; // game-over check first, then re-enter
                    }
                    // "The next time one or more ... enter this turn": used
                    // up by the event it applied to.
                    if !self.replacements.is_empty()
                        && self
                            .replacements
                            .iter()
                            .any(|e| e.next_batch && e.remaining == 0)
                    {
                        self.replacements
                            .retain(|e| !(e.next_batch && e.remaining == 0));
                    }
                    // CR 603.8: state triggers check as a player would
                    // receive priority.
                    if self.state_trigger_sources > 0 {
                        self.check_state_triggers();
                    }
                    // CR 603.3, 117.5: triggered abilities go on the stack
                    // before priority; then the SBA check repeats.
                    if self.put_triggers_on_stack() {
                        continue;
                    }
                    let player = self.priority;
                    let spare = std::mem::take(&mut self.spare_options);
                    let options = self.priority_options(player, spare);
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::PriorityAction,
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingAdditional { spell } => {
                    let Some(obj) = self.objects.get(spell) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    let player = obj.controller;
                    let options = self.additional_cost_options(spell);
                    match options.as_slice() {
                        [] => {
                            // Neither can be paid any more: the cast is
                            // undone (CR 726).
                            self.undo_cast(spell, false);
                        }
                        [Choice::Mode(i)] => {
                            self.objects[spell].cast.set_other_cost(*i == 1);
                            self.flow = self.after_additional(spell);
                        }
                        _ => {
                            return StepResult::Decision(Decision {
                                player,
                                kind: DecisionKind::ChooseAdditionalCost { spell },
                                options,
                                labels: Vec::new(),
                            });
                        }
                    }
                }
                Flow::Suspending { card } => {
                    let player = self.objects[card].owner;
                    let options = match self.pool.get(self.objects[card].def).suspend.as_deref() {
                        Some((_, cost)) => self.suspend_x_options(player, cost),
                        None => Vec::new(),
                    };
                    if options.is_empty() {
                        self.flow = Flow::Priority;
                        continue;
                    }
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::ChooseX { spell: card },
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingFaceUpCost { obj } => {
                    let Some(o) = self.objects.get(obj) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    let def = o.card;
                    return StepResult::Decision(Decision {
                        player: o.controller,
                        kind: DecisionKind::ChooseOption { def },
                        options: vec![Choice::Mode(0), Choice::Mode(1)],
                        labels: vec![
                            "pay its morph or disguise cost".to_string(),
                            "pay its mana cost".to_string(),
                        ],
                    });
                }
                Flow::TurningFaceUp { obj } => {
                    // The card discarded or permanent returned for a
                    // morph cost (CR 702.37e, 116.2b).
                    let Some(cost) = self.face_up_cost(obj) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    let player = self.objects[obj].controller;
                    let (kind, options): (DecisionKind, Vec<Choice>) = if cost.mana.has_x() {
                        // X in the cost (CR 107.3): no other choice joins it.
                        (
                            DecisionKind::ChooseX { spell: obj },
                            self.face_up_x_options(player, obj, &cost),
                        )
                    } else if cost.discard > 0 {
                        (
                            DecisionKind::ChooseDiscardCost { spell: obj },
                            self.discard_candidates(player, cost.discard_filter.as_ref(), obj)
                                .into_iter()
                                .map(|id| Choice::Discard {
                                    card: id,
                                    def: self.objects[id].def,
                                })
                                .collect(),
                        )
                    } else {
                        let Some(SacCost::Filter(f)) = &cost.sacrifice else {
                            unreachable!("a morph cost choosing nothing");
                        };
                        (
                            DecisionKind::ChooseSacrifice { spell: obj },
                            self.sacrifice_candidates(
                                player,
                                f,
                                obj,
                                cost.sacrifices_for(crate::card::PaidFor::Other),
                            )
                            .into_iter()
                            .map(Choice::Sacrifice)
                            .collect(),
                        )
                    };
                    if options.is_empty() {
                        self.flow = Flow::Priority;
                        continue;
                    }
                    return StepResult::Decision(Decision {
                        player,
                        kind,
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingKicker { spell } => {
                    let Some(obj) = self.objects.get(spell) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    let player = obj.controller;
                    let mut options = self.linked_cost_options(spell);
                    // "If this spell was kicked, instead ... target ...":
                    // without targets for the spell unkicked, it must be
                    // kicked (CR 601.2c). So must one that only mana for
                    // the kicked spell's cost pays for (`payable_kicked`).
                    let def = self.pool.get(obj.def);
                    if options.contains(&Choice::Accept)
                        && (def.kicked_drops.is_some()
                            && !self.targets_available(
                                player,
                                def.unkicked_cast_targets(),
                                Some(spell),
                            )
                            || self.restricted_mana_possible()
                                && !def.mana_cost.has_x()
                                && !self.unpaid_optional_payable(spell))
                    {
                        options.retain(|c| *c == Choice::Accept);
                    }
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::Kicker { spell },
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingBuyback { spell } => {
                    let Some(obj) = self.objects.get(spell) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    let player = obj.controller;
                    // "Buyback—Sacrifice a land.": the land, or declining.
                    // "Buyback—Sacrifice three Islands.": one at a time,
                    // declining only before the first.
                    let def = self.pool.get(obj.def);
                    let options = match def.buyback_sacrifice.as_deref() {
                        Some(f) => {
                            let chosen: Vec<ObjId> = self
                                .bargains
                                .iter()
                                .filter(|(s, _)| *s == spell)
                                .map(|(_, p)| *p)
                                .collect();
                            self.sacrifice_candidates(
                                player,
                                f,
                                spell,
                                Some(crate::card::PaidFor::CastOrActivate),
                            )
                            .into_iter()
                            .filter(|c| !chosen.contains(c))
                            .map(Choice::Sacrifice)
                            .chain(chosen.is_empty().then_some(Choice::Decline))
                            .collect()
                        }
                        None => vec![Choice::Accept, Choice::Decline],
                    };
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::Buyback { spell },
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingOffspring { spell } => {
                    let Some(obj) = self.objects.get(spell) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    let player = obj.controller;
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::Offspring { spell },
                        options: vec![Choice::Accept, Choice::Decline],
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingMultikicker { spell } => {
                    let Some(obj) = self.objects.get(spell) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    let player = obj.controller;
                    // Two kickers (CR 702.33f): which were paid, as a kick
                    // count (1 the first, 2 the second, 3 both).
                    let two = self.kicker2_options(spell);
                    let options = if two.is_empty() {
                        (0..=self.multikicker_max(spell)).map(Choice::X).collect()
                    } else {
                        two.into_iter().map(Choice::X).collect()
                    };
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::Multikicker { spell },
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingReplicate { spell } => {
                    let Some(obj) = self.objects.get(spell) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    let player = obj.controller;
                    let options = (0..=self.replicate_max(spell)).map(Choice::X).collect();
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::Replicate { spell },
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingBargain { spell } => {
                    let Some(obj) = self.objects.get(spell) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    let player = obj.controller;
                    let mut options: Vec<Choice> = self
                        .bargain_candidates(player)
                        .into_iter()
                        .map(Choice::Sacrifice)
                        .collect();
                    // Not bargaining may cost more ("costs {2} less to
                    // cast if it's bargained"): only if still payable.
                    if self.spell_payable(player, spell, &self.open_requirements(spell, 0)) {
                        options.push(Choice::Decline);
                    }
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::Bargain { spell },
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingCasualty { spell, instance } => {
                    let Some(obj) = self.objects.get(spell) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    let player = obj.controller;
                    let n = self
                        .spell_casualties(spell)
                        .get(usize::from(instance))
                        .copied()
                        .unwrap_or(0);
                    let mut options: Vec<Choice> = self
                        .casualty_choices(spell, n)
                        .into_iter()
                        .map(Choice::Sacrifice)
                        .collect();
                    options.push(Choice::Decline);
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::Casualty { spell },
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingCasualtyX { spell, max, .. } => {
                    let Some(obj) = self.objects.get(spell) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    return StepResult::Decision(Decision {
                        player: obj.controller,
                        kind: DecisionKind::ChooseX { spell },
                        options: (0..=max).rev().map(Choice::X).collect(),
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingTargetType { spell, .. } => {
                    let Some(obj) = self.objects.get(spell) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    let player = obj.controller;
                    let x = self.x_of(spell);
                    let options: Vec<Choice> = self
                        .target_types(spell)
                        .into_iter()
                        .filter(|(_, n)| *n >= x)
                        .map(|(t, _)| Choice::Subtype(t))
                        .collect();
                    if options.is_empty() {
                        self.undo_cast(spell, false);
                        continue;
                    }
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::ChooseType,
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingGift { spell } => {
                    let Some(obj) = self.objects.get(spell) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    // "If the gift was promised, instead ... target ...":
                    // without targets for the spell unpromised, the gift
                    // must be promised (CR 601.2c, 702.174m).
                    let def = self.pool.get(obj.def);
                    let unpromised = def.kicked_drops.is_none()
                        || self.targets_available(
                            obj.controller,
                            def.unkicked_cast_targets(),
                            Some(spell),
                        );
                    let mut options = vec![Choice::Accept];
                    if unpromised {
                        options.push(Choice::Decline);
                    }
                    return StepResult::Decision(Decision {
                        player: obj.controller,
                        kind: DecisionKind::Gift { spell },
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingTeamwork { spell } => {
                    let Some(obj) = self.objects.get(spell) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    // "If this spell was cast using teamwork, instead ...
                    // target ...": without targets for the spell cast
                    // without it, teamwork must be used (CR 601.2c).
                    let def = self.pool.get(obj.def);
                    let without = def.kicked_drops.is_none()
                        || self.targets_available(
                            obj.controller,
                            def.unkicked_cast_targets(),
                            Some(spell),
                        );
                    let mut options = vec![Choice::Accept];
                    if without {
                        options.push(Choice::Decline);
                    }
                    // "If this spell was cast using teamwork, choose both
                    // instead" (CR 700.2): the modes chose it.
                    match self.linked_cost_answer(spell) {
                        Some(true) => options = vec![Choice::Accept],
                        Some(false) => options = vec![Choice::Decline],
                        None => {}
                    }
                    return StepResult::Decision(Decision {
                        player: obj.controller,
                        kind: DecisionKind::Teamwork { spell },
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingOptionalCost { spell } => {
                    let Some(obj) = self.objects.get(spell) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    let mut options = self.linked_cost_options(spell);
                    // The offer counted "this spell costs {2} less if
                    // evidence was collected" (Bite Down on Crime) as it
                    // would be paid: declining is offered only when the
                    // full cost can still be paid (CR 601.2f).
                    if options.len() > 1 && !self.unpaid_optional_payable(spell) {
                        options.retain(|c| *c == Choice::Accept);
                    }
                    return StepResult::Decision(Decision {
                        player: obj.controller,
                        kind: DecisionKind::OptionalCost { spell },
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingConspire { spell, picking, .. } => {
                    let Some(obj) = self.objects.get(spell) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    // CR 702.78a: whether to pay it, then the two
                    // creatures to tap.
                    let options = if picking {
                        self.conspirators(spell)
                            .into_iter()
                            .map(|c| Choice::Target(Target::Object(c)))
                            .collect()
                    } else {
                        vec![Choice::Accept, Choice::Decline]
                    };
                    return StepResult::Decision(Decision {
                        player: obj.controller,
                        kind: DecisionKind::Conspire { spell },
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingPhyrexian {
                    spell, sacrifice, ..
                } => {
                    let Some(obj) = self.objects.get(spell) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    let player = obj.controller;
                    let options = self
                        .phyrexian_options(spell, sacrifice)
                        .into_iter()
                        .map(Choice::X)
                        .collect();
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::PhyrexianLife { spell },
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingUncounterable { spell, source, .. } => {
                    let (Some(obj), Some(src)) =
                        (self.objects.get(spell), self.objects.get(source))
                    else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    // Accept first: payment spends that mana, as it did
                    // before the caster was asked.
                    return StepResult::Decision(Decision {
                        player: obj.controller,
                        kind: DecisionKind::YouMay { def: src.def },
                        options: vec![Choice::Accept, Choice::Decline],
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingSplice { spell } => {
                    let Some(obj) = self.objects.get(spell) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    let player = obj.controller;
                    let mut options: Vec<Choice> = self
                        .splice_candidates(spell)
                        .into_iter()
                        .map(|id| Choice::Discard {
                            card: id,
                            def: self.objects[id].def,
                        })
                        .collect();
                    if options.is_empty() {
                        self.flow = self.after_splice(spell);
                        continue;
                    }
                    options.push(Choice::Done);
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::Splice { spell },
                        options,
                        labels: Vec::new(),
                    });
                }
                // "you may exile any number of white cards from your hand":
                // done (none) first, then each card that could be chosen.
                Flow::ChoosingHandExile { spell } => {
                    let Some(obj) = self.objects.get(spell) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    let player = obj.controller;
                    let cands = self.hand_exile_candidates(player, spell);
                    if cands.is_empty() {
                        self.flow = self.after_hand_exile(spell);
                        continue;
                    }
                    // Not enough yet for the cost with X 0 (Thalia's tax):
                    // the cast was offered counting on another card.
                    let mut options = Vec::new();
                    let basis = self.open_basis(spell, 0, false, 0);
                    let req = self.cost_of(&basis, &self.cost_changers());
                    let ps = self.player(player);
                    if self.payable(
                        player,
                        &self.spell_sources(spell),
                        &ps.mana_pool,
                        &req,
                        ps.life,
                        None,
                    ) {
                        options.push(Choice::Done);
                    }
                    options.extend(cands.into_iter().map(|id| Choice::Discard {
                        card: id,
                        def: self.objects[id].def,
                    }));
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::ChooseCard,
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingX { spell, discard, .. } => {
                    let Some(obj) = self.objects.get(spell) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    let player = obj.controller;
                    let is_ability = obj.kind == ObjKind::Ability;
                    let mut options = self.x_options(spell);
                    // "{X}, Discard a card with mana value X" (Knollspine
                    // Invocation): X is the discarded card's mana value.
                    if let Some(card) = discard
                        && let Some(a) = obj.ability
                        && let crate::card::AbilityDef::Activated(ab) = self.pool.ability(a.ability)
                        && ab
                            .cost
                            .discard_filter
                            .as_ref()
                            .is_some_and(|f| f.status.mana_value_x)
                        && let Some(c) = self.objects.get(card)
                    {
                        let mv = self.mana_value(c);
                        options.retain(|o| *o == Choice::X(mv));
                    }
                    // "Kicker {X}. X can't be 0." (Thieving Skydiver).
                    if obj.cast.kicked() && self.pool.get(obj.def).kicker_x_nonzero {
                        options.retain(|o| *o != Choice::X(0));
                    }
                    // "X can't be 0." on a spell (Mind Grind, CR 107.3).
                    if !is_ability && self.pool.get(obj.def).x_nonzero {
                        options.retain(|o| *o != Choice::X(0));
                    }
                    // "cast spells with mana value 4 or greater from the top
                    // of your library" (Glarb, Calamity's Augur).
                    if !is_ability {
                        let least = self.top_cast_least_x(spell);
                        options.retain(|o| !matches!(o, Choice::X(x) if *x < least));
                    }
                    if options.is_empty() {
                        // No affordable X has a target its mana value fits
                        // ("with mana value X"): the cast or activation is
                        // undone (CR 726).
                        self.undo_cast(spell, is_ability);
                        continue;
                    }
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::ChooseX { spell },
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::Casting {
                    spell,
                    next_target,
                    sacrifice,
                    discard,
                } => {
                    let Some(obj) = self.objects.get(spell) else {
                        self.flow = Flow::Priority;
                        continue;
                    };
                    let (caster, def) = (obj.controller, obj.def);
                    let is_ability = obj.kind == ObjKind::Ability;
                    if next_target == 0
                        && !is_ability
                        && self.pool.get(def).type_on_cast
                        && self.objects[spell].chosen == crate::state::Chosen::None
                        && self.x_of(spell) > 0
                    {
                        self.flow = Flow::ChoosingTargetType {
                            spell,
                            sacrifice,
                            discard,
                        };
                        continue;
                    }
                    let specs: Vec<TargetSpec> = self.targets_of(spell).to_vec();
                    if next_target >= specs.len() {
                        // CR 601.2d: a division is announced with the
                        // targets.
                        if let Some(d) = self.division_decision(spell) {
                            return StepResult::Decision(d);
                        }
                        if is_ability {
                            // Targets chosen: an activated ability pays its
                            // costs; a triggered one is already on the stack.
                            self.finish_ability_targets(spell, sacrifice, discard);
                            continue;
                        }
                        // CR 601.2h: additional costs that need a choice are
                        // settled after targets, then everything is paid;
                        // an alternative cost's permanent likewise (CR
                        // 118.9).
                        let d = self.pool.get(def);
                        // CR 702.190a: the unblocked attacker sneak returns.
                        if sacrifice.is_none()
                            && self.objects[spell].alt == crate::state::AltCast::Sneak
                        {
                            let own = self.additional_of(spell);
                            let options: Vec<Choice> = self
                                .sneak_returns(caster, own, spell)
                                .into_iter()
                                .map(Choice::Sacrifice)
                                .collect();
                            if options.is_empty() {
                                // CR 733.1, as for an additional cost's
                                // permanent below.
                                self.undo_cast(spell, false);
                                continue;
                            }
                            return StepResult::Decision(Decision {
                                player: caster,
                                kind: DecisionKind::ChooseSacrifice { spell },
                                options,
                                labels: Vec::new(),
                            });
                        }
                        // CR 702.188a: the tapped creature web-slinging
                        // returns.
                        if sacrifice.is_none() && self.cast_web_slinging(spell) {
                            let mana = self.cast_requirements(spell, None).total() > 0;
                            // Those a granted cost can take beside the
                            // spell's own additional cost.
                            let spare = (self.objects[spell].alt == crate::state::AltCast::Granted)
                                .then(|| self.granted_alt_rest(spell))
                                .flatten()
                                .map(|g| {
                                    let own = self.additional_of(spell);
                                    self.picks_beside(caster, &g, own, spell)
                                });
                            let options: Vec<Choice> = self
                                .web_slinging_returns(caster, mana)
                                .into_iter()
                                .filter(|c| spare.as_ref().is_none_or(|s| s.contains(c)))
                                .map(Choice::Sacrifice)
                                .collect();
                            if !options.is_empty() {
                                return StepResult::Decision(Decision {
                                    player: caster,
                                    kind: DecisionKind::ChooseSacrifice { spell },
                                    options,
                                    labels: Vec::new(),
                                });
                            }
                        }
                        // CR 702.188a, 118.9: a granted alternative cost's
                        // permanent ("has web-slinging {G}{W}{U}": a tapped
                        // creature to return), chosen like the card's own.
                        let granted_rest =
                            if self.objects[spell].alt == crate::state::AltCast::Granted {
                                self.granted_alt_rest(spell)
                                    .filter(|c| matches!(c.sacrifice, Some(SacCost::Filter(_))))
                            } else {
                                None
                            };
                        let whole_alt = d
                            .alt_cost
                            .as_ref()
                            .filter(|_| self.objects[spell].alt == crate::state::AltCast::AltCost)
                            .map(|alt| alt.whole_cost());
                        let add = match &whole_alt {
                            _ if granted_rest.is_some() => granted_rest.as_ref().expect("checked"),
                            Some(alt) => alt,
                            None => self.additional_of(spell),
                        };
                        // CR 702.138a: escape may need that card exiled.
                        let escaping =
                            self.objects[spell].alt.kept() == crate::state::AltCast::Escape;
                        if sacrifice.is_none()
                            && let Some(SacCost::Filter(f)) = &add.sacrifice
                            && (add.sacrifice_any == 0 || self.x_of(spell) > 0)
                        {
                            // CR 702.48b: offering's sacrifice likewise.
                            let emerge = self.offered.contains(&spell)
                                || (self.pool.get(self.objects[spell].def).emerge
                                    && self.objects[spell].alt == crate::state::AltCast::AltCost)
                                || (self.objects[spell].alt == crate::state::AltCast::Granted
                                    && self.granted_emerge(spell));
                            // Beam me up's creature likewise.
                            let beside = granted_rest.as_ref().or_else(|| {
                                (self.objects[spell].alt == crate::state::AltCast::BeamMeUp)
                                    .then_some(add)
                            });
                            let spare = beside.map(|c| {
                                self.picks_beside(caster, c, self.own_additional_of(spell), spell)
                            });
                            let options: Vec<Choice> = if add.taps_chosen() {
                                self.tap_first_options(spell, add)
                            } else if emerge {
                                // Only those that leave the rest payable.
                                self.emerge_sacrifices(spell, f)
                            } else {
                                let mut c = self.sacrifice_candidates(
                                    caster,
                                    f,
                                    spell,
                                    add.sacrifices_for(crate::card::PaidFor::CastOrActivate),
                                );
                                // "with mana value X": the X chosen.
                                if add.sacrifice_sets_x() {
                                    let x = self.x_of(spell);
                                    c.retain(|s| self.mana_value(&self.objects[*s]) == x);
                                }
                                // One that leaves the mana payable: with a
                                // Swamp and a Treasure, not the Treasure
                                // for Deadly Dispute.
                                if c.len() > 1 && c.iter().any(|s| self.leaves_for_mana(*s)) {
                                    let req = self.cast_requirements(spell, None);
                                    let sources = self.spell_sources(spell);
                                    let ok: Vec<ObjId> = c
                                        .iter()
                                        .copied()
                                        .filter(|s| {
                                            self.chosen_cost_leaves_mana(
                                                caster,
                                                add,
                                                spell,
                                                &sources,
                                                &req,
                                                Some(*s),
                                            )
                                        })
                                        .collect();
                                    if !ok.is_empty() {
                                        c = ok;
                                    }
                                }
                                if escaping && add.chosen_count() == 1 {
                                    self.escape_picks(spell, &mut c);
                                }
                                c
                            }
                            .into_iter()
                            // One the spell's own additional cost can spare.
                            .filter(|c| spare.as_ref().is_none_or(|s| s.contains(c)))
                            .map(Choice::Sacrifice)
                            .collect();
                            if options.is_empty() {
                                // The cost can't be paid, though the cast was
                                // offered (a total cost that grew with the
                                // card on the stack, or an offer that missed
                                // something): the cast is illegal and is
                                // reversed (CR 733.1), as in `finish_cast`.
                                self.undo_cast(spell, false);
                                continue;
                            }
                            return StepResult::Decision(Decision {
                                player: caster,
                                kind: DecisionKind::ChooseSacrifice { spell },
                                options,
                                labels: Vec::new(),
                            });
                        }
                        if discard.is_none()
                            && (add.discard > 0 || (add.discard_x && self.x_of(spell) > 0))
                        {
                            let mut cands =
                                self.discard_candidates(caster, add.discard_filter.as_ref(), spell);
                            if escaping && add.discard == 1 {
                                self.escape_picks(spell, &mut cands);
                            }
                            self.keep_retrace_discard(caster, spell, &mut cands);
                            let options: Vec<Choice> = cands
                                .into_iter()
                                .map(|id| Choice::Discard {
                                    card: id,
                                    def: self.objects[id].def,
                                })
                                .collect();
                            if options.is_empty() {
                                // CR 733.1, as for a permanent above.
                                self.undo_cast(spell, false);
                                continue;
                            }
                            return StepResult::Decision(Decision {
                                player: caster,
                                kind: DecisionKind::ChooseDiscardCost { spell },
                                options,
                                labels: Vec::new(),
                            });
                        }
                        self.finish_cast(spell, sacrifice, discard);
                        continue;
                    }
                    // A spell is its own source (protection judges its
                    // colors, CR 702.16b).
                    let source = Some(if is_ability {
                        self.objects[spell].ability.map_or(spell, |a| a.source)
                    } else {
                        spell
                    });
                    let spec = specs[next_target];
                    let optional = matches!(spec, TargetSpec::UpTo(_));
                    let chosen = &self.objects[spell].targets;
                    // A variable group (CR 601.2c) takes targets until its
                    // maximum, and may stop once it has its minimum.
                    let many = match spec {
                        TargetSpec::Many(i) => {
                            let (min, max) = self.many_bounds(spell, i);
                            Some((chosen.len().saturating_sub(next_target), min, max))
                        }
                        _ => None,
                    };
                    // Strive: no more targets than the caster can pay for.
                    let strive_capped = !is_ability
                        && many.is_some_and(|(have, ..)| have >= 1)
                        && self.pool.get(def).strive.is_some()
                        && !self.strive_payable(
                            spell,
                            &specs[next_target..],
                            many.map_or(0, |(have, ..)| have),
                        );
                    if strive_capped || many.is_some_and(|(have, _, max)| have >= max) {
                        self.flow = Flow::Casting {
                            spell,
                            next_target: self.end_target_group(spell, next_target),
                            sacrifice,
                            discard,
                        };
                        continue;
                    }
                    // "another target permanent", "up to one other target
                    // artifact": also not one chosen before.
                    let another = self.names_another(spec);
                    // "Any number of target enchanted creatures you control
                    // and up to one other target creature you control"
                    // (Graceful Takedown): the optional "other" target is
                    // chosen before the group (`TargetMap::ups`), and the
                    // group can't name it either.
                    let other_before = |s: TargetSpec| {
                        matches!(spec, TargetSpec::Many(_))
                            && matches!(s, TargetSpec::UpTo(_))
                            && self.names_another(s)
                    };
                    // CR 115.3: one "target" word names different objects
                    // ("two target lands"); a spliced card's targets are
                    // its own words (CR 702.47a).
                    let seg_of = |i| self.target_part(spell, i);
                    let seg = seg_of(next_target);
                    // Separate "target" words of a spell may name the same
                    // object (`CardDef::free_targets`).
                    let free_targets = self.free_targets_of(spell);
                    let free = |i: usize| i < 16 && free_targets & (1 << i) != 0;
                    let mut options: Vec<Choice> = self
                        .legal_targets(caster, spec, source)
                        .into_iter()
                        .filter(|t| {
                            // CR 115.5: an ability can't target itself.
                            *t != Target::Object(spell)
                                && !chosen.iter().enumerate().any(|(i, c)| {
                                    i >= seg
                                        && c == t
                                        && crate::card::spec_for(&specs, i).is_some_and(|s| {
                                            (s == spec && !(free(i) && free(next_target)))
                                                || another
                                                || other_before(s)
                                        })
                                })
                        })
                        .map(Choice::Target)
                        .collect();
                    self.retain_that_player(spell, &specs, spec, &seg_of, &mut options);
                    // An ability's "with mana value X" is judged with the X
                    // announced for it (its source is the permanent).
                    if is_ability
                        && !self.x_values.is_empty()
                        && let Some(x) = self.x_chosen(spell)
                    {
                        options.retain(|c| match c {
                            Choice::Target(t) => {
                                self.is_legal_target_x(caster, spec, *t, source, Some(x))
                            }
                            _ => true,
                        });
                    }
                    // "X target cards from a single graveyard", "up to two
                    // target cards from a single graveyard": the rest come
                    // from the first one's graveyard. A variable group's
                    // first is at its own index; optional targets of one
                    // phrase are consecutive copies of one spec.
                    let first_of_group = match many {
                        Some((have, ..)) if have > 0 => Some(next_target),
                        Some(_) => None,
                        None => (seg..next_target).find(|&i| {
                            specs[i] == spec
                                && !(free(i) && free(next_target))
                                && chosen.get(i).is_some_and(|t| !t.is_none())
                        }),
                    };
                    let single_graveyard = matches!(
                        self.pool.base_spec(spec),
                        TargetSpec::GraveyardCard {
                            who: crate::card::Who::Any,
                            graveyards: false,
                            ..
                        }
                    );
                    // "Exile four target cards from a single graveyard"
                    // (Pestilent Cauldron): the first only from a
                    // graveyard with enough for them all (CR 601.2c: its
                    // ruling, "you must be able to target four cards in a
                    // single graveyard").
                    let group = specs[next_target..]
                        .iter()
                        .take_while(|s| **s == spec)
                        .count();
                    if single_graveyard
                        && first_of_group.is_none()
                        && many.is_none()
                        && !optional
                        && group > 1
                        && !free(next_target)
                    {
                        let owner = |c: &Choice| match c {
                            Choice::Target(Target::Object(id)) => {
                                self.objects.get(*id).map(|o| o.owner)
                            }
                            _ => None,
                        };
                        let owners: Vec<_> = options.iter().map(owner).collect();
                        options.retain(|c| {
                            let o = owner(c);
                            owners.iter().filter(|x| **x == o).count() >= group
                        });
                    }
                    if let Some(first) = first_of_group
                        && single_graveyard
                        && let Some(Target::Object(first)) =
                            self.objects[spell].targets.get(first).copied()
                    {
                        let owner = self.objects.get(first).map(|o| o.owner);
                        options.retain(|c| match c {
                            Choice::Target(Target::Object(id)) => {
                                self.objects.get(*id).map(|o| o.owner) == owner
                            }
                            _ => true,
                        });
                    }
                    // "up to six target creature cards with different
                    // names" (CR 201.2): only a card named unlike those
                    // already chosen for the group.
                    if let TargetSpec::Many(i) = spec
                        && self.pool.many(i).different_names
                    {
                        let names: Vec<crate::card::NameId> = self.objects[spell]
                            .targets
                            .iter()
                            .skip(next_target)
                            .filter_map(|t| match t {
                                Target::Object(id) => Some(self.current_name(*id)),
                                Target::Player(_) => None,
                            })
                            .collect();
                        options.retain(|c| match c {
                            Choice::Target(Target::Object(id)) => {
                                let own = self.current_name(*id);
                                !names.iter().any(|n| self.pool.shares_name(*n, own))
                            }
                            _ => true,
                        });
                    }
                    // "up to one target nonland card of each card type
                    // from your graveyard" (Uldaros Theorix): only a card
                    // that, with those already chosen, leaves each a card
                    // type of its own.
                    if let TargetSpec::Many(i) = spec
                        && self.pool.many(i).each_card_type
                    {
                        let types_of = |id: ObjId| {
                            self.characteristics(id).map_or_else(
                                || {
                                    self.objects
                                        .get(id)
                                        .map_or(crate::card::TypeSet::EMPTY, |o| self.card_types(o))
                                },
                                |c| c.types,
                            )
                        };
                        let mut sets: Vec<crate::card::TypeSet> = self.objects[spell]
                            .targets
                            .iter()
                            .skip(next_target)
                            .filter_map(|t| match t {
                                Target::Object(id) => Some(types_of(*id)),
                                Target::Player(_) => None,
                            })
                            .collect();
                        options.retain(|c| match c {
                            Choice::Target(Target::Object(id)) => {
                                sets.push(types_of(*id));
                                let ok = crate::card::types_distinct(&sets);
                                sets.pop();
                                ok
                            }
                            _ => true,
                        });
                    }
                    // "For each color, return up to one target card of that
                    // color" (All Suns' Dawn): only a card that, with those
                    // already chosen, leaves each a color of its own.
                    if let TargetSpec::Many(i) = spec
                        && self.pool.many(i).each_color
                    {
                        let colors_of = |id: ObjId| {
                            self.characteristics(id).map_or_else(
                                || {
                                    self.objects
                                        .get(id)
                                        .map_or(crate::mana::ColorSet::default(), |o| {
                                            self.pool.get(o.def).colors()
                                        })
                                },
                                |c| c.colors,
                            )
                        };
                        let mut sets: Vec<crate::mana::ColorSet> = self.objects[spell]
                            .targets
                            .iter()
                            .skip(next_target)
                            .filter_map(|t| match t {
                                Target::Object(id) => Some(colors_of(*id)),
                                Target::Player(_) => None,
                            })
                            .collect();
                        options.retain(|c| match c {
                            Choice::Target(Target::Object(id)) => {
                                sets.push(colors_of(*id));
                                let ok = crate::card::colors_distinct(&sets);
                                sets.pop();
                                ok
                            }
                            _ => true,
                        });
                    }
                    // "any number of target creature cards that each have a
                    // different mana value X or less" (Agadeem's
                    // Awakening): only a card whose mana value none of
                    // those already chosen has.
                    if let TargetSpec::Many(i) = spec
                        && let TargetSpec::GraveyardCard { filter, .. } =
                            self.pool.base_spec(self.pool.many(i).spec)
                        && self.pool.filter(filter).status.different_mana_values
                    {
                        let mvs: Vec<u32> = self.objects[spell]
                            .targets
                            .iter()
                            .skip(next_target)
                            .filter_map(|t| match t {
                                Target::Object(id) => self.objects.get(*id),
                                Target::Player(_) => None,
                            })
                            .map(|o| self.mana_value(o))
                            .collect();
                        options.retain(|c| match c {
                            Choice::Target(Target::Object(id)) => self
                                .objects
                                .get(*id)
                                .is_none_or(|o| !mvs.contains(&self.mana_value(o))),
                            _ => true,
                        });
                    }
                    // "any number of target creature cards with total power
                    // 10 or less": the same with powers, which may be
                    // negative.
                    if let TargetSpec::Many(i) = spec
                        && let Some(total) = self.pool.many(i).total_power
                    {
                        let total = i64::from(total.eval(self.x_of(spell)));
                        let used: i64 = self.objects[spell]
                            .targets
                            .iter()
                            .skip(next_target)
                            .map(|t| self.target_power(*t))
                            .sum();
                        options.retain(|c| match c {
                            Choice::Target(t) => used + self.target_power(*t) <= total,
                            _ => true,
                        });
                    }
                    // "up to three target creature cards with total mana
                    // value 3 or less" (CR 601.2c): only a card that keeps
                    // the group's total within the bound.
                    if let TargetSpec::Many(i) = spec
                        && let Some(total) = self.pool.many(i).total_mv
                    {
                        let total = total.eval(self.x_of(spell));
                        let mv = |id: ObjId| self.objects.get(id).map_or(0, |o| self.mana_value(o));
                        let used: u32 = self.objects[spell]
                            .targets
                            .iter()
                            .skip(next_target)
                            .filter_map(|t| match t {
                                Target::Object(id) => Some(mv(*id)),
                                Target::Player(_) => None,
                            })
                            .sum();
                        options.retain(|c| match c {
                            Choice::Target(Target::Object(id)) => used + mv(*id) <= total,
                            _ => true,
                        });
                    }
                    // A cost that depends on the targets: only targets the
                    // caster can still pay for (CR 601.2f comes after
                    // 601.2c, but an unpayable choice would be illegal to
                    // finish).
                    // (A target that costs life, `targeted_life`, too: none
                    // left is an undone cast, not a refill.)
                    let statics = self.pool.target_cost_changes && self.cost_change_sources > 0;
                    let cost_checked = !is_ability
                        && (self.pool.get(def).target_cost.is_some()
                            || self.pool.targeted_life
                            || statics);
                    // What is still to be chosen: of a variable group, the
                    // rest of it too.
                    let later = &specs[(next_target + 1).min(specs.len())..];
                    let (rest, begun) = match many {
                        Some((have, ..)) => (&specs[next_target..], have + 1),
                        None => (later, 0),
                    };
                    // (`target_payable` holds for every target of a spell
                    // without a target cost.)
                    if cost_checked && (self.pool.get(def).target_cost.is_some() || statics) {
                        options.retain(|c| {
                            let Choice::Target(t) = c else { return true };
                            self.target_payable(spell, *t, rest, begun)
                        });
                    }
                    // "collect evidence X, where X is the total mana value
                    // of the permanents this spell targets": only targets
                    // the graveyard can still pay for.
                    if !is_ability
                        && self.pool.get(def).additional.evidence == crate::card::EVIDENCE_TARGETS
                    {
                        let have: u32 = self
                            .evidence_cards(caster, spell)
                            .iter()
                            .map(|(_, mv)| *mv)
                            .sum();
                        options.retain(|c| match c {
                            Choice::Target(Target::Object(id)) => {
                                self.targets_mana_value(spell, Some(*id)) <= have
                            }
                            _ => true,
                        });
                    }
                    // "Spells your opponents cast that target this creature
                    // cost an additional 3 life to cast.": only with that
                    // much life to pay (CR 119.4, 119.8), besides the rest
                    // of the cost and its Phyrexian symbols (CR 601.2f).
                    // Only a permanent with such an ability makes a target
                    // cost life: with none in play, no target is asked
                    // about.
                    if !is_ability
                        && self.pool.targeted_life
                        && self
                            .battlefield
                            .iter()
                            .any(|id| self.pool.get(self.objects[*id].def).targeted_life)
                    {
                        let owed = i32::try_from(self.life_owed(spell)).unwrap_or(i32::MAX);
                        let life = self.payable_cost_life(caster).saturating_sub(owed);
                        // (An emerge cost isn't known before its sacrifice.)
                        let req = self.cast_requirements(spell, None);
                        let symbols = req.phyrexian_count() > 0 && !self.pool.get(def).emerge;
                        let sources = self.spell_sources(spell);
                        options.retain(|c| {
                            let Choice::Target(t) = c else { return true };
                            let need = self.targets_life(spell, Some(*t));
                            if need == 0 {
                                return true;
                            }
                            let left = life.saturating_sub(i32::try_from(need).unwrap_or(i32::MAX));
                            left >= 0
                                && (!symbols
                                    || self.payable(
                                        caster,
                                        &sources,
                                        &self.player(caster).mana_pool,
                                        &req,
                                        left,
                                        None,
                                    ))
                        });
                    }
                    // An ability whose cost depends on its first target
                    // ("costs {1} less if it targets ...").
                    if (next_target == 0 || self.target_costs_in_play())
                        && is_ability
                        && let Some(sa) = self.objects[spell].ability
                        && let crate::card::AbilityDef::Activated(ab) =
                            self.pool.ability(sa.ability)
                        && self.target_reduces(ab)
                    {
                        options.retain(|c| {
                            let Choice::Target(t) = c else { return true };
                            self.ability_target_payable(spell, *t)
                        });
                    }
                    // The Flagbearer rule: with none chosen yet, the last
                    // target that could be a Flagbearer must be one if able.
                    // Only a spell being cast or an ability being activated:
                    // a triggered ability's targets are free (the
                    // Flagbearers' rulings).
                    let triggered = self.objects[spell].ability.is_some_and(|a| {
                        matches!(
                            self.pool.ability(a.ability),
                            crate::card::AbilityDef::Triggered(_)
                        )
                    });
                    let forced = !triggered
                        && self.flagbearer_rule(caster)
                        && self.force_flagbearer(
                            spell,
                            &specs,
                            next_target,
                            caster,
                            source,
                            &mut options,
                        );
                    // Declining that first target ("up to two target ...")
                    // leaves the cost unchanged: only if that is payable.
                    let decline_ok =
                        !cost_checked || self.target_payable(spell, Target::none(), later, 0);
                    if optional && !forced && decline_ok {
                        if options.is_empty() {
                            // Nothing to choose: declined, and the later
                            // targets are still chosen (CR 601.2c).
                            self.objects[spell].targets.push(Target::none());
                            self.flow = Flow::Casting {
                                spell,
                                next_target: next_target + 1,
                                sacrifice,
                                discard,
                            };
                            continue;
                        }
                        options.push(Choice::Done);
                    }
                    if let Some((have, min, _)) = many
                        && have >= min
                        && !forced
                        // Only if what it has so far can be paid for.
                        && decline_ok
                    {
                        if options.is_empty() {
                            self.flow = Flow::Casting {
                                spell,
                                next_target: self.end_target_group(spell, next_target),
                                sacrifice,
                                discard,
                            };
                            continue;
                        }
                        options.push(Choice::Done);
                    }
                    // (Not a card from another graveyard for a "single
                    // graveyard" group: the activation is undone.)
                    if options.is_empty()
                        && many.is_none()
                        && !cost_checked
                        && !(single_graveyard && (group > 1 || first_of_group.is_some()))
                    {
                        // Checked when offered (`targets_available`); keep
                        // going rather than stall if that ever falls short.
                        options = self
                            .legal_targets(caster, spec, source)
                            .into_iter()
                            .map(Choice::Target)
                            .collect();
                        self.retain_that_player(spell, &specs, spec, &seg_of, &mut options);
                        // Still judged with the ability's X ("tap target
                        // creature with power X or less", Entrancing Lyre):
                        // none fits, and the activation is undone.
                        if is_ability
                            && !self.x_values.is_empty()
                            && let Some(x) = self.x_chosen(spell)
                        {
                            options.retain(|c| match c {
                                Choice::Target(t) => {
                                    self.is_legal_target_x(caster, spec, *t, source, Some(x))
                                }
                                _ => true,
                            });
                        }
                    }
                    if options.is_empty() {
                        // Moving the card to the stack changed what is
                        // legal (a power that counts cards in hand): the
                        // cast is undone (CR 726).
                        let _ = def;
                        self.undo_cast(spell, is_ability);
                        continue;
                    }
                    // "any target chosen at random" (Goblin Test Pilot):
                    // no player chooses.
                    if let TargetSpec::Random(_) = spec {
                        let k = rand::Rng::random_range(&mut self.rng, 0..options.len());
                        if let Choice::Target(t) = options[k] {
                            self.objects[spell].targets.push(t);
                        }
                        self.flow = Flow::Casting {
                            spell,
                            next_target: next_target + 1,
                            sacrifice,
                            discard,
                        };
                        continue;
                    }
                    // "target creature of an opponent's choice they
                    // control" (Evangelize): another player chooses.
                    let mut chooser = caster;
                    // "any target of an opponent's choice" (Karplusan
                    // Minotaur).
                    if self.pool.base_spec(spec) == TargetSpec::AnyOpponentChooses {
                        chooser = self.next_player_in_game(caster);
                    }
                    // "any target of their choice" (Pandemonium).
                    if self.pool.base_spec(spec) == TargetSpec::AnyTheirChoice
                        && let Some(p) = self.objects[spell]
                            .ability
                            .and_then(|a| a.trigger_obj)
                            .and_then(|t| {
                                self.objects
                                    .get(t)
                                    .filter(|o| o.zone == Zone::Battlefield)
                                    .or_else(|| self.lki.get(&t).map(|l| &l.object))
                                    .map(|o| o.controller)
                            })
                    {
                        chooser = p;
                    }
                    if let TargetSpec::Filtered(f) | TargetSpec::GraveyardCard { filter: f, .. } =
                        self.pool.base_spec(spec)
                        && let Some(by) = self.pool.filter(f).chooser
                    {
                        chooser = match by {
                            crate::card::TargetChooser::Opponent => {
                                self.next_player_in_game(caster)
                            }
                            crate::card::TargetChooser::ThatPlayer => self.objects[spell]
                                .ability
                                .and_then(|a| a.trigger_player)
                                .unwrap_or(caster),
                            crate::card::TargetChooser::You => caster,
                            crate::card::TargetChooser::DefendingPlayer => {
                                let source = self.objects[spell].ability.map(|a| a.source);
                                self.defending_player(None, source)
                            }
                            crate::card::TargetChooser::TriggeringController
                            | crate::card::TargetChooser::TriggeringControllersFoe => self.objects
                                [spell]
                                .ability
                                .and_then(|a| a.trigger_obj)
                                .and_then(|t| {
                                    self.objects
                                        .get(t)
                                        .or_else(|| self.lki.get(&t).map(|l| &l.object))
                                        .map(|o| o.controller)
                                })
                                .unwrap_or(caster),
                        };
                        // "... one of their opponents controls".
                        if by == crate::card::TargetChooser::TriggeringControllersFoe {
                            options.retain(|c| match c {
                                Choice::Target(Target::Object(id)) => self
                                    .objects
                                    .get(*id)
                                    .is_some_and(|o| o.controller != chooser),
                                _ => true,
                            });
                            if options.is_empty() {
                                self.undo_cast(spell, is_ability);
                                continue;
                            }
                        }
                        // "... they control": that opponent's (CR 601.2c).
                        if by == crate::card::TargetChooser::Opponent
                            && self.pool.filter(f).who == Some(crate::card::Who::Opponents)
                        {
                            options.retain(|c| match c {
                                Choice::Target(Target::Object(id)) => self
                                    .objects
                                    .get(*id)
                                    .is_some_and(|o| o.controller == chooser),
                                _ => true,
                            });
                            if options.is_empty() {
                                self.undo_cast(spell, is_ability);
                                continue;
                            }
                        }
                    }
                    return StepResult::Decision(Decision {
                        player: chooser,
                        kind: DecisionKind::ChooseTarget {
                            spell,
                            index: self.objects[spell].targets.len(),
                        },
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::DeclareAttackers {
                    chosen,
                    incremental,
                } => {
                    let player = self.active_player;
                    let eligible: Vec<ObjId> = self
                        .eligible_attackers(player)
                        .filter(|id| !chosen.contains(id))
                        .collect();
                    // CR 508.1d: creatures that attack each combat if able,
                    // and those a resolved effect requires to attack
                    // (`attack_demands`); not one that would have to pay to
                    // attack (Propaganda), though its controller may.
                    let must: Vec<ObjId> = eligible
                        .iter()
                        .copied()
                        .filter(|id| {
                            let any = self
                                .characteristics(*id)
                                .is_some_and(|c| c.has(Keyword::MustAttack));
                            let demand = self.attack_demand(*id);
                            (any && self.attacks_free(*id, None))
                                || demand.is_some_and(|aim| self.attacks_free(*id, aim))
                        })
                        .collect();
                    // "If a creature you control attacks, this creature also
                    // attacks if able." (Ekundu Cyclops).
                    let must = if incremental && must.is_empty() {
                        self.linked_attackers(&chosen, &eligible)
                    } else {
                        must
                    };
                    if incremental {
                        // "No more than one creature can attack each
                        // combat." (Silent Arbiter).
                        let full = chosen.len() >= self.attacker_cap();
                        let mut options: Vec<Choice> = if full {
                            Vec::new()
                        } else if must.is_empty() {
                            eligible
                                .into_iter()
                                // "can only attack alone": not with others.
                                .filter(|id| {
                                    chosen.is_empty()
                                        || !(self.attacks_only_alone(*id)
                                            || chosen.iter().any(|c| self.attacks_only_alone(*c)))
                                })
                                .filter(|id| {
                                    self.attack_rule_sources == 0 || {
                                        let mut with = chosen.clone();
                                        with.push(*id);
                                        self.attack_set_affordable(&with)
                                    }
                                })
                                .map(Choice::AddAttacker)
                                .collect()
                        } else {
                            must.iter().copied().map(Choice::AddAttacker).collect()
                        };
                        // CR 506.5: a lone creature that can't attack
                        // alone isn't a declaration to stop at while
                        // another could join it.
                        // "must attack you ... with at least one creature"
                        // (Trove of Temptation): not with none while one
                        // could.
                        if full
                            || (must.is_empty()
                                && (options.is_empty()
                                    || !(self.attacks_alone_illegally(&chosen)
                                        || (chosen.is_empty()
                                            && self.at_least_one_attacker()
                                            && options.iter().any(|c| {
                                                matches!(c, Choice::AddAttacker(id)
                                                    if self.attacks_free(*id, None))
                                            })))))
                        {
                            options.push(Choice::Done);
                        }
                        return StepResult::Decision(Decision {
                            player,
                            kind: DecisionKind::DeclareAttackers,
                            options,
                            labels: Vec::new(),
                        });
                    }
                    if eligible.len() > 10 || (1usize << eligible.len()) > MAX_SET_OPTIONS {
                        self.flow = Flow::DeclareAttackers {
                            chosen,
                            incremental: true,
                        };
                        continue;
                    }
                    // "No more than one creature can attack each combat."
                    // (Silent Arbiter): one of those that must attack does
                    // (CR 508.1d: as many requirements as possible).
                    let cap = self.attacker_cap();
                    let one = must.len() > cap;
                    let mut options: Vec<Choice> = subsets(&eligible)
                        .into_iter()
                        .filter(|set| {
                            if one {
                                set.len() == cap && set.iter().all(|a| must.contains(a))
                            } else {
                                must.iter().all(|m| set.contains(m))
                            }
                        })
                        .filter(|set| {
                            self.set_legal(set, false)
                                && !self.attacks_alone_illegally(set)
                                && !self.combat.as_ref().is_some_and(|c| c.attack_refused(set))
                        })
                        .filter(|set| self.attack_set_affordable(set))
                        .filter(|set| {
                            self.linked_attackers(set, &eligible).is_empty()
                                && !self.linked_attacker_displaced(set, &eligible)
                        })
                        .map(Choice::Attackers)
                        .collect();
                    // The creatures that must attack can't all (no legal
                    // declaration has them): any legal one.
                    if options.is_empty() {
                        options = subsets(&eligible)
                            .into_iter()
                            .filter(|set| {
                                self.set_legal(set, false)
                                    && !self.attacks_alone_illegally(set)
                                    && !self.combat.as_ref().is_some_and(|c| c.attack_refused(set))
                            })
                            .filter(|set| self.attack_set_affordable(set))
                            .map(Choice::Attackers)
                            .collect();
                    }
                    // "must attack you ... with at least one creature"
                    // (Trove of Temptation): no empty declaration while
                    // another is possible.
                    if self.at_least_one_attacker()
                        && options.iter().any(|c| {
                            matches!(c, Choice::Attackers(s) if !s.is_empty()
                                    && s.iter().all(|id| self.attacks_free(*id, None)))
                        })
                    {
                        options.retain(|c| !matches!(c, Choice::Attackers(s) if s.is_empty()));
                    }
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::DeclareAttackers,
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::FormBands { band, led } => {
                    if band.is_empty() {
                        match self.band_leader(&led) {
                            Some(l) => {
                                self.flow = Flow::FormBands { band: vec![l], led };
                            }
                            None => self.announce_attackers(),
                        }
                        continue;
                    }
                    let candidates = self.band_candidates(&band);
                    if candidates.is_empty() {
                        self.close_band(band, led);
                        continue;
                    }
                    // `Done` first: unscripted, no band.
                    let mut options = vec![Choice::Done];
                    options.extend(candidates.into_iter().map(Choice::AddAttacker));
                    return StepResult::Decision(Decision {
                        player: self.active_player,
                        kind: DecisionKind::FormBand { leader: band[0] },
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::AttackTargets { chosen, remaining } => {
                    let Some(attacker) = remaining.first().copied() else {
                        self.finish_attackers_with(chosen);
                        continue;
                    };
                    let player = self.active_player;
                    let defender = self.opponent(player);
                    let mut options = vec![Choice::AttackTarget(Target::Player(defender))];
                    // CR 701.15b: a goaded creature attacks a player other
                    // than those who goaded it if able; it can always
                    // attack the defending player unless that player goaded
                    // it, so then only that player.
                    let goaders = self.goaders(attacker);
                    if goaders.is_empty() || goaders.contains(&defender) {
                        options.extend(
                            self.planeswalkers_of(defender)
                                .map(|pw| Choice::AttackTarget(Target::Object(pw))),
                        );
                    }
                    options.extend(
                        self.attackable_battles(defender)
                            .map(|b| Choice::AttackTarget(Target::Object(b))),
                    );
                    // "Creatures with flying can't attack you" (CR 508.1c).
                    // (A goaded creature left nothing to attack keeps
                    // the player, the requirement it can't escape.)
                    if (self.player_static_sources > 0 || !self.attack_bans.is_empty()
                        || !self.attack_bans_until.is_empty())
                        && options.iter().any(|c| {
                            matches!(c, Choice::AttackTarget(t) if !self.attack_banned(attacker, *t))
                        })
                    {
                        options.retain(|c| match c {
                            Choice::AttackTarget(t) => !self.attack_banned(attacker, *t),
                            _ => true,
                        });
                    }
                    // "must attack you or a planeswalker you control with at
                    // least one creature" (Trove of Temptation): the last
                    // attacker to choose, none of the others attacking the
                    // player or a planeswalker, doesn't attack a battle.
                    if remaining.len() == 1
                        && self.at_least_one_attacker()
                        && !chosen.iter().any(|(_, t)| match t {
                            Target::Player(_) => true,
                            Target::Object(o) => self
                                .characteristics(*o)
                                .is_some_and(|c| c.is_planeswalker()),
                        })
                    {
                        options.retain(|c| match c {
                            Choice::AttackTarget(Target::Object(o)) => self
                                .characteristics(*o)
                                .is_some_and(|c| c.is_planeswalker()),
                            _ => true,
                        });
                    }
                    // "attacks you if able", "attack Gideon Jura if able"
                    // (CR 508.1d): only that, while it can be attacked.
                    if let Some(Some(aim)) = self.attack_demand(attacker)
                        && options.contains(&Choice::AttackTarget(aim))
                        && self.attacks_free(attacker, Some(aim))
                    {
                        options.retain(|c| *c == Choice::AttackTarget(aim));
                    }
                    // "No more than two creatures can attack you each combat."
                    // (Crawlspace).
                    if chosen
                        .iter()
                        .filter(|(_, t)| *t == Target::Player(defender))
                        .count()
                        >= self.attack_player_limit(defender)
                    {
                        options.retain(|c| *c != Choice::AttackTarget(Target::Player(defender)));
                        if options.is_empty() {
                            let remaining = remaining[1..].to_vec();
                            self.flow = Flow::AttackTargets { chosen, remaining };
                            continue;
                        }
                    }
                    // "No more than one creature can attack this
                    // planeswalker each combat." (Tomik, Orzhov Lawmage):
                    // one already chosen to attack it leaves it out.
                    if self.player_static_sources > 0 && !chosen.is_empty() {
                        options.retain(|c| match c {
                            Choice::AttackTarget(t @ Target::Object(pw)) => {
                                !(chosen.iter().any(|(_, at)| at == t)
                                    && self.one_attacker_limit(*pw))
                            }
                            _ => true,
                        });
                        // Small creatures under Reverence can attack only
                        // the planeswalker, and another already does: this
                        // one can't attack (CR 508.1c).
                        if options.is_empty() {
                            let remaining = remaining[1..].to_vec();
                            self.flow = Flow::AttackTargets { chosen, remaining };
                            continue;
                        }
                    }
                    // CR 508.1d, 508.1h: only targets whose taxes can be
                    // paid, the attackers still to choose attacking what
                    // costs least.
                    if self.attack_rule_sources > 0 && options.len() > 1 {
                        self.affordable_attack_targets(
                            attacker,
                            &chosen,
                            &remaining[1..],
                            &mut options,
                        );
                    }
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::ChooseAttackTarget { attacker },
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::DeclareBlockers {
                    chosen,
                    incremental,
                } => {
                    let player = self.opponent(self.active_player);
                    let attackers: Vec<ObjId> = self
                        .combat
                        .as_ref()
                        .map(|c| c.attackers.iter().map(|a| a.id).collect())
                        .unwrap_or_default();
                    let all_blockers: Vec<ObjId> = self.eligible_blockers(player).collect();
                    // CR 509.1c: requirements; usually none.
                    let reqs = self.block_requirements(&attackers, &all_blockers);
                    // Blockers that can still block another attacker, with
                    // how many more (CR 509.1a).
                    let mut blockers = Vec::new();
                    let mut caps = Vec::new();
                    for b in all_blockers {
                        let used = chosen.iter().filter(|(bl, _)| *bl == b).count();
                        let cap = self.block_capacity(b);
                        if used < cap {
                            blockers.push(b);
                            caps.push(cap - used);
                        }
                    }
                    // Per blocker, the attackers it may (still) block.
                    let can_block: Vec<Vec<ObjId>> = blockers
                        .iter()
                        .map(|b| {
                            attackers
                                .iter()
                                .copied()
                                .filter(|a| !chosen.contains(&(*b, *a)) && self.can_block(*b, *a))
                                .collect()
                        })
                        .collect();
                    if incremental {
                        let mut options = Vec::new();
                        // CR 509.1c, greedily: while some block obeys another
                        // requirement, only such blocks are offered and the
                        // declaration can't stop. (Exact for lures and
                        // creatures that block if able; "must be blocked"
                        // shared among blockers is left to the player.)
                        let mut improving = Vec::new();
                        let obeyed = (!reqs.is_empty()).then(|| reqs.obeyed(&chosen));
                        for (b, attackers_for_b) in blockers.iter().zip(&can_block) {
                            for a in attackers_for_b {
                                let mut trial = chosen.clone();
                                trial.push((*b, *a));
                                if self.block_set_completable(&trial, &blockers, &can_block) {
                                    let choice = Choice::AddBlock {
                                        blocker: *b,
                                        attacker: *a,
                                    };
                                    if obeyed.is_some_and(|n| reqs.obeyed(&trial) > n)
                                        && self.block_tax(&trial) <= self.block_tax(&chosen)
                                    {
                                        improving.push(choice.clone());
                                    }
                                    options.push(choice);
                                }
                            }
                        }
                        if !improving.is_empty() {
                            options = improving;
                        } else if self.block_set_legal(&chosen)
                            && !self
                                .combat
                                .as_ref()
                                .is_some_and(|c| c.blocks_refused(&chosen))
                        {
                            options.push(Choice::Done);
                        }
                        if options.is_empty() {
                            // Painted into a corner (menace); drop illegal blocks and finish.
                            let fixed: Vec<(ObjId, ObjId)> = chosen
                                .iter()
                                .copied()
                                .filter(|(_, a)| {
                                    chosen.iter().filter(|(_, a2)| a2 == a).count()
                                        >= self.min_blockers(*a)
                                })
                                .collect();
                            self.finish_blocks(fixed);
                            continue;
                        }
                        return StepResult::Decision(Decision {
                            player,
                            kind: DecisionKind::DeclareBlockers,
                            options,
                            labels: Vec::new(),
                        });
                    }
                    // Saturating: with many blockers the product overflows
                    // and would wrap to a small number.
                    let combos: usize = can_block.iter().zip(&caps).fold(1usize, |n, (v, cap)| {
                        n.saturating_mul(block_choices(v.len(), *cap))
                    });
                    if combos > MAX_SET_OPTIONS {
                        self.flow = Flow::DeclareBlockers {
                            chosen,
                            incremental: true,
                        };
                        continue;
                    }
                    let mut sets: Vec<Vec<(ObjId, ObjId)>> =
                        block_assignments(&blockers, &can_block, &caps)
                            .into_iter()
                            .filter(|s| self.block_set_legal(s))
                            .filter(|s| !self.combat.as_ref().is_some_and(|c| c.blocks_refused(s)))
                            .collect();
                    if !reqs.is_empty() {
                        // CR 509.1c: only declarations obeying the most
                        // requirements any restriction-abiding one can. None
                        // is required that has a cost to pay, though one that
                        // obeys as many may be chosen.
                        let best = sets
                            .iter()
                            .filter(|s| self.block_tax(s) == 0)
                            .map(|s| reqs.obeyed(s))
                            .max()
                            .unwrap_or(0);
                        sets.retain(|s| reqs.obeyed(s) >= best);
                    }
                    if sets.is_empty() {
                        unreachable!("no legal block declaration");
                    }
                    let options = sets.into_iter().map(Choice::Blocks).collect();
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::DeclareBlockers,
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::AssignDamage { queue, assigned } => {
                    let Some(attacker) = queue.first().copied() else {
                        self.deal_combat_damage(assigned);
                        continue;
                    };
                    let player = self.damage_assigner(attacker);
                    let options: Vec<Choice> = self
                        .damage_divisions(attacker, &assigned)
                        .into_iter()
                        .map(Choice::Division)
                        .collect();
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::AssignCombatDamage { attacker },
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::Discarding => {
                    let p = self.active_player;
                    let max = self.max_hand_size(p);
                    let ps = self.player(p);
                    if ps.hand.len() <= max {
                        self.finish_cleanup();
                        continue;
                    }
                    let options = ps
                        .hand
                        .iter()
                        .map(|id| Choice::Discard {
                            card: *id,
                            def: self.objects[*id].def,
                        })
                        .collect();
                    return StepResult::Decision(Decision {
                        player: p,
                        kind: DecisionKind::Discard,
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::OrderTriggers { player } => {
                    let mine = self.triggers_of(player);
                    if mine.len() <= 1 {
                        // Nothing left to order.
                        self.flow = Flow::Priority;
                        continue;
                    }
                    let options: Vec<Choice> = mine.into_iter().map(Choice::Trigger).collect();
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::OrderTriggers,
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::ChoosingMode { spell, .. } => {
                    let player = self.objects[spell].controller;
                    let options = self.mode_options(spell);
                    if options.is_empty() {
                        // No mode can be chosen (CR 700.2a): the cast is
                        // illegal and is undone (CR 733.1), as a spell
                        // with no legal target is; a modal triggered
                        // ability is removed (CR 603.3c). The offer tests
                        // for a mode with its targets, so this is a cast
                        // that was not offered or one the move to the
                        // stack changed.
                        let is_ability = self.objects[spell].kind == ObjKind::Ability;
                        self.undo_cast(spell, is_ability);
                        continue;
                    }
                    // "choose one at random" (Outlaws' Merriment, CR 700.2):
                    // the game picks among the modes that can be chosen.
                    if self
                        .modes_of(spell)
                        .is_some_and(|m| m.first().is_some_and(|m| m.random))
                    {
                        let i = rand::Rng::random_range(&mut self.rng, 0..options.len());
                        let choice = options[i].clone();
                        self.apply_choice(player, choice);
                        continue;
                    }
                    return StepResult::Decision(Decision {
                        player,
                        kind: DecisionKind::ChooseMode { spell },
                        options,
                        labels: Vec::new(),
                    });
                }
                Flow::EndStep => self.end_step(),
            }
        }
    }

    #[allow(clippy::too_many_lines)] // one arm per (`Flow`, `Choice`) pair
    fn apply_choice(&mut self, player: PlayerId, choice: Choice) {
        // A land played, a spell cast or an ability activated was offered:
        // no "can't" rule forbids it.
        debug_assert!(
            !(matches!(self.flow, Flow::Priority)
                && (choice.card().is_some() || matches!(choice, Choice::Activate { .. })))
                || !self.choice_prohibited(player, &choice),
            "a forbidden action was chosen: {choice:?}"
        );
        match (self.flow_now(), choice) {
            // "... you may exile all the cards from your hand, then draw
            // that many cards." (Serum Powder): the same player decides
            // again.
            (Flow::Mulligan { current, .. }, Choice::Accept) => {
                debug_assert_eq!(current, player);
                let hand = self.player(current).hand.clone();
                let n = hand.len();
                for id in hand {
                    self.move_object(id, Zone::Exile, false);
                }
                for _ in 0..n {
                    self.draw(current);
                }
            }
            (
                Flow::Mulligan {
                    mut kept,
                    mut mulled,
                    mut decided,
                    current,
                },
                c @ (Choice::Keep | Choice::Mulligan),
            ) => {
                debug_assert_eq!(current, player);
                let i = current.index();
                decided[i] = true;
                if c == Choice::Keep {
                    kept[i] = true;
                } else {
                    mulled[i] = true;
                }
                // Next undecided player this round, in turn order.
                let mut next = self.next_player(current);
                let mut found = None;
                for _ in 0..self.num_players() {
                    if !kept[next.index()] && !decided[next.index()] {
                        found = Some(next);
                        break;
                    }
                    next = self.next_player(next);
                }
                if let Some(next) = found {
                    self.flow = Flow::Mulligan {
                        kept,
                        mulled,
                        decided,
                        current: next,
                    };
                    return;
                }
                // Round over: everyone who mulliganed does so simultaneously.
                for (i, _) in mulled.iter().enumerate().filter(|(_, m)| **m) {
                    {
                        let p = PlayerId(u8::try_from(i).unwrap_or(0));
                        let hand = std::mem::take(&mut self.player_mut(p).hand);
                        for id in hand {
                            self.player_mut(p).hand.push(id);
                            self.move_object(id, Zone::Library, true);
                        }
                        self.shuffle_library(p);
                        for _ in 0..7 {
                            self.draw(p);
                        }
                        self.player_mut(p).mulligans_taken += 1;
                        let count = self.player(p).mulligans_taken;
                        self.emit(Event::MulliganTaken { player: p, count });
                    }
                }
                if kept.iter().all(|k| *k) {
                    let s = self.starting_player;
                    self.flow = Flow::Bottoming {
                        current: s,
                        remaining: self.player(s).mulligans_taken,
                    };
                } else {
                    let mut first = self.starting_player;
                    while kept[first.index()] {
                        first = self.next_player(first);
                    }
                    self.flow = Flow::Mulligan {
                        kept,
                        mulled: [false; 2],
                        decided: [false; 2],
                        current: first,
                    };
                }
            }
            // Storage Matrix: artifact, creature, or land.
            (Flow::ChoosingUntapType { mut chosen }, Choice::Mode(k)) => {
                use crate::card::CardType;
                chosen.push(match k {
                    0 => CardType::Artifact,
                    1 => CardType::Creature,
                    _ => CardType::Land,
                });
                self.flow = Flow::ChoosingUntapType { chosen };
            }
            // "You may choose not to untap this creature": `Accept` keeps it
            // tapped.
            (
                Flow::ChoosingUntap {
                    mut asked,
                    mut keep,
                },
                c @ (Choice::Accept | Choice::Decline),
            ) => {
                if let Some(id) = self.next_may_not_untap(self.active_player, &asked, &keep) {
                    asked.push(id);
                    if c == Choice::Accept {
                        keep.push(id);
                    }
                }
                self.flow = Flow::ChoosingUntap { asked, keep };
            }
            // Under an untap limit, the permanent chosen to untap.
            (
                Flow::ChoosingUntap { mut asked, keep },
                Choice::Target(crate::state::Target::Object(id)),
            ) => {
                asked.push(id);
                self.flow = Flow::ChoosingUntap { asked, keep };
            }
            (Flow::OpeningHand { mut asked }, c @ (Choice::Accept | Choice::Decline)) => {
                if let Some((p, card)) = self.next_opening_hand_card(&asked) {
                    asked.push(card);
                    let def = self.objects[card].def;
                    let reveal = self.pool.get(def).abilities.iter().find_map(|a| match a {
                        crate::card::AbilityDef::OpeningHandReveal(id) => Some(*id),
                        _ => None,
                    });
                    let rider = self.pool.get(def).abilities.iter().find_map(|a| match a {
                        crate::card::AbilityDef::OpeningHandWith(r) => Some(*r),
                        _ => None,
                    });
                    // "... with a luck counter on it. If you do, exile a
                    // card from your hand." (Gemstone Caverns).
                    if let (Choice::Accept, Some(r)) = (&c, rider) {
                        self.put_onto_battlefield_with(
                            card,
                            p,
                            replace::Enter {
                                counters: r.counter.map(|k| (k, 1)),
                                ..replace::Enter::default()
                            },
                        );
                        self.flow = if r.exile_card {
                            Flow::OpeningHandExile { asked, player: p }
                        } else {
                            Flow::OpeningHand { asked }
                        };
                        return;
                    }
                    match (c, reveal) {
                        // "You may reveal this card from your opening hand.
                        // If you do, at the beginning of the first upkeep,
                        // ...": revealed, the card leaves a delayed
                        // trigger behind (CR 603.7).
                        (Choice::Accept, Some(ability)) => {
                            self.reveal_in_hand(card);
                            self.delayed_triggers.push(crate::state::DelayedTrigger {
                                controller: p,
                                ability: crate::state::StackAbility {
                                    ability,
                                    source: card,
                                    def,
                                    trigger_obj: None,
                                    trigger_player: None,
                                    trigger_amount: 0,
                                },
                                this_turn: false,
                                forever: false,
                                watch_source: false,
                                turn: self.turn_number,
                                until: crate::state::DelayedUntil::ThisTurn,
                                chosen: crate::state::Chosen::None,
                            });
                        }
                        (Choice::Accept, None) => {
                            self.move_object(card, Zone::Battlefield, true);
                        }
                        _ => {}
                    }
                }
                self.flow = Flow::OpeningHand { asked };
            }
            (Flow::OpeningHandExile { asked, player }, Choice::Discard { card: id, .. })
                if self.player(player).hand.contains(&id) =>
            {
                self.move_object(id, Zone::Exile, false);
                self.flow = Flow::OpeningHand { asked };
            }
            (Flow::Bottoming { current, remaining }, Choice::Bottom(id)) => {
                self.move_object(id, Zone::Library, false);
                self.flow = Flow::Bottoming {
                    current,
                    remaining: remaining.saturating_sub(1),
                };
            }
            (Flow::Priority, Choice::Pass) => {
                self.emit(Event::Pass { player });
                self.consecutive_passes += 1;
                if usize::from(self.consecutive_passes) >= self.players_in_game().count() {
                    self.consecutive_passes = 0;
                    if self.stack.is_empty() {
                        self.flow = Flow::EndStep;
                    } else {
                        self.resolve_top();
                        self.priority = self.active_player;
                        self.flow = Flow::Priority;
                        if self.end_turn {
                            self.end_turn = false;
                            self.skip_to_cleanup();
                        }
                    }
                } else {
                    self.priority = self.next_player_in_game(player);
                }
            }
            (Flow::Priority, Choice::PlayLand(id)) => self.play_land(player, id),
            (Flow::Priority, Choice::Unlock { obj, door }) => {
                // CR 709.5e: a special action; the player keeps priority.
                let half = self
                    .pool
                    .get(self.objects[obj].def)
                    .doors
                    .as_deref()
                    .map(|d| d.half(door));
                if let Some(half) = half {
                    let cost = self.pool.get(half).mana_cost.clone();
                    let req = self.unlock_cost(player, &cost);
                    let kind = crate::card::SpendWays(crate::card::SpendWays::UNLOCK);
                    let sources = self.special_sources(player, kind, &req);
                    self.pay_from(player, &req, &sources, None);
                    self.unlock(obj, door);
                }
                self.give_priority(player);
            }
            (Flow::Priority, Choice::IgnoreSearchBan(src)) => {
                // A special action (Leonin Arbiter's rulings); the player
                // keeps priority.
                if let Some((_, pay)) = self
                    .search_bans_payable(player)
                    .into_iter()
                    .find(|(s, _)| *s == src)
                {
                    let cost = crate::mana::ManaCost::generic(pay);
                    self.pay(player, &cost.requirements(0));
                    self.search_ban_ignored.push((player, src));
                    self.bump();
                } else if let Some((_, cost)) = self
                    .licids_payable(player)
                    .into_iter()
                    .find(|(l, _)| *l == src)
                {
                    // CR 116.2c: a Licid's effect ended the same way.
                    let req = self.special_cost(player, cost.requirements(0));
                    self.pay(player, &req);
                    self.end_licid(player, src);
                    self.bump();
                }
                self.give_priority(player);
            }
            (Flow::Priority, Choice::TurnFaceUp(id)) => {
                // CR 116.2b: a special action; the player keeps priority.
                // A manifested or cloaked card with morph: its morph cost
                // or its mana cost (CR 701.40c, 701.58c), asked when both
                // can be paid.
                if let Some(mana) = self.face_up_mana_cost(id) {
                    let sources = self.mana_sources(player);
                    let by_mana = self.face_up_payable(player, id, &mana, &sources);
                    let by_morph = self
                        .face_up_cost(id)
                        .is_some_and(|c| self.face_up_payable(player, id, &c, &sources));
                    if by_mana && by_morph {
                        self.flow = Flow::ChoosingFaceUpCost { obj: id };
                        return;
                    }
                    if by_mana {
                        self.pay_face_up(player, id, &mana, None, 0, false);
                        self.give_priority(player);
                        return;
                    }
                }
                self.turn_face_up_by_morph(player, id);
            }
            (Flow::ChoosingFaceUpCost { obj }, Choice::Mode(k)) => {
                self.flow = Flow::Priority;
                if k == 1 {
                    if let Some(mana) = self.face_up_mana_cost(obj) {
                        self.pay_face_up(player, obj, &mana, None, 0, false);
                    }
                    self.give_priority(player);
                } else {
                    self.turn_face_up_by_morph(player, obj);
                }
            }
            (Flow::Priority, Choice::CastFace { card, .. })
                if self.objects[card].zone == Zone::Battlefield =>
            {
                self.cast_prepared(player, card);
            }
            (Flow::Priority, Choice::CastFace { card, face })
                if self.land_face(card, face).is_some() =>
            {
                // CR 712.12: a modal double-faced card played as its back
                // face enters with that face up.
                if let Some(f) = self.land_face(card, face) {
                    self.objects[card].def = f;
                }
                self.play_land(player, card);
            }
            // Every way to cast a card from priority (`cast_way`): one
            // description of it, one way to begin the cast.
            (
                Flow::Priority,
                choice @ (Choice::CastEvoke(_)
                | Choice::CastDash(_)
                | Choice::CastSneak(_)
                | Choice::CastImpending(_)
                | Choice::CastWebSlinging(_)
                | Choice::CastHarmonize { .. }
                | Choice::CastFree(_)
                | Choice::CastFreePrototyped(_)
                | Choice::CastPermitted(_)
                | Choice::CastFlashback(_)
                | Choice::CastEscaped(_)
                | Choice::CastOffered { .. }
                | Choice::CastWarp(_)
                | Choice::CastBestow(_)
                | Choice::CastMutate(_)
                | Choice::CastOverload(_)
                | Choice::CastAwaken(_)
                | Choice::CastDisturb(_)
                | Choice::CastAlt(_)
                | Choice::CastFaceAlt { .. }
                | Choice::CastFaceFree { .. }
                | Choice::CastFaceDown(_)
                | Choice::CastFace { .. }
                | Choice::Cast(_)),
            ) => {
                self.cast_choice(player, &choice);
            }
            (Flow::Priority, Choice::Suspend(id)) => {
                // CR 702.62a, 116.2f: a special action; the player keeps
                // priority.
                // "Suspend X": the player chooses X first.
                if self
                    .pool
                    .get(self.objects[id].def)
                    .suspend
                    .as_deref()
                    .is_some_and(|s| s.0 == 0)
                {
                    self.flow = Flow::Suspending { card: id };
                    return;
                }
                self.suspend_card(player, id, 0);
                self.give_priority(player);
            }
            (Flow::Priority, Choice::Foretell(id)) => {
                // CR 702.143a, 116.2h: a special action for {2}, which
                // mana restricted to foretelling may pay (CR 106.6).
                let sources = self.foretell_sources(player);
                self.pay_from(
                    player,
                    &self.foretell_cost(player).requirements(0),
                    &sources,
                    None,
                );
                let new = self.move_object(id, Zone::Exile, true);
                self.objects[new].alt = crate::state::AltCast::Foretold;
                // Exiled face down; its owner may look at it (CR 702.143a,
                // 406.3).
                self.turn_face_down_in_exile(new, crate::card::ExileFace::Look, player);
                self.player_mut(player).adventures_in_exile += 1;
                self.exile_casts
                    .get_or_insert_with(Box::default)
                    .foretold_this_turn
                    .push(new);
                self.queue_foretell_triggers(player);
                self.give_priority(player);
            }
            (Flow::Priority, Choice::Plot(id)) => {
                // CR 702.170a-b: a special action; the player keeps
                // priority.
                let def = self.pool.get(self.objects[id].def);
                // From the top of the library (Fblthp): its plot cost or
                // its mana cost, with no hand's discount.
                if self.objects[id].zone == Zone::Library {
                    if let Some(cost) = self.top_plot_cost(player, id) {
                        let req = self.special_cost(player, cost.requirements(0));
                        self.pay(player, &req);
                        self.plot(id);
                    }
                } else if let Some(cost) = def.plot.as_deref().cloned() {
                    let req = self.plot_requirements(player, &cost);
                    self.pay(player, &req);
                    self.plot(id);
                }
                self.give_priority(player);
            }
            (
                Flow::ChoosingMode {
                    spell,
                    sacrifice,
                    discard,
                },
                Choice::Mode(i),
            ) => {
                self.objects[spell]
                    .cast
                    .set_mode(u8::try_from(i).unwrap_or(0));
                // Choosing one or more modes is facing a dilemma (the
                // Star Trek set's rule; none chosen is none), once however
                // many modes, whether or not the spell or ability goes on
                // to resolve. A trigger on it waits for the next priority
                // (CR 117.5), so it resolves first.
                if self.modes_chosen_of(spell) > 0 {
                    let p = self.objects[spell].controller;
                    self.log_event(crate::card::TurnEvent::Dilemmas, p, 1);
                    self.emit(Event::FacedDilemma { player: p });
                }
                // "Choose one that hasn't been chosen [this turn]" (CR
                // 700.2): remembered for the source's ability.
                if let Some(a) = self.objects[spell].ability
                    && let Some(once) = self.modes_of(spell).and_then(|m| m.get(i)).map(|m| m.once)
                    && once != crate::card::ModeOnce::Any
                {
                    self.modes_chosen.push((
                        a.source,
                        a.ability,
                        u8::try_from(i).unwrap_or(0),
                        once == crate::card::ModeOnce::ThisTurn,
                    ));
                }
                // An activated ability goes on to X and its mode's targets
                // with what its cost chose (CR 602.2b).
                let activated = self.objects[spell].ability.is_some_and(|a| {
                    matches!(
                        self.pool.ability(a.ability),
                        crate::card::AbilityDef::Activated(_)
                    )
                });
                self.flow = if activated {
                    self.after_activated_mode(spell, sacrifice, discard)
                } else {
                    self.after_mode(spell)
                };
            }
            (
                Flow::ChoosingX {
                    spell,
                    sacrifice,
                    discard,
                },
                Choice::X(x),
            ) => {
                self.x_values.push((spell, x));
                self.flow = Flow::Casting {
                    spell,
                    next_target: 0,
                    sacrifice,
                    discard,
                };
            }
            (Flow::ChoosingAdditional { spell }, Choice::Mode(i)) => {
                self.objects[spell].cast.set_other_cost(i == 1);
                self.flow = self.after_additional(spell);
            }
            (Flow::ChoosingKicker { spell }, Choice::Accept) => {
                self.objects[spell].cast.set_kicked(true);
                self.flow = self.after_kicker(spell);
            }
            (Flow::ChoosingKicker { spell }, Choice::Decline) => {
                self.flow = self.after_kicker(spell);
            }
            (Flow::ChoosingBuyback { spell }, Choice::Accept) => {
                self.objects[spell].cast.set_bought_back(true);
                self.flow = self.after_buyback(spell);
            }
            (Flow::ChoosingBuyback { spell }, Choice::Sacrifice(s)) => {
                self.objects[spell].cast.set_bought_back(true);
                self.bargains.push((spell, s));
                let n = self
                    .pool
                    .get(self.objects[spell].def)
                    .buyback_sacrifices
                    .max(1);
                let chosen = self.bargains.iter().filter(|(b, _)| *b == spell).count();
                if chosen < usize::from(n) {
                    self.flow = Flow::ChoosingBuyback { spell };
                } else {
                    self.flow = self.after_buyback(spell);
                }
            }
            (Flow::ChoosingBuyback { spell }, Choice::Decline) => {
                self.flow = self.after_buyback(spell);
            }
            (Flow::ChoosingOffspring { spell }, Choice::Accept) => {
                self.objects[spell].cast.set_offspring(true);
                self.flow = self.after_offspring(spell);
            }
            (Flow::ChoosingOffspring { spell }, Choice::Decline) => {
                self.flow = self.after_offspring(spell);
            }
            // CR 702.56a: the replicate cost, paid this many times.
            // CR 702.33c: the multikicker cost, paid this many times.
            (Flow::ChoosingMultikicker { spell }, Choice::X(n)) => {
                self.objects[spell].cast.set_kicks(n);
                self.flow = self.after_kicker(spell);
            }
            (Flow::ChoosingReplicate { spell }, Choice::X(n)) => {
                self.objects[spell].cast.set_replicated(n);
                self.flow = self.after_replicate(spell);
            }
            // CR 702.166a: the sacrifice is an additional cost, paid with
            // the others; the spell is bargained from here on, for its
            // cost and text (CR 601.2f).
            (Flow::ChoosingBargain { spell }, Choice::Sacrifice(s)) => {
                self.objects[spell].cast.set_bargained(true);
                self.bargains.push((spell, s));
                self.flow = self.after_bargain(spell);
            }
            (Flow::ChoosingBargain { spell }, Choice::Decline) => {
                self.flow = self.after_bargain(spell);
            }
            // CR 702.153a: the sacrifice is an additional cost, paid with
            // the others (kept with bargain's).
            (Flow::ChoosingCasualty { spell, instance }, Choice::Sacrifice(s)) => {
                // "Casualty X" (Ob Nixilis, the Adversary): X is chosen,
                // at most the sacrificed creature's power (CR 702.153a),
                // the greatest first.
                let mut next = None;
                if self.spell_casualties(spell).get(usize::from(instance))
                    == Some(&crate::card::CASUALTY_X)
                {
                    let x = self
                        .characteristics(s)
                        .map_or(0, |c| u32::try_from(c.power).unwrap_or(0));
                    self.x_values.retain(|(id, _)| *id != spell);
                    self.x_values.push((spell, x));
                    if x > 0 {
                        next = Some(Flow::ChoosingCasualtyX {
                            spell,
                            instance,
                            max: x,
                        });
                    }
                }
                self.casualties.push((spell, s));
                self.flow = next.unwrap_or_else(|| self.casualty_from(spell, instance + 1));
            }
            (
                Flow::ChoosingCasualtyX {
                    spell,
                    instance,
                    max,
                },
                Choice::X(x),
            ) => {
                self.x_values.retain(|(id, _)| *id != spell);
                self.x_values.push((spell, x.min(max)));
                self.flow = self.casualty_from(spell, instance + 1);
            }
            (Flow::ChoosingCasualty { spell, instance }, Choice::Decline) => {
                self.flow = self.casualty_from(spell, instance + 1);
            }
            (
                Flow::ChoosingTargetType {
                    spell,
                    sacrifice,
                    discard,
                },
                Choice::Subtype(t),
            ) => {
                self.objects[spell].chosen = crate::state::Chosen::Subtype(t);
                self.flow = Flow::Casting {
                    spell,
                    next_target: 0,
                    sacrifice,
                    discard,
                };
            }
            // CR 702.174k: the gift was promised (kept as the kicker flag).
            (Flow::ChoosingGift { spell }, Choice::Accept) => {
                // CR 702.174a: to the opponent chosen (there is one), kept
                // by a copy of the spell and by the permanent it becomes.
                let by = self.objects[spell].controller;
                let to = self.players_in_game().find(|q| *q != by);
                if let Some(to) = to {
                    self.objects[spell].chosen = crate::state::Chosen::Player(to);
                }
                self.objects[spell].cast.set_kicked(true);
                self.flow = self.after_gift(spell);
            }
            (Flow::ChoosingGift { spell }, Choice::Decline) => {
                self.flow = self.after_gift(spell);
            }
            // Teamwork: the creatures are tapped as the costs are paid.
            (Flow::ChoosingTeamwork { spell }, Choice::Accept) => {
                self.objects[spell].cast.set_teamwork(true);
                self.flow = self.after_teamwork(spell);
            }
            (Flow::ChoosingTeamwork { spell }, Choice::Decline) => {
                self.flow = self.after_teamwork(spell);
            }
            // CR 601.2b: the optional additional cost, paid with the others.
            (Flow::ChoosingOptionalCost { spell }, Choice::Accept) => {
                self.objects[spell].cast.set_optional_paid(true);
                self.flow = self.after_optional_cost(spell);
            }
            (Flow::ChoosingOptionalCost { spell }, Choice::Decline) => {
                self.flow = self.after_optional_cost(spell);
            }
            // CR 601.2b: this many Phyrexian symbols are paid with life.
            (
                Flow::ChoosingPhyrexian {
                    spell,
                    sacrifice,
                    discard,
                },
                Choice::X(k),
            ) => {
                self.phyrexian_life
                    .push((spell, u8::try_from(k).unwrap_or(u8::MAX)));
                // An activated ability's cost (CR 602.2b) or a spell's.
                if self
                    .objects
                    .get(spell)
                    .is_some_and(|o| o.kind == ObjKind::Ability)
                {
                    self.finish_activation(spell, sacrifice, discard);
                } else {
                    self.finish_cast(spell, sacrifice, discard);
                }
            }
            // CR 601.2g-h: whether Cavern of Souls's mana pays.
            (
                Flow::ChoosingUncounterable {
                    spell,
                    sacrifice,
                    discard,
                    ..
                },
                c @ (Choice::Accept | Choice::Decline),
            ) => {
                self.uncounterable_answers
                    .push((spell, c == Choice::Accept));
                self.finish_cast(spell, sacrifice, discard);
            }
            // CR 702.78a: the creatures are tapped as the costs are paid.
            (
                Flow::ChoosingConspire {
                    spell, asked, left, ..
                },
                Choice::Accept,
            ) => {
                self.flow = self.conspire_flow(spell, asked.saturating_add(1), left + 2);
            }
            (
                Flow::ChoosingConspire {
                    spell, asked, left, ..
                },
                Choice::Target(Target::Object(c)),
            ) => {
                self.conspire_taps.push((spell, c));
                self.objects[spell].cast.set_conspired(true);
                self.flow = if left > 1 {
                    Flow::ChoosingConspire {
                        spell,
                        asked,
                        left: left - 1,
                        picking: true,
                    }
                } else {
                    self.after_conspire(spell)
                };
            }
            (
                Flow::ChoosingConspire {
                    spell, asked, left, ..
                },
                Choice::Decline,
            ) => {
                self.flow = self.conspire_flow(spell, asked.saturating_add(1), left);
            }
            // CR 702.47a: the card is revealed and stays in hand; the spell
            // has its effects and targets, its splice cost paid with the
            // spell's (CR 601.2f).
            (Flow::ChoosingSplice { spell }, Choice::Discard { card, def }) => {
                let i = if let Some(i) = self.splices.iter().position(|s| s.spell == spell) {
                    i
                } else {
                    let targets = self.targets_of(spell).to_vec();
                    self.splices.push(crate::state::Spliced {
                        spell,
                        cards: smallvec::SmallVec::new(),
                        own: targets.len(),
                        targets,
                    });
                    self.splices.len() - 1
                };
                let added = self.pool.get(def).cast_targets().to_vec();
                let s = &mut self.splices[i];
                s.cards.push((card, def));
                s.targets.extend(added);
                // CR 702.47a, 701.20a: known until it leaves the hand.
                self.reveal_in_hand(card);
            }
            (Flow::ChoosingSplice { spell }, Choice::Done) => {
                self.flow = self.after_splice(spell);
            }
            // CR 601.2b: the card is exiled as the costs are paid; each takes
            // its generic mana off the total cost (CR 601.2f).
            (Flow::ChoosingHandExile { spell }, Choice::Discard { card, .. }) => {
                self.hand_exile_picks.push((spell, card));
            }
            (Flow::ChoosingHandExile { spell }, Choice::Done) => {
                self.flow = self.after_hand_exile(spell);
            }
            (
                Flow::Priority,
                Choice::Activate {
                    source,
                    ability,
                    sacrifice,
                    discard,
                },
            ) => {
                self.activate(player, source, ability, sacrifice, discard);
            }
            (
                Flow::Casting {
                    spell,
                    next_target,
                    sacrifice,
                    discard,
                },
                Choice::Done,
            ) => {
                // A variable group stops (it is the last spec); a declined
                // "up to one" target keeps its slot so the later targets
                // are still chosen (CR 601.2c).
                let many = matches!(
                    self.targets_of(spell).get(next_target),
                    Some(TargetSpec::Many(_)) | None
                );
                if !many {
                    self.objects[spell].targets.push(Target::none());
                }
                self.flow = Flow::Casting {
                    spell,
                    next_target: if many {
                        self.end_target_group(spell, next_target)
                    } else {
                        next_target + 1
                    },
                    sacrifice,
                    discard,
                };
            }
            (
                Flow::Casting {
                    spell,
                    next_target,
                    sacrifice,
                    discard,
                },
                Choice::Target(t),
            ) => {
                self.objects[spell].targets.push(t);
                // A variable group stays at its spec for more targets.
                let many = matches!(
                    self.targets_of(spell).get(next_target),
                    Some(TargetSpec::Many(_))
                );
                self.flow = Flow::Casting {
                    spell,
                    next_target: next_target + usize::from(!many),
                    sacrifice,
                    discard,
                };
            }
            (Flow::Casting { spell, .. }, Choice::Divide(parts)) => {
                self.divisions.push((spell, parts));
            }
            (
                Flow::Casting {
                    spell,
                    next_target,
                    discard,
                    ..
                },
                Choice::Sacrifice(id),
            ) => {
                self.flow = Flow::Casting {
                    spell,
                    next_target,
                    sacrifice: Some(id),
                    discard,
                };
            }
            (
                Flow::Casting {
                    spell,
                    next_target,
                    sacrifice,
                    ..
                },
                Choice::Discard { card: id, .. },
            ) => {
                self.flow = Flow::Casting {
                    spell,
                    next_target,
                    sacrifice,
                    discard: Some(id),
                };
            }
            (Flow::DeclareAttackers { .. }, Choice::Attackers(set)) => {
                self.finish_attackers(set);
            }
            (
                Flow::DeclareAttackers {
                    mut chosen,
                    incremental,
                },
                Choice::AddAttacker(id),
            ) => {
                chosen.push(id);
                self.flow = Flow::DeclareAttackers {
                    chosen,
                    incremental,
                };
            }
            (Flow::FormBands { mut band, led }, Choice::AddAttacker(id)) => {
                band.push(id);
                self.flow = Flow::FormBands { band, led };
            }
            (Flow::FormBands { band, led }, Choice::Done) => self.close_band(band, led),
            (Flow::DeclareAttackers { chosen, .. }, Choice::Done) => {
                self.finish_attackers(chosen);
            }
            (
                Flow::AttackTargets {
                    mut chosen,
                    mut remaining,
                },
                Choice::AttackTarget(t),
            ) => {
                let attacker = remaining.remove(0);
                chosen.push((attacker, t));
                self.flow = Flow::AttackTargets { chosen, remaining };
            }
            (Flow::DeclareBlockers { .. }, Choice::Blocks(set)) => {
                self.finish_blocks(set);
            }
            (
                Flow::DeclareBlockers {
                    mut chosen,
                    incremental,
                },
                Choice::AddBlock { blocker, attacker },
            ) => {
                chosen.push((blocker, attacker));
                self.flow = Flow::DeclareBlockers {
                    chosen,
                    incremental,
                };
            }
            (Flow::DeclareBlockers { chosen, .. }, Choice::Done) => {
                self.finish_blocks(chosen);
            }
            (
                Flow::AssignDamage {
                    mut queue,
                    mut assigned,
                },
                Choice::Division(div),
            ) => {
                let source = queue.remove(0);
                for (target, amount) in div {
                    assigned.push(DamageAssignment {
                        source,
                        target,
                        amount,
                    });
                }
                self.flow = Flow::AssignDamage { queue, assigned };
            }
            (
                Flow::TurningFaceUp { obj },
                Choice::Sacrifice(pick) | Choice::Discard { card: pick, .. },
            ) => {
                self.flow = Flow::Priority;
                if let Some(cost) = self.face_up_cost(obj) {
                    self.pay_face_up(player, obj, &cost, Some(pick), 0, true);
                }
                self.give_priority(player);
            }
            (Flow::Suspending { card }, Choice::X(x)) => {
                self.flow = Flow::Priority;
                self.suspend_card(player, card, x);
                self.give_priority(player);
            }
            (Flow::TurningFaceUp { obj }, Choice::X(x)) => {
                self.flow = Flow::Priority;
                if let Some(cost) = self.face_up_cost(obj) {
                    self.pay_face_up(player, obj, &cost, None, x, true);
                }
                self.give_priority(player);
            }
            (Flow::Discarding, Choice::Discard { card: id, .. }) => {
                self.discard_card(player, id);
            }
            (Flow::OrderTriggers { .. }, Choice::Trigger(i)) => {
                self.put_trigger(i);
            }
            (flow, choice) => unreachable!("choice {choice:?} does not fit flow {flow:?}"),
        }
    }

    /// Turn `id` face up for its morph or disguise cost (CR 116.2b, a
    /// special action: `player` keeps priority), first asking what the
    /// cost chooses.
    fn turn_face_up_by_morph(&mut self, player: PlayerId, id: ObjId) {
        if let Some(cost) = self.face_up_cost(id) {
            // "Morph—Discard a card.", "Morph—Return a Bird you control to
            // its owner's hand.": the player chooses. "Disguise {X}{3}{W}":
            // the player chooses X.
            if cost.discard > 0
                || matches!(cost.sacrifice, Some(SacCost::Filter(_)))
                || cost.mana.has_x()
            {
                self.flow = Flow::TurningFaceUp { obj: id };
                return;
            }
            self.pay_face_up(player, id, &cost, None, 0, true);
        }
        self.give_priority(player);
    }

    /// CR 702.22c: the band being formed is finished; on to the next
    /// leader.
    fn close_band(&mut self, band: Vec<ObjId>, mut led: Vec<ObjId>) {
        led.push(band[0]);
        if band.len() >= 2
            && let Some(c) = self.combat.as_mut()
        {
            c.bands.push(band);
        }
        self.flow = Flow::FormBands {
            band: Vec::new(),
            led,
        };
    }

    /// The players who goaded `creature` (CR 701.15a): by an effect, or
    /// by the static ability of a permanent attached to it ("enchanted
    /// creature is goaded"), and those an effect says it doesn't attack if
    /// able without goading it.
    fn goaders(&self, creature: ObjId) -> smallvec::SmallVec<[PlayerId; 2]> {
        let mut out: smallvec::SmallVec<[PlayerId; 2]> = self
            .goads
            .iter()
            .filter(|(g, _)| *g == creature)
            .map(|(_, by)| *by)
            .collect();
        // "attacks a player other than you if able" (Maximum Carnage).
        out.extend(
            self.attack_demands
                .iter()
                .filter(|d| d.creature.is_none() && d.group == crate::state::DemandGroup::Everyones)
                .map(|d| d.by),
        );
        for id in &self.battlefield {
            let o = &self.objects[*id];
            if o.attached_to == Some(creature) && self.pool.get(o.def).goads {
                out.push(o.controller);
            }
        }
        out
    }

    fn after_activated_mode(
        &self,
        spell: ObjId,
        sacrifice: Option<ObjId>,
        discard: Option<ObjId>,
    ) -> Flow {
        let has_x = self.objects[spell].ability.is_some_and(|a| {
            matches!(
                self.pool.ability(a.ability),
                crate::card::AbilityDef::Activated(ab) if ab.cost.mana.has_x()
                    || ab.cost.exile_cards.as_ref().is_some_and(|g| g.x)
            )
        });
        if has_x {
            Flow::ChoosingX {
                spell,
                sacrifice,
                discard,
            }
        } else {
            Flow::Casting {
                spell,
                next_target: 0,
                sacrifice,
                discard,
            }
        }
    }

    fn after_mode(&self, spell: ObjId) -> Flow {
        // A modal triggered ability goes on to its mode's targets.
        if self.objects[spell].kind == ObjKind::Ability {
            return if self.targets_of(spell).is_empty() {
                Flow::Priority
            } else {
                Flow::Casting {
                    spell,
                    next_target: 0,
                    sacrifice: None,
                    discard: None,
                }
            };
        }
        // CR 601.2b: which additional cost, then the kicker, before X.
        if self
            .pool
            .get(self.objects[spell].def)
            .additional_or
            .is_some()
        {
            return Flow::ChoosingAdditional { spell };
        }
        self.after_additional(spell)
    }

    fn after_additional(&self, spell: ObjId) -> Flow {
        // A kicked spell needs the targets only kicking gives it (CR
        // 601.2c).
        let def = self.pool.get(self.objects[spell].def);
        let kicked_targets = def.kicker_targets.is_none_or(|_| {
            let p = self.objects[spell].controller;
            def.spell_ability()
                .is_none_or(|(t, _)| self.targets_available(p, t, Some(spell)))
        }) && (def.kicked_drops.is_none()
            || self.targets_available(
                self.objects[spell].controller,
                def.kicked_cast_targets(),
                Some(spell),
            ));
        if kicked_targets && self.kicker_payable(spell) {
            Flow::ChoosingKicker { spell }
        } else if self.multikicker_max(spell) > 0
            || kicked_targets && self.kicker2_options(spell).len() > 1
        {
            // CR 702.33c: multikicker, payable at least once; CR 702.33f:
            // two kickers, either payable.
            Flow::ChoosingMultikicker { spell }
        } else {
            self.after_kicker(spell)
        }
    }

    /// Accept or decline an optional cost, or only the answer the chosen
    /// modes require (`linked_cost_answer`).
    /// Whether `spell` could still be paid for with its optional
    /// additional cost declined.
    fn unpaid_optional_payable(&self, spell: ObjId) -> bool {
        let p = self.objects[spell].controller;
        let sources = self.spell_sources(spell);
        let req = self.open_requirements(spell, 0);
        self.payable_tapping(p, &sources, &req, None, &[])
    }

    fn linked_cost_options(&self, spell: ObjId) -> Vec<Choice> {
        match self.linked_cost_answer(spell) {
            Some(true) => vec![Choice::Accept],
            Some(false) => vec![Choice::Decline],
            None => vec![Choice::Accept, Choice::Decline],
        }
    }

    fn after_kicker(&self, spell: ObjId) -> Flow {
        // CR 702.174a: a gift, with an opponent to promise it to and the
        // targets only a promised gift gives (CR 702.174m).
        let o = &self.objects[spell];
        let def = self.pool.get(o.def);
        if def.gift.is_some() && !o.cast.kicked() {
            let p = o.controller;
            let targets = def.kicker_targets.is_none_or(|_| {
                def.spell_ability()
                    .is_none_or(|(t, _)| self.targets_available(p, t, Some(spell)))
            }) && (def.kicked_drops.is_none()
                || self.targets_available(p, def.kicked_cast_targets(), Some(spell)));
            if targets && self.players_in_game().any(|q| q != p) {
                return Flow::ChoosingGift { spell };
            }
        }
        self.after_gift(spell)
    }

    fn after_gift(&self, spell: ObjId) -> Flow {
        if self.buyback_payable(spell) {
            Flow::ChoosingBuyback { spell }
        } else {
            self.after_buyback(spell)
        }
    }

    fn after_buyback(&self, spell: ObjId) -> Flow {
        if self.offspring_payable(spell) {
            Flow::ChoosingOffspring { spell }
        } else {
            self.after_offspring(spell)
        }
    }

    fn after_offspring(&self, spell: ObjId) -> Flow {
        // CR 702.56a: replicate, payable at least once.
        if self.replicate_max(spell) > 0 {
            Flow::ChoosingReplicate { spell }
        } else {
            self.after_replicate(spell)
        }
    }

    fn after_replicate(&self, spell: ObjId) -> Flow {
        let o = &self.objects[spell];
        if self.pool.get(o.def).bargain && !self.bargain_candidates(o.controller).is_empty() {
            Flow::ChoosingBargain { spell }
        } else {
            self.after_bargain(spell)
        }
    }

    fn after_bargain(&self, spell: ObjId) -> Flow {
        self.casualty_from(spell, 0)
    }

    /// CR 702.153a, b: the spell's instances of casualty from `instance`
    /// on, each asked about while there is a creature to sacrifice for it.
    fn casualty_from(&self, spell: ObjId, instance: u8) -> Flow {
        for (i, n) in (0u8..).zip(self.spell_casualties(spell)) {
            if i >= instance && !self.casualty_choices(spell, n).is_empty() {
                return Flow::ChoosingCasualty { spell, instance: i };
            }
        }
        self.after_casualty(spell)
    }

    fn after_casualty(&self, spell: ObjId) -> Flow {
        // Teamwork, with creatures to tap.
        let o = &self.objects[spell];
        let def = self.pool.get(o.def);
        let n = def.teamwork;
        if n > 0
            && self.teamwork_tappers(o.controller, n).is_some()
            && (def.kicked_drops.is_none()
                || self.targets_available(o.controller, def.kicked_cast_targets(), Some(spell)))
        {
            return Flow::ChoosingTeamwork { spell };
        }
        self.after_teamwork(spell)
    }

    fn after_teamwork(&self, spell: ObjId) -> Flow {
        // "As an additional cost to cast this spell, you may collect
        // evidence 6", when it could be paid.
        let o = &self.objects[spell];
        if let Some(c) = self.pool.get(o.def).optional_cost.as_deref()
            && self.other_costs_payable(o.controller, c, spell)
            && (c.mana.is_empty() || self.optional_mana_payable(spell))
        {
            return Flow::ChoosingOptionalCost { spell };
        }
        self.after_optional_cost(spell)
    }

    /// Whether `spell` (being cast) could be paid for with its optional
    /// additional cost's mana on top ("you may waterbend {4}", CR
    /// 701.67a: its artifacts and creatures helping).
    fn optional_mana_payable(&self, spell: ObjId) -> bool {
        let o = &self.objects[spell];
        let mut cast = o.cast;
        cast.set_optional_paid(true);
        let def = self.pool.get(o.def);
        let mut sources = self.mana_sources(o.controller);
        let keywords = self.spell_keywords(o.controller, def, spell).0;
        let bend = Self::bend_cap(def, cast, 0, o.alt);
        if Keyword::helps_pay(keywords) || bend > 0 {
            sources.extend(self.helper_sources(o.controller, keywords, bend));
        }
        // CR 601.2f: the total cost has the additional cost in it before
        // any reduction applies (Arcane Melee takes {2} off the waterbend
        // cost's mana where the spell's own has less generic mana).
        let mut basis = self.open_basis(spell, 0, o.cast.other_cost(), o.cast.mode());
        basis.cast = cast;
        let req = self.cost_of(&basis, &self.cost_changers());
        self.payable_tapping(o.controller, &sources, &req, None, &[])
    }

    fn after_optional_cost(&self, spell: ObjId) -> Flow {
        // CR 702.78a: conspire, with two creatures to tap.
        self.conspire_flow(spell, 0, 0)
    }

    /// CR 702.78b: each instance of conspire is paid for separately. The
    /// next one to ask about after `asked` of them, while there are two
    /// creatures to tap; then the creatures for the instances taken,
    /// `left` in all, as many pairs as there are creatures for.
    fn conspire_flow(&self, spell: ObjId, asked: u8, left: u8) -> Flow {
        let n = self.conspirators(spell).len();
        if asked < self.spell_conspire(spell) && n >= 2 {
            return Flow::ChoosingConspire {
                spell,
                asked,
                left,
                picking: false,
            };
        }
        let left = left.min(u8::try_from(n / 2 * 2).unwrap_or(u8::MAX));
        if left > 0 {
            return Flow::ChoosingConspire {
                spell,
                asked,
                left,
                picking: true,
            };
        }
        self.after_conspire(spell)
    }

    /// CR 702.78a: the untapped creatures `spell`'s caster controls that
    /// share a color with it and aren't chosen for it already, the ones to
    /// tap first first (least power, those that don't make mana last).
    pub(super) fn conspirators(&self, spell: ObjId) -> Vec<ObjId> {
        let Some(colors) = self.characteristics(spell).map(|c| c.colors) else {
            return Vec::new();
        };
        let p = self.objects[spell].controller;
        let mut out: Vec<(bool, i16, ObjId)> = self
            .creatures_of(p)
            .filter(|id| !self.objects[*id].tapped && !self.conspire_taps.contains(&(spell, *id)))
            .filter_map(|id| {
                let c = self.characteristics(id)?;
                c.colors.intersects(colors).then(|| {
                    let mana = self
                        .pool
                        .get(self.objects[id].def)
                        .abilities
                        .iter()
                        .any(|a| matches!(a, crate::card::AbilityDef::TapForMana(_)));
                    (mana, c.power, id)
                })
            })
            .collect();
        out.sort_by_key(|(mana, power, _)| (*mana, *power));
        out.into_iter().map(|(_, _, id)| id).collect()
    }

    fn after_conspire(&self, spell: ObjId) -> Flow {
        // CR 702.47a: cards to splice onto an Arcane spell, revealed as
        // costs are announced.
        if !self.splice_candidates(spell).is_empty() {
            return Flow::ChoosingSplice { spell };
        }
        self.after_splice(spell)
    }

    /// Cards in the caster's hand that could be spliced onto `spell` now
    /// (CR 702.47a): with splice onto Arcane, onto an Arcane spell, not
    /// spliced onto it already (CR 702.47c), their cost payable on top of
    /// the spell's and their targets available.
    fn splice_candidates(&self, spell: ObjId) -> Vec<ObjId> {
        let o = &self.objects[spell];
        let p = o.controller;
        let Some(c) = self.characteristics(spell) else {
            return Vec::new();
        };
        let arcane = c.has_subtype(crate::card::Subtype::ARCANE);
        let instant_sorcery = c.types.contains(crate::card::CardType::Instant)
            || c.types.contains(crate::card::CardType::Sorcery);
        if (!arcane && !instant_sorcery)
            || !self.player(p).hand.iter().any(|id| {
                let def = self.pool.get(self.objects[*id].def);
                def.splice.is_some() && (arcane || def.splice_instant_sorcery)
            })
        {
            return Vec::new();
        }
        let done = self.splices.iter().find(|s| s.spell == spell);
        self.player(p)
            .hand
            .iter()
            .copied()
            .filter(|id| {
                let def = self.pool.get(self.objects[*id].def);
                let Some(cost) = &def.splice else {
                    return false;
                };
                // CR 702.47a: "Splice onto Arcane" or "onto instant or
                // sorcery".
                if !(if def.splice_instant_sorcery {
                    instant_sorcery
                } else {
                    arcane
                }) {
                    return false;
                }
                if done.is_some_and(|s| s.cards.iter().any(|(c, _)| c == id)) {
                    return false;
                }
                // CR 601.2f: the splice cost is added before the cost is
                // reduced.
                let req = self.spell_requirements_splicing(spell, self.objects[*id].def);
                self.spell_payable(p, spell, &req)
                    && self.additional_payable(p, cost, spell)
                    && self.targets_available(p, def.unkicked_cast_targets(), Some(spell))
            })
            .collect()
    }

    /// The variable group at `at` of `spell`'s targets has all it takes:
    /// the next target to choose. The group is the last of a card's own;
    /// the targets of cards spliced onto the spell (CR 702.47a) follow.
    fn end_target_group(&mut self, spell: ObjId, at: usize) -> usize {
        let have = self.objects[spell].targets.len().saturating_sub(at);
        let pool = std::sync::Arc::clone(&self.pool);
        let Some(sp) = self.splices.iter_mut().find(|s| s.spell == spell) else {
            return usize::MAX;
        };
        let Some(TargetSpec::Many(i)) = sp.targets.get(at).copied() else {
            return usize::MAX;
        };
        sp.targets
            .splice(at..=at, std::iter::repeat_n(pool.many(i).spec, have));
        sp.own = at + have;
        sp.own
    }

    /// Where the part of `spell`'s targets that target `index` belongs to
    /// begins: a chosen mode's, or a spliced card's.
    pub(in crate::engine) fn target_part(&self, spell: ObjId, index: usize) -> usize {
        self.splice_segment(spell, index)
            .max(self.mode_segment(spell, index))
    }

    /// Where the part of a combined mode ("choose two") holding target
    /// `index` begins: each mode's "target" words are its own (CR 115.3).
    fn mode_segment(&self, spell: ObjId, index: usize) -> usize {
        // "Each mode must target a different player."
        if self
            .modes_of(spell)
            .and_then(|ms| ms.get(usize::from(self.objects[spell].cast.mode())))
            .is_some_and(|m| m.different_players)
        {
            return 0;
        }
        self.mode_splits_of(spell)
            .into_iter()
            .map(|(_, t)| t)
            .filter(|&t| t <= index)
            .max()
            .unwrap_or(0)
    }

    /// Where the part of `spell`'s targets that target `index` belongs to
    /// begins: the spell's own (0), or a spliced card's (CR 702.47a).
    fn splice_segment(&self, spell: ObjId, index: usize) -> usize {
        if self.splices.is_empty() {
            return 0;
        }
        let Some(sp) = self.splices.iter().find(|s| s.spell == spell) else {
            return 0;
        };
        let mut start = sp.own;
        let mut seg = 0;
        for (_, d) in &sp.cards {
            if index < start {
                break;
            }
            seg = start;
            start += self.pool.get(*d).cast_targets().len();
        }
        seg
    }

    fn after_splice(&self, spell: ObjId) -> Flow {
        if self
            .pool
            .get(self.objects[spell].def)
            .hand_exile_less
            .is_some()
            && !self
                .hand_exile_candidates(self.objects[spell].controller, spell)
                .is_empty()
        {
            return Flow::ChoosingHandExile { spell };
        }
        self.after_hand_exile(spell)
    }

    /// The cards in the hand of `p`, `spell`'s caster, that could still be chosen for
    /// its "exile any number of white cards from your hand" cost (`spell`
    /// may still be a card in that hand itself).
    fn hand_exile_candidates(&self, p: PlayerId, spell: ObjId) -> Vec<ObjId> {
        let o = &self.objects[spell];
        let Some(h) = self.pool.get(o.def).hand_exile_less.as_deref() else {
            return Vec::new();
        };
        self.player(p)
            .hand
            .iter()
            .copied()
            .filter(|id| {
                *id != spell
                    && !self
                        .hand_exile_picks
                        .iter()
                        .any(|(s, c)| *s == spell && c == id)
            })
            .filter(|id| {
                let c = &self.objects[*id];
                h.0.matches(*id, p, &self.base_characteristics(c), Some(spell), Some(p))
            })
            .collect()
    }

    fn after_hand_exile(&self, spell: ObjId) -> Flow {
        let def = self.pool.get(self.objects[spell].def);
        let add = self.additional_of(spell);
        // CR 107.3: an alternative cost with {X} in it ("Madness
        // {X}{B}{B}", "Foretell {X}{X}{W}") for a card whose mana cost has
        // none.
        let alt_x = match self.objects[spell].alt {
            crate::state::AltCast::Madness => def.madness.as_ref().is_some_and(|c| c.has_x()),
            crate::state::AltCast::Foretell => def.foretell.as_ref().is_some_and(|c| c.has_x()),
            // "Freerunning {X}{R}" (Monastery Raid).
            crate::state::AltCast::AltCost => {
                def.alt_cost.as_ref().is_some_and(|a| a.cost.mana.has_x())
            }
            _ => false,
        };
        if def.mana_cost.has_x()
            || alt_x
            || (self.objects[spell].cast.kicked() && def.kicker.as_ref().is_some_and(|k| k.has_x()))
            // "Cleave {X}{R}{W}" (Lantern Flare): an alternative cost with
            // X announces it too (CR 601.2b).
            // The cleaved face has none of its own: the card's.
            || (self.objects[spell].alt == crate::state::AltCast::AltCost
                && self
                    .pool
                    .get(self.objects[spell].card)
                    .alt_cost
                    .as_ref()
                    .is_some_and(|a| a.cost.mana.has_x()))
            || add.discard_x
            || add.life_x
            || add.blight_x
            || add.sacrifice_any > 0
            || add.exile_cards.as_ref().is_some_and(|g| g.x)
            // "As an additional cost to cast this spell, waterbend {X}."
            || add.mana.has_x()
            // "sacrifice an artifact or creature with mana value X".
            || add.sacrifice_sets_x()
        {
            Flow::ChoosingX {
                spell,
                sacrifice: None,
                discard: None,
            }
        } else {
            Flow::Casting {
                spell,
                next_target: 0,
                sacrifice: None,
                discard: None,
            }
        }
    }

    /// "Whenever you foretell a card" (CR 702.143a): the triggers of
    /// `p`'s permanents, as `p` foretells a card.
    fn queue_foretell_triggers(&mut self, p: PlayerId) {
        if self.trigger_sources == 0 {
            return;
        }
        let pool = std::sync::Arc::clone(&self.pool);
        let sources: Vec<(ObjId, crate::card::CardRef)> = self
            .battlefield
            .iter()
            .map(|id| (*id, &self.objects[*id]))
            .filter(|(_, o)| o.controller == p && self.flags_of(o).has_triggers())
            .map(|(id, o)| (id, o.def))
            .collect();
        for (src, def) in sources {
            for a in &pool.get(def).ability_ids {
                if let crate::card::AbilityDef::Triggered(t) = pool.ability(*a)
                    && t.trigger == crate::card::TriggerSpec::Foretells
                {
                    self.queue_builtin(p, *a, src, def);
                }
            }
        }
    }

    fn next_player_in_game(&self, p: PlayerId) -> PlayerId {
        let mut next = self.next_player(p);
        for _ in 0..self.num_players() {
            if self.player(next).lost.is_none() {
                return next;
            }
            next = self.next_player(next);
        }
        p
    }

    // ----- game start and turn structure -----------------------------------------

    /// The next card a player may begin the game with on the battlefield
    /// (CR 103.6a), in turn order from the starting player, skipping those
    /// already asked about.
    /// Whether `p`'s hand holds a card with "Any time you could mulligan
    /// and this card is in your hand, ..." (Serum Powder).
    fn mulligan_exile_in_hand(&self, p: PlayerId) -> bool {
        self.player(p).hand.iter().any(|id| {
            self.pool
                .get(self.objects[*id].def)
                .abilities
                .iter()
                .any(|a| matches!(a, crate::card::AbilityDef::MulliganExile))
        })
    }

    fn next_opening_hand_card(&self, asked: &[ObjId]) -> Option<(PlayerId, ObjId)> {
        let mut p = self.starting_player;
        for _ in 0..self.num_players() {
            for id in &self.player(p).hand {
                if !asked.contains(id)
                    && self
                        .pool
                        .get(self.objects[*id].def)
                        .abilities
                        .iter()
                        .any(|a| {
                            matches!(
                                a,
                                crate::card::AbilityDef::OpeningHand
                                    | crate::card::AbilityDef::OpeningHandReveal(_)
                            ) || matches!(
                                a,
                                // "and you're not the starting player"
                                crate::card::AbilityDef::OpeningHandWith(r)
                                    if !r.not_starting || p != self.starting_player
                            )
                        })
                {
                    return Some((p, *id));
                }
            }
            p = self.next_player(p);
        }
        None
    }

    fn begin_game(&mut self) {
        self.turn_number = 1;
        self.active_player = self.starting_player;
        self.player_mut(self.starting_player).turns_begun += 1;
        self.step = Step::Untap;
        self.emit(Event::TurnBegin {
            turn: 1,
            player: self.starting_player,
        });
        // CR 727.4: the ability that restarted the game finishes resolving
        // just before the first turn's untap step: the cards it left in
        // exile enter under its controller's control (Karn Liberated).
        // Its controller is the starting player (727.1a), so the untap
        // step finds them under that player's control since the turn
        // began; what they trigger waits for the upkeep's priority.
        // They enter at once: what triggers on one entering sees the others
        // (CR 603.6a), and a Clone among them can't copy another.
        if let Some((by, cards)) = self.restart_return.take() {
            self.held_enters = Some(Vec::new());
            for c in cards {
                if self.objects.get(c).is_some_and(|o| o.zone == Zone::Exile) {
                    self.put_onto_battlefield_with(c, by, replace::Enter::default());
                }
            }
            self.release_enters();
            self.held_enters = None;
        }
        self.flow = Flow::BeginStep;
    }

    /// CR 116.2a, 305.1: `player` plays the land `id`, wherever it is.
    fn play_land(&mut self, player: PlayerId, id: ObjId) {
        self.consecutive_passes = 0;
        // CR 305.1, 110.2a: under the control of the player who
        // played it, even a card they don't own (played from
        // exile).
        let from = self.objects[id].zone;
        if from == Zone::Exile {
            self.use_one_of(player, id);
            // "Once during each of your turns, you may play a land
            // or cast a spell from among the cards exiled with this
            // permanent" (Hauken's Insight): that permission is used.
            if (!self.linked_exiles.is_empty() || self.counter_play_sources > 0)
                && let Some(used) = self.linked_land_once_use(player, id)
            {
                self.activated_once.push(used);
            }
        }
        // "you may play a land ... from your graveyard" (Muldrotha):
        // its land is used, unless "You may play lands from your
        // graveyard." allows it.
        let mut gains = None;
        if from == Zone::Graveyard
            && self.pool.card_grants
            && self.player_static_sources > 0
            && !self.lands_from_graveyard(player)
        {
            self.use_grave_type(player, id, None);
            // "Once during each of your turns, you may play a
            // permanent card ... from your graveyard" (The
            // Holodeck): that permission is used.
            gains = self.use_grave_land_once(player, id);
        }
        // CR 400.11a: a land played from outside the game leaves
        // the sideboard (The Holodeck).
        if from == Zone::Command {
            self.take_from_outside(player, id);
        }
        // "Each land played this way enters tapped." (a
        // permission's rider, CR 614.1c).
        let tapped = from == Zone::Exile
            && self.exile_casts.as_ref().is_some_and(|e| e.riders)
            && self.permission_rider(player, id).land_tapped;
        let new = self.put_onto_battlefield_with(
            id,
            player,
            replace::Enter {
                tapped,
                ..replace::Enter::default()
            },
        );
        // "If you do, it gains ..." (Serra Paragon).
        if let Some((src, a)) = gains {
            self.spell_grants.push((
                id,
                crate::card::KeywordSet::NONE,
                src,
                player,
                true,
                Some(a),
            ));
            self.apply_spell_grants(id, new);
        }
        self.land_played(player, new, from);
    }

    /// "Restart the game" (CR 727): the game ends with no winner and a new
    /// one begins by the rules for starting a game (CR 103), its starting
    /// player the one whose ability restarted it (727.1a). Every card in
    /// the game, wherever it is (phased out, merged, brought in from
    /// outside the game), goes into its owner's deck (727.2), except those
    /// the effect left in exile (727.5); tokens, copies of spells,
    /// abilities on the stack and emblems are gone, and nothing done in
    /// the old game carries over. The cards left in exile enter as the
    /// first turn begins (`begin_game`).
    #[cold]
    #[inline(never)]
    fn restart_game(&mut self) {
        let Some(r) = self.restart.take() else {
            return;
        };
        let crate::state::Restart { by, keep, stay } = *r;
        let n = self.players.len();
        let mut decks: Vec<Vec<CardRef>> = vec![Vec::new(); n];
        let mut kept: Vec<(PlayerId, CardRef)> = Vec::new();
        for (id, o) in &self.objects {
            if o.kind != ObjKind::Card
                || (o.zone == Zone::Stack && o.cast.copy())
                || (o.zone == Zone::Command && self.players.iter().any(|p| p.outside.contains(&id)))
            {
                continue;
            }
            if (keep.contains(&id) || stay.contains(&id)) && o.zone == Zone::Exile {
                continue;
            }
            if let Some(d) = decks.get_mut(usize::from(o.owner.0)) {
                d.push(o.card);
            }
        }
        // In the order they were exiled.
        for id in &keep {
            if let Some(o) = self.objects.get(*id)
                && o.zone == Zone::Exile
            {
                kept.push((o.owner, o.card));
            }
        }
        let stayed: Vec<(PlayerId, CardRef)> = stay
            .iter()
            .filter_map(|id| self.objects.get(*id))
            .filter(|o| o.zone == Zone::Exile)
            .map(|o| (o.owner, o.card))
            .collect();
        let sideboards: Vec<Vec<CardRef>> = self
            .players
            .iter_mut()
            .map(|p| std::mem::take(&mut p.sideboard))
            .collect();
        let rng = std::mem::replace(&mut self.rng, ChaCha8Rng::seed_from_u64(0));
        let lives = vec![self.starting_life; n];
        let mut state = GameState::blank(self.pool.clone(), by, &lives, rng, self.logging);
        state.starting_life = self.starting_life;
        state.restarts = self.restarts + 1;
        state.log = std::mem::take(&mut self.log);
        state.flow = Flow::Mulligan {
            kept: [false; 2],
            mulled: [false; 2],
            decided: [false; 2],
            current: by,
        };
        *self = state;
        for (i, (deck, side)) in decks.into_iter().zip(sideboards).enumerate() {
            let p = PlayerId(u8::try_from(i).unwrap_or(0));
            // Players can't move cards between their deck and sideboard
            // (Karn Liberated's rulings): the sideboard is as it was.
            if self.pool.outside_play {
                for def in &side {
                    let id = self.new_object(*def, p, Zone::Command);
                    self.player_mut(p).outside.push(id);
                }
            }
            self.player_mut(p).sideboard = side;
            for def in deck {
                let id = self.new_object(def, p, Zone::Library);
                self.player_mut(p).library.push(id);
            }
            self.shuffle_library(p);
        }
        let mut back = Vec::with_capacity(kept.len());
        for (owner, def) in kept {
            let id = self.new_object(def, owner, Zone::Exile);
            self.player_mut(owner).exile.push(id);
            back.push(id);
        }
        if !back.is_empty() {
            self.restart_return = Some((by, back));
        }
        // The other cards the effect exempted remain in exile, new
        // objects of the new game (CR 727.5).
        for (owner, def) in stayed {
            let id = self.new_object(def, owner, Zone::Exile);
            self.player_mut(owner).exile.push(id);
        }
        self.emit(Event::GameStart {
            starting_player: by,
        });
        for i in 0..n {
            let p = PlayerId(u8::try_from(i).unwrap_or(0));
            for _ in 0..7 {
                self.draw(p);
            }
        }
    }

    /// The untap step's actions once any "you may choose not to untap"
    /// questions are answered: `keep` stay tapped.
    fn finish_untap(&mut self, active: PlayerId, asked: &[ObjId], keep: &[ObjId]) {
        // CR 502.3: "Players can't untap more than one creature during
        // their untap steps.": past the limit, the rest stay tapped, those
        // the player chose to untap first.
        let limits = self.untap_limits(active);
        let mut kept: Vec<ObjId>;
        let keep = if limits.is_empty() {
            keep
        } else {
            kept = keep.to_vec();
            for (n, filter, src, who) in limits {
                let cands = self.untap_limited(active, filter, src, who);
                let (chosen, rest): (Vec<ObjId>, Vec<ObjId>) = cands
                    .into_iter()
                    .filter(|id| !kept.contains(id))
                    .partition(|id| asked.contains(id));
                kept.extend(chosen.into_iter().chain(rest).skip(usize::from(n)));
            }
            &kept
        };
        // "Creatures don't untap during target player's next untap step":
        // this one, every creature (any player's, Seedborn Muse's too).
        let no_creatures = self.player(active).skip_creature_untap > 0;
        if no_creatures {
            self.player_mut(active).skip_creature_untap -= 1;
        }
        self.untap_all(active, keep, no_creatures);
        self.untap_others(active, no_creatures);
        // Land plays are counted per turn (CR 305.2): an additional
        // beginning phase's untap step (CR 500.8) doesn't start them over.
        if self.resume_step.is_none() {
            for p in 0..self.num_players() {
                self.players[p].lands_played_this_turn = 0;
                self.players[p].extra_land_plays = 0;
            }
        }
        self.flow = Flow::EndStep;
    }

    /// The next tapped permanent of `active` with "You may choose not to
    /// untap this creature during your untap step" not yet `asked` about
    /// (CR 502.3); one that phases out instead (CR 702.26a), or that
    /// wouldn't untap anyway, isn't asked about.
    fn next_may_not_untap(
        &self,
        active: PlayerId,
        asked: &[ObjId],
        keep: &[ObjId],
    ) -> Option<ObjId> {
        self.next_may_not_untap_kw(active, asked)
            .or_else(|| self.next_untap_limited(active, asked, keep))
    }

    /// How many "each player chooses artifact, creature, or land during
    /// their untap step" abilities apply to `active`'s untap step
    /// (Storage Matrix; `PlayerStaticKind::UntapChosenType`).
    fn untap_type_choices(&self) -> usize {
        if self.player_static_sources == 0 {
            return 0;
        }
        self.player_statics_of()
            .filter(|(_, kind, _)| matches!(kind, crate::card::PlayerStaticKind::UntapChosenType))
            .count()
    }

    /// The first source of such an ability, to name the choice.
    fn untap_type_source(&self) -> Option<ObjId> {
        self.player_statics_of()
            .find(|(_, kind, _)| matches!(kind, crate::card::PlayerStaticKind::UntapChosenType))
            .map(|(_, _, id)| id)
    }

    /// The untap limits on `active`'s untap step (CR 502.3,
    /// `PlayerStaticKind::UntapLimit`): how many, the pooled filter, the
    /// source and its controller.
    fn untap_limits(
        &self,
        active: PlayerId,
    ) -> smallvec::SmallVec<[(u8, u16, ObjId, PlayerId); 2]> {
        if self.player_static_sources == 0 {
            return smallvec::SmallVec::new();
        }
        self.player_statics_of()
            .filter_map(|(who, kind, src)| match kind {
                crate::card::PlayerStaticKind::UntapLimit { players, n, filter }
                    if self.rule_players_include(players, who, src, active) =>
                {
                    Some((n, filter, src, who))
                }
                _ => None,
            })
            .collect()
    }

    /// `active`'s tapped permanents that an untap limit counts: matching
    /// its filter and about to untap.
    fn untap_limited(
        &self,
        active: PlayerId,
        filter: u16,
        src: ObjId,
        who: PlayerId,
    ) -> Vec<ObjId> {
        let f = self.pool.filter(filter);
        let no_creatures = self.player(active).skip_creature_untap > 0;
        self.permanents_of(active)
            .filter(|id| {
                let o = &self.objects[*id];
                o.tapped
                    && !self.skips_untap(*id, active)
                    && self.characteristics(*id).is_some_and(|c| {
                        !c.has(Keyword::Phasing)
                            && !c.has(Keyword::DoesntUntap)
                            && !c.has(Keyword::CantBecomeUntapped)
                            && (!no_creatures || !c.is_creature())
                            && f.matches(*id, active, &c, Some(src), Some(who))
                    })
            })
            .collect()
    }

    /// The next permanent to ask about under an untap limit (CR 502.3):
    /// `Accept` keeps it tapped. None once the choice is made: as many
    /// chosen to untap as may, or no more left than may untap.
    fn next_untap_limited(
        &self,
        active: PlayerId,
        asked: &[ObjId],
        keep: &[ObjId],
    ) -> Option<ObjId> {
        for (n, filter, src, who) in self.untap_limits(active) {
            let cands = self.untap_limited(active, filter, src, who);
            let left = cands.iter().filter(|id| !keep.contains(id)).count();
            let chosen = cands
                .iter()
                .filter(|id| asked.contains(id) && !keep.contains(id))
                .count();
            if left > usize::from(n)
                && chosen < usize::from(n)
                && let Some(id) = cands.iter().find(|id| !asked.contains(id))
            {
                return Some(*id);
            }
        }
        None
    }

    /// Under an untap limit still to be chosen (CR 502.3,
    /// `next_untap_limited`), the permanents that may be chosen to untap.
    fn untap_limit_choice(
        &self,
        active: PlayerId,
        asked: &[ObjId],
        keep: &[ObjId],
    ) -> Option<Vec<ObjId>> {
        for (n, filter, src, who) in self.untap_limits(active) {
            let cands = self.untap_limited(active, filter, src, who);
            let left = cands.iter().filter(|id| !keep.contains(id)).count();
            let chosen = cands
                .iter()
                .filter(|id| asked.contains(id) && !keep.contains(id))
                .count();
            if left > usize::from(n) && chosen < usize::from(n) {
                let open: Vec<ObjId> = cands
                    .into_iter()
                    .filter(|id| !asked.contains(id) && !keep.contains(id))
                    .collect();
                if !open.is_empty() {
                    return Some(open);
                }
            }
        }
        None
    }

    /// The next tapped permanent with "You may choose not to untap this
    /// creature" not yet asked about (`next_may_not_untap`).
    fn next_may_not_untap_kw(&self, active: PlayerId, asked: &[ObjId]) -> Option<ObjId> {
        self.permanents_of(active).find(|id| {
            let o = &self.objects[*id];
            o.tapped
                && !self.skips_untap(*id, active)
                && !asked.contains(id)
                && self.characteristics(*id).is_some_and(|c| {
                    c.has(Keyword::MayNotUntap)
                        && !c.has(Keyword::DoesntUntap)
                        && !c.has(Keyword::CantBecomeUntapped)
                })
        })
    }

    /// Whether `id`, which `active` controls, stays tapped in `active`'s next
    /// untap step because of an effect about that one step.
    fn skips_untap(&self, id: ObjId, active: PlayerId) -> bool {
        self.objects[id].marks & crate::state::OBJ_SKIP_UNTAP != 0
            || self.exerted.contains(&(id, active))
            || self.stays_tapped.contains(&(id, active))
    }

    /// Marks the permanents in `list` that stay tapped in `active`'s untap
    /// step, beginning now, if `active` still controls them: if another
    /// player does, the effect does nothing, now or later (Arbalest Elite's
    /// ruling). Those of another player's untap step stay listed, and
    /// untap in this one.
    fn mark_staying_tapped(
        &mut self,
        mut list: Vec<(ObjId, PlayerId)>,
        active: PlayerId,
    ) -> Vec<(ObjId, PlayerId)> {
        list.retain(|&(id, p)| {
            let Some(o) = self.objects.get_mut(id) else {
                return false;
            };
            if p == active && o.controller == active {
                o.marks |= crate::state::OBJ_SKIP_UNTAP;
            }
            p != active
        });
        list
    }

    /// CR 502.1: the active player's phased-out permanents phase in and
    /// their permanents with phasing phase out, all at once (CR 702.26a),
    /// before anything else in the untap step.
    fn untap_step_phasing(&mut self, active: PlayerId) {
        // Judged before any phases in: those don't phase out again.
        let phasing: smallvec::SmallVec<[ObjId; 2]> = self
            .permanents_of(active)
            .filter(|id| {
                self.characteristics(*id)
                    .is_some_and(|c| c.has(Keyword::Phasing))
                    && !self.no_phase_out.iter().any(|(x, _)| x == id)
            })
            .collect();
        if !self.phased_out.is_empty() && !self.rule_in_force(crate::card::RuleKind::NoPhaseIn) {
            self.phase_in_all(active);
        }
        for id in phasing {
            self.phase_out(id, false);
        }
    }

    /// CR 502.3: the active player's permanents untap, all at once: what
    /// keeps a permanent from untapping is judged before any untaps ("for
    /// as long as this creature remains tapped"). `keep` stay tapped by
    /// their controller's choice.
    fn untap_all(&mut self, active: PlayerId, keep: &[ObjId], no_creatures: bool) {
        // CR 701.43a: an exerted permanent stays tapped through the untap
        // step of the player who exerted it, not another controller's.
        // So for "doesn't untap during your next untap step".
        if !self.exerted.is_empty() {
            let list = std::mem::take(&mut self.exerted);
            self.exerted = self.mark_staying_tapped(list, active);
        }
        if !self.stays_tapped.is_empty() {
            let list = std::mem::take(&mut self.stays_tapped);
            self.stays_tapped = self.mark_staying_tapped(list, active);
        }
        if !self.untap_locks.is_empty() {
            self.apply_untap_locks(active);
        }
        // Sized up front: a filtered iterator would grow it push by push.
        let mut perms: Vec<(ObjId, bool)> = Vec::with_capacity(self.battlefield.len());
        perms.extend(self.permanents_of(active).map(|id| {
            let stays = self
                .characteristics(id)
                .is_some_and(|c| c.has(Keyword::DoesntUntap) || (no_creatures && c.is_creature()));
            (id, stays || keep.contains(&id))
        }));
        for (id, doesnt_untap) in perms {
            let o = &mut self.objects[id];
            o.controlled_since_turn_start = true;
            let skip = o.marks & crate::state::OBJ_SKIP_UNTAP != 0;
            o.marks &= !crate::state::OBJ_SKIP_UNTAP;
            if skip || doesnt_untap {
                continue;
            }
            self.untap(id);
        }
    }

    /// "Untap this creature during each other player's untap step" (CR
    /// 502.3): the other players' permanents with it untap too.
    fn untap_others(&mut self, active: PlayerId, no_creatures: bool) {
        let ids: smallvec::SmallVec<[ObjId; 4]> = self
            .battlefield
            .iter()
            .copied()
            .filter(|id| {
                let o = &self.objects[*id];
                o.controller != active
                    && o.tapped
                    && self.characteristics(*id).is_some_and(|c| {
                        // "Doesn't untap during its controller's untap
                        // step" (Meekstone) isn't about this one.
                        c.has(Keyword::UntapsDuringOthers) && !(no_creatures && c.is_creature())
                    })
            })
            .collect();
        for id in ids {
            self.untap(id);
        }
    }

    /// Turn-based actions at the start of the current step (CR 500.1 and the
    /// step rules), then priority or straight to the end of the step.
    #[allow(clippy::too_many_lines)] // one arm per step
    fn begin_step(&mut self) {
        let active = self.active_player;
        if self.step == Step::Upkeep {
            self.upkeeps_this_turn = self.upkeeps_this_turn.saturating_add(1);
            if !self.no_phase_out.is_empty() {
                self.no_phase_out.retain(|(_, p)| *p != active);
            }
            // CR 702.30a: what came under their control since the
            // beginning of their last upkeep.
            for i in 0..self.battlefield.len() {
                let o = &mut self.objects[self.battlefield[i]];
                if o.controller == active {
                    let due = o.marks & crate::state::OBJ_ECHO_DUE != 0;
                    o.marks &= !(crate::state::OBJ_ECHO_DUE | crate::state::OBJ_ECHO_OWED);
                    if due {
                        o.marks |= crate::state::OBJ_ECHO_OWED;
                    }
                }
            }
        }
        if matches!(self.step, Step::PrecombatMain | Step::PostcombatMain) {
            self.mains_this_turn = self.mains_this_turn.saturating_add(1);
            if self.mains_this_turn == 2 && !self.late_combats.is_empty() {
                for anchor in std::mem::take(&mut self.late_combats) {
                    self.queue_late_combat(anchor);
                }
            }
        }
        if self.step == Step::End {
            self.end_steps_this_turn = self.end_steps_this_turn.saturating_add(1);
            // "until the next end step" (Niko, Light of Hope).
            if !self.temp_copies.is_empty() {
                self.end_step_copies();
            }
        }
        // CR 500.11: "skips their next untap step": the step doesn't
        // happen, nothing in it untaps (the turn's land plays still start
        // over, CR 305.2).
        // "Skip the untap step of that turn" (Savor the Moment) is about
        // this turn alone, and a "next untap step" owed besides waits for
        // one not skipped already (CR 614.10a; Avizoa's ruling).
        if self.step == Step::Untap
            && (self.players[active.index()].skip_untap > 0 || self.skip_untap_turn)
        {
            if !std::mem::take(&mut self.skip_untap_turn) {
                self.players[active.index()].skip_untap -= 1;
            }
            if self.resume_step.is_none() {
                for p in 0..self.num_players() {
                    self.players[p].lands_played_this_turn = 0;
                    self.players[p].extra_land_plays = 0;
                }
            }
            self.flow = Flow::EndStep;
            return;
        }
        if matches!(self.step, Step::PrecombatMain | Step::PostcombatMain) {
            self.mains_begun = self.mains_begun.saturating_add(1);
        }
        self.emit(Event::StepBegin { step: self.step });
        match self.step {
            Step::Untap => {
                self.untap_step_phasing(active);
                // CR 502.2, 731.2: day may become night, or night day.
                if self.desig.day_night != crate::state::DayNight::Neither {
                    self.day_night_check();
                }
                // "each player chooses artifact, creature, or land during
                // their untap step" (Storage Matrix): chosen first.
                if self.untap_type_choices() > 0 {
                    self.flow = Flow::ChoosingUntapType { chosen: Vec::new() };
                    return;
                }
                // CR 502.3: "You may choose not to untap this creature
                // during your untap step": asked first.
                if self.next_may_not_untap(active, &[], &[]).is_some() {
                    self.flow = Flow::ChoosingUntap {
                        asked: Vec::new(),
                        keep: Vec::new(),
                    };
                    return;
                }
                self.finish_untap(active, &[], &[]);
            }
            Step::Draw => {
                // CR 103.8a: the starting player skips this step on their
                // first turn (`end_step`); a game set up to start in it has
                // no draw. An additional draw step that turn has one.
                self.drawn_before_draw_step = self.tallied(crate::card::TurnEvent::Drew, active);
                if !std::mem::take(&mut self.set_up_in_first_draw) {
                    self.draw_n(active, 1);
                }
                // "You draw a card during each opponent's draw step."
                // (Teferi, Who Slows the Sunset's emblem): right after.
                if self.player_static_sources > 0 {
                    let more: Vec<PlayerId> = self
                        .player_statics_of()
                        .filter(|(who, kind, _)| {
                            *who != active
                                && *kind == crate::card::PlayerStaticKind::DrawInOpponentsDrawSteps
                        })
                        .map(|(who, ..)| who)
                        .collect();
                    for p in more {
                        self.draw_n(p, 1);
                    }
                }
                self.give_priority(active);
            }
            Step::BeginningOfCombat => {
                self.combat = Some(CombatState::default());
                self.ninjutsu.clear();
                self.combat_started_at = self.next_timestamp;
                self.combats_this_turn = self.combats_this_turn.saturating_add(1);
                // "You control target opponent during their next combat
                // phase": the next one they take, a skipped one not
                // counted (Secret of Bloodbending's ruling).
                let (turn, combat) = (self.turn_number, self.combats_this_turn);
                for c in &mut self.player_control {
                    if c.combat_only && c.turn.is_none() && c.controlled == active {
                        c.turn = Some(turn);
                        c.combat = combat;
                    }
                }
                // "attacks during its controller's next combat phase".
                let now = u32::from(self.combats_this_turn);
                for i in 0..self.attack_demands.len() {
                    let d = &self.attack_demands[i];
                    if d.span == crate::card::DemandSpan::NextCombat
                        && d.started.is_none()
                        && d.creature
                            .and_then(|c| self.objects.get(c))
                            .is_some_and(|o| o.controller == active)
                    {
                        self.attack_demands[i].started = Some(now);
                    }
                }
                self.give_priority(active);
            }
            Step::DeclareAttackers => {
                if self.eligible_attackers(active).next().is_some() {
                    self.flow = Flow::DeclareAttackers {
                        chosen: Vec::new(),
                        incremental: false,
                    };
                } else {
                    // CR 508.2: the active player gets priority though
                    // nothing can attack; CR 508.8 skips only the blockers
                    // and damage steps.
                    self.give_priority(active);
                }
            }
            Step::DeclareBlockers => {
                let defender = self.opponent(active);
                // CR 508.8: with no attackers left the step still happens,
                // and there is nothing to block.
                if !self.creatures_attacked() {
                    self.flow = Flow::EndStep;
                } else if self
                    .combat
                    .as_ref()
                    .is_some_and(|c| !c.attackers.is_empty())
                    && self.eligible_blockers(defender).next().is_some()
                {
                    self.flow = Flow::DeclareBlockers {
                        chosen: Vec::new(),
                        incremental: false,
                    };
                } else {
                    self.finish_blocks(Vec::new());
                }
            }
            Step::FirstStrikeDamage => {
                if self.any_first_strike_in_combat() {
                    let struck: Vec<ObjId> = self
                        .combat
                        .as_ref()
                        .map(|c| {
                            c.creatures()
                                .filter(|id| self.deals_damage_this_step(*id, true))
                                .collect()
                        })
                        .unwrap_or_default();
                    if let Some(c) = self.combat.as_mut() {
                        c.had_first_strike_step = true;
                        c.struck_first = struck;
                    }
                    self.start_damage_assignment(true);
                } else {
                    self.flow = Flow::EndStep;
                }
            }
            Step::CombatDamage => {
                if self.creatures_attacked() {
                    self.start_damage_assignment(false);
                } else {
                    self.flow = Flow::EndStep;
                }
            }
            Step::Cleanup => {
                self.entered_x.clear();
                self.reflexive_x.clear();
                self.reflexive_moved.clear();
                self.reflexive_revealed.clear();
                self.batch_kept.clear();
                self.attack_caused.clear();
                self.pending_granters.clear();
                self.flow = Flow::Discarding;
            }
            // CR 714.3c: as the precombat main phase begins, the active
            // player puts a lore counter on each Saga they control with
            // one or more chapter abilities.
            Step::PrecombatMain if self.saga_count > 0 => {
                let sagas: Vec<ObjId> = self
                    .permanents_of(active)
                    .filter(|id| {
                        self.pool.get(self.objects[*id].def).final_chapter > 0
                            && self.final_chapter_now(*id).is_some()
                    })
                    .collect();
                for id in sagas {
                    self.add_counters(id, crate::card::CounterKind::Lore, 1);
                }
                self.give_priority(active);
            }
            Step::Upkeep
            | Step::PrecombatMain
            | Step::EndOfCombat
            | Step::PostcombatMain
            | Step::End => self.give_priority(active),
        }
    }

    /// CR 722.3c: the copy of a prepared permanent's prepare spell is
    /// made in exile and cast from there; the permanent stops being
    /// prepared as it is cast (CR 601.2i). The copy remembers the
    /// permanent in `attached_to` (unused on the stack) in case the cast
    /// is rewound.
    fn cast_prepared(&mut self, player: PlayerId, perm: ObjId) {
        let Some(face) = self.prepare_spell(perm) else {
            return;
        };
        self.objects[perm].marks &= !crate::state::OBJ_PREPARED;
        let copy = self.new_object(face, player, Zone::Exile);
        self.objects[copy].cast = self.objects[copy].cast.copied();
        self.player_mut(player).exile.push(copy);
        let spell = self.begin_way(
            player,
            cast_way::CastWay::new(copy, crate::state::AltCast::None),
        );
        self.objects[spell].attached_to = Some(perm);
    }

    /// CR 726: a spell or ability that turns out to have no legal target
    /// as it is put on the stack is rewound; nothing has been paid yet.
    fn undo_cast(&mut self, spell: ObjId, is_ability: bool) {
        if !is_ability {
            self.top_hidden = None;
        }
        let o = &self.objects[spell];
        let (controller, source, def) = (o.controller, o.ability.map(|a| a.source), o.def);
        // Counted for the legality check: a spell or an activated ability,
        // not a triggered ability removed for want of a target.
        if o.ability.as_ref().is_none_or(|a| {
            matches!(
                self.pool.ability(a.ability),
                crate::card::AbilityDef::Activated(_)
            )
        }) {
            self.undone_actions += 1;
        }
        if is_ability {
            // A Saga whose last chapter ability is removed for want of
            // a target is sacrificed (CR 714.4): the state-based check
            // must look again.
            self.sba_touch();
            self.emit(Event::TriggerRemoved {
                source: source.unwrap_or(spell),
                def,
            });
            self.remove_from_game(spell);
        } else if o.cast.copy() {
            // A copy cast from exile (CR 722.3c, 702.99a) goes back to
            // being an uncast copy: none remains; a prepared permanent is
            // prepared again.
            if let Some(perm) = self.objects[spell].attached_to
                && self
                    .objects
                    .get(perm)
                    .is_some_and(|p| p.zone == Zone::Battlefield)
            {
                self.objects[perm].marks |= crate::state::OBJ_PREPARED;
            }
            self.x_values.retain(|(id, _)| *id != spell);
            self.remove_from_game(spell);
        } else {
            // Back to where it was cast from (CR 733.1); from outside the
            // game, to the hand (KNOWN-ISSUES).
            let back = match o.cast.cast_from() {
                _ if o.cast.flashback() => Zone::Graveyard,
                Some(z @ (Zone::Graveyard | Zone::Library)) => z,
                Some(Zone::Exile)
                    if self
                        .cast_origin
                        .is_none_or(|(s, _, z)| s != spell || z == Zone::Exile) =>
                {
                    Zone::Exile
                }
                _ => Zone::Hand,
            };
            self.x_values.retain(|(id, _)| *id != spell);
            self.divisions.retain(|(id, _)| *id != spell);
            self.bargains.retain(|(id, _)| *id != spell);
            self.casualties.retain(|(id, _)| *id != spell);
            self.harmonized.retain(|(id, ..)| *id != spell);
            self.offered.retain(|id| *id != spell);
            self.conspire_taps.retain(|(id, _)| *id != spell);
            self.hand_exile_picks.retain(|(id, _)| *id != spell);
            self.phyrexian_life.retain(|(id, _)| *id != spell);
            self.uncounterable_answers.retain(|(id, _)| *id != spell);
            self.splices.retain(|s| s.spell != spell);
            // It was never cast, so nothing exiles it (CR 733.1).
            self.grave_cast_spells.retain(|(id, _)| *id != spell);
            self.objects[spell].cast.set_flashback(false);
            // (Only the top card of a library is cast from it.)
            let card = self.move_object(spell, back, back == Zone::Library);
            // What let it be cast from exile lets it be cast again.
            if back == Zone::Exile
                && let Some((s, was, _)) = self.cast_origin
                && s == spell
            {
                if let Some(e) = &mut self.exile_casts {
                    for pe in e.playable.iter_mut().filter(|pe| pe.card == was) {
                        pe.card = card;
                    }
                }
                for l in self.linked_exiles.iter_mut().filter(|l| l.card == was) {
                    l.card = card;
                }
            }
            let offered = self
                .cast_origin
                .filter(|(s, ..)| *s == spell)
                .is_some_and(|(_, was, _)| self.put_uncast(was, card));
            self.give_priority(controller);
            if !offered {
                self.undone_cast = Some((card, self.version));
            }
            return;
        }
        self.give_priority(controller);
    }

    /// The card an effect offered as `was`, now `card`, hasn't been cast:
    /// it goes where the effect puts a card not cast
    /// (`ExileCasts::if_uncast`). Whether the effect says where.
    fn put_uncast(&mut self, was: ObjId, card: ObjId) -> bool {
        use crate::state::IfUncast;
        let Some(e) = self.exile_casts.as_mut() else {
            return false;
        };
        // "Then that player puts the rest into their graveyard." (Talent of
        // the Telepath), once nothing is pending.
        if let Some(c) = e.then_graveyard.iter_mut().find(|c| **c == was) {
            *c = card;
            return true;
        }
        let Some(i) = e.if_uncast.iter().position(|(c, _)| *c == was) else {
            return false;
        };
        let to = e.if_uncast.swap_remove(i).1;
        let Some(o) = self
            .objects
            .get_mut(card)
            .filter(|o| matches!(o.zone, Zone::Exile | Zone::Library))
        else {
            return true;
        };
        match to {
            IfUncast::Hand => {
                // What players saw of it they still know in the hand.
                let seen = o.revealed;
                let new = self.move_object(card, Zone::Hand, false);
                if let Some(o) = self.objects.get_mut(new)
                    && o.zone == Zone::Hand
                {
                    o.revealed = seen;
                }
            }
            IfUncast::LibraryBottom => {
                self.move_object(card, Zone::Library, false);
            }
            IfUncast::Graveyard => {
                self.move_object(card, Zone::Graveyard, false);
            }
            IfUncast::Exile => {
                if o.zone != Zone::Exile {
                    self.move_object(card, Zone::Exile, false);
                }
            }
            IfUncast::Madness => self.decline_madness(card),
        }
        true
    }

    /// CR 702.35a: a card discarded into exile with madness and not cast
    /// goes to its owner's graveyard.
    fn decline_madness(&mut self, card: ObjId) {
        // Marks the move for `madness_uncast` (CR 400.7k).
        self.objects[card].alt = crate::state::AltCast::Madness;
        let new = self.move_object(card, Zone::Graveyard, true);
        // CR 400.7k, 702.35c: effects about the discarded card find it
        // there ("if you discarded this card this turn").
        if self
            .objects
            .get(new)
            .is_some_and(|o| o.zone == Zone::Graveyard)
        {
            self.note_discarded(new);
        }
    }

    fn give_priority(&mut self, p: PlayerId) {
        self.priority = p;
        self.consecutive_passes = 0;
        self.flow = Flow::Priority;
    }

    /// CR 514.2 onward: remove damage, end "until end of turn" effects, then
    /// the 514.3a check.
    /// CR 402.2, 514.1: the hand size `p` discards down to (`usize::MAX`
    /// for none): seven, then every effect that changes it in timestamp
    /// order (CR 613.11; Necrodominance's ruling: "if you have multiple
    /// effects that change your maximum hand size, apply them in timestamp
    /// order").
    fn max_hand_size(&self, p: PlayerId) -> usize {
        use crate::state::HandSizeEffect;
        /// What one effect does to it.
        #[derive(Copy, Clone)]
        enum Change {
            None,
            Set(i64),
            Add(i64),
        }
        let pl = self.player(p);
        let mut changes: smallvec::SmallVec<[(crate::ids::Timestamp, Change); 4]> = pl
            .hand_size_effects
            .iter()
            .filter_map(|(at, e)| {
                Some((
                    *at,
                    match e {
                        HandSizeEffect::None => Change::None,
                        HandSizeEffect::NoneUntil(turn) if pl.turns_begun < *turn => Change::None,
                        HandSizeEffect::NoneUntil(_) => return None,
                        HandSizeEffect::NoneWhile(id) => {
                            let o = self.objects.get(*id)?;
                            if o.zone != Zone::Battlefield || o.controller != p {
                                return None;
                            }
                            Change::None
                        }
                        HandSizeEffect::Less(n) => Change::Add(-i64::from(*n)),
                    },
                ))
            })
            .collect();
        // An emblem's "You have no maximum hand size." (Mordenkainen,
        // Tamiyo, the Moon Sage; CR 114.4) counts as the battlefield's do.
        for id in self.battlefield.iter().chain(&self.emblems) {
            let o = &self.objects[*id];
            // One given to a permanent ("Enchanted creature has 'You have
            // no maximum hand size'", Nerd Rage) is its controller's too.
            let printed = self.own_abilities(*id);
            let now = self.characteristics(*id);
            let given = now
                .iter()
                .flat_map(|c| &c.abilities)
                .filter(|a| !printed.contains(a));
            for a in printed.iter().chain(given) {
                if let crate::card::AbilityDef::HandSize { whose, delta, set } =
                    self.pool.ability(*a)
                {
                    let applies = match whose {
                        crate::card::Who::Any => true,
                        crate::card::Who::You => o.controller == p,
                        crate::card::Who::Opponents => o.controller != p,
                    };
                    if applies && !(printed.contains(a) && self.abilities_lost(*id)) {
                        let change = match delta {
                            None => Change::None,
                            // "Your maximum hand size is eight."
                            Some(d) if *set => Change::Set(i64::from(*d)),
                            Some(d) => Change::Add(i64::from(*d)),
                        };
                        changes.push((self.effect_timestamp(*id), change));
                    }
                }
            }
        }
        // "Your maximum hand size is equal to ..."
        if self.player_static_sources > 0 {
            for (who, kind, src) in self.player_statics_of() {
                if let crate::card::PlayerStaticKind::HandSizeCount { opponents, n } = kind
                    && (who == p) != opponents
                {
                    let n = i64::from(self.eval_num_of(n, src, who));
                    changes.push((self.effect_timestamp(src), Change::Set(n)));
                }
            }
        }
        changes.sort_by_key(|(at, _)| *at);
        let mut size = Some(7);
        for (_, c) in changes {
            size = match c {
                Change::None => None,
                Change::Set(k) => Some(k),
                Change::Add(k) => size.map(|n| n + k),
            };
        }
        size.map_or(usize::MAX, |n| usize::try_from(n.max(0)).unwrap_or(0))
    }

    /// CR 724.1d: after "End the turn." the current step ends and the game
    /// skips straight to the cleanup step, creatures leaving combat; the
    /// end step (and its triggers, CR 724.1e) is skipped.
    fn skip_to_cleanup(&mut self) {
        // CR 724.1c: state-based actions are checked first (tokens returned
        // to a hand cease to exist before the discard); no player gets
        // priority, and no triggered ability goes on the stack until the
        // cleanup step.
        self.sba_loop();
        // The step ends as any does (CR 724.1d): mana the players don't
        // lose "as steps and phases end" stays.
        self.empty_pools(false, self.step == Step::Cleanup);
        if self.combat.take().is_some() {
            self.combat_bump();
        }
        self.pending_combat_attackers = None;
        self.combat_attackers = None;
        self.extra_phases.clear();
        self.extra_steps.clear();
        self.upkeep_phase = false;
        self.resume_step = None;
        self.cleanup_repeat = false;
        self.step = Step::Cleanup;
        self.flow = Flow::BeginStep;
    }

    /// Effects that last "until the end of your next upkeep" expire as that
    /// step ends.
    fn end_upkeep_effects(&mut self) {
        let (active, turn) = (self.active_player, self.turn_number);
        let over = |e: &crate::state::ContinuousEffect| {
            matches!(e.duration, Duration::UntilEndOfYourNextUpkeep(p, from)
                if p == active && turn > from)
        };
        if self.effects.iter().any(over) {
            self.effects.retain(|e| !over(e));
            self.cbump();
            self.sba_touch();
        }
    }

    /// CR 500.5a, 511.2: effects that last "until end of combat" expire as
    /// the combat phase ends.
    #[cold]
    #[inline(never)]
    fn end_combat_effects(&mut self) {
        self.combat_durations = 0;
        let ends = Duration::UntilEndOfCombat;
        let ended: Vec<ObjId> = self
            .effects
            .iter()
            .filter(|e| e.duration == ends)
            .flat_map(|e| match &e.affected {
                crate::state::Affected::Objects(set) => set.to_vec(),
                crate::state::Affected::Filter { .. } => Vec::new(),
            })
            .collect();
        let had_control = self
            .effects
            .iter()
            .any(|e| e.duration == ends && e.parts.contains(&crate::card::Modification::Control));
        self.effects.retain(|e| e.duration != ends);
        self.replacements.retain(|e| e.duration != ends);
        self.rules.retain(|e| e.duration != ends);
        self.player_grants.retain(|g| g.duration != ends);
        // Before the events: what watches them reads characteristics.
        self.cbump();
        // What an effect gave may have kept an Aura or Equipment legally
        // attached, or a creature alive (CR 704.5).
        if !ended.is_empty() {
            self.sba_touch();
        }
        for affected in ended {
            self.emit(Event::EffectEnded { affected });
        }
        if had_control {
            self.control_effects = u32::try_from(
                self.effects
                    .iter()
                    .filter(|e| e.parts.contains(&crate::card::Modification::Control))
                    .count(),
            )
            .unwrap_or(u32::MAX);
            self.control_dirty = true;
            self.sync_control();
        }
        self.cbump();
    }

    /// Whether a new turn could change what a state-based action reads: a
    /// static ability on the battlefield ("during turns other than yours,
    /// this Vehicle is an artifact creature"), a copy exception's, a
    /// player-level static, an emblem, or a stored effect or rule.
    /// Without any, characteristics are the printed values plus counters
    /// (`layers::pass`'s fast path), which no turn changes.
    fn turn_may_change_characteristics(&self) -> bool {
        !self.effects.is_empty()
            || !self.emblems.is_empty()
            || !self.rules.is_empty()
            || !self.player_rules.is_empty()
            || self.player_static_sources > 0
            || self.desig.tempted != [0; 4]
            || self.battlefield.iter().any(|id| {
                let o = &self.objects[*id];
                o.except.is_some() || self.pool.get(o.def).has_static()
            })
    }

    /// CR 514.2: permanents whose control effects ended in this cleanup
    /// step go back to their owners (or to an effect still in force).
    /// Before the turn's delayed triggers end: "When you lose control of
    /// that Equipment this turn" sees it (Stolen Uniform's ruling).
    fn return_ended_control(&mut self) {
        if self.control_effects == 0 {
            return;
        }
        self.cbump();
        let control_left = u32::try_from(
            self.effects
                .iter()
                .filter(|e| e.parts.contains(&crate::card::Modification::Control))
                .count(),
        )
        .unwrap_or(u32::MAX);
        if control_left != self.control_effects {
            self.control_effects = control_left;
            self.control_dirty = true;
            self.sync_control();
        }
    }

    /// CR 603.7c: "when that creature dies this turn" ends unfired.
    /// "Until your next turn, whenever ..." outlasts it, and "until the
    /// end of your next turn" outlasts all but that turn's (CR 611.2b).
    fn end_delayed_triggers(&mut self, p: PlayerId, turn: u32) {
        if !self.delayed_triggers.is_empty() {
            self.return_ended_control();
            let pool = std::sync::Arc::clone(&self.pool);
            self.delayed_triggers.retain(|d| {
                // "The end step on your next turn" (Kav Landseeker) that
                // didn't happen (Time Stop) isn't the turn after's.
                if p == d.controller
                    && turn > d.turn
                    && matches!(pool.ability(d.ability.ability),
                        crate::card::AbilityDef::Triggered(t)
                            if matches!(t.trigger, crate::card::TriggerSpec::OnNextTurn(_)))
                {
                    return false;
                }
                !d.this_turn
                    || match d.until {
                        crate::state::DelayedUntil::ThisTurn => false,
                        crate::state::DelayedUntil::YourNextTurn => true,
                        crate::state::DelayedUntil::EndOfYourNextTurn => {
                            !(p == d.controller && turn > d.turn)
                        }
                    }
            });
        }
    }

    /// What effects let players do "this turn" or "until end of turn" ends
    /// in the cleanup step (CR 514.2), before anyone may get priority there
    /// (CR 514.3a); so do "can't be regenerated this turn" and being
    /// saddled (CR 702.171b). Runs again in each further cleanup step.
    fn end_turn_permissions(&mut self) {
        self.next_spell_less = [0; 4];
        self.next_spell_free.clear();
        self.next_uncounterable = 0;
        // "Until your next turn, ..." outlasts the turn (CR 611.2b).
        self.turn_spell_changes
            .retain(|tc| tc.until_turn_of.is_some());
        self.outside_plays.clear();
        self.search_ban_ignored.clear();
        self.no_regen.clear();
        if !self.saddled.is_empty() {
            self.saddled.clear();
            self.cbump();
        }
        let active = self.active_player;
        if let Some(e) = &mut self.exile_casts {
            e.one_of_plays.clear();
            e.playable.retain(|pe| match pe.until {
                crate::card::PlayUntil::ThisTurn => false,
                // The turn is counted as the next begins (`own_ends`).
                crate::card::PlayUntil::EndOfYourNextTurn => pe.player != active || pe.own_ends > 1,
                _ => true,
            });
        }
    }

    #[allow(clippy::too_many_lines)] // one line per state that ends with the turn
    fn finish_cleanup(&mut self) {
        self.combat_durations = 0;
        // Only permanents are dealt damage (CR 120.3), and a permanent
        // that changes zones is a new object without it (CR 400.7): the
        // battlefield and the phased-out permanents hold all there is.
        debug_assert!(
            self.objects
                .iter()
                .filter(|(id, _)| {
                    !self.battlefield.contains(id) && !self.phased_out.iter().any(|p| p.id == *id)
                })
                .all(|(_, o)| o.damage == 0 && !o.deathtouch_damage),
            "damage on an object that is not a permanent"
        );
        // "Damage isn't removed from this creature during cleanup steps."
        // (CR 514.2), unless it has lost that ability.
        let keep: smallvec::SmallVec<[ObjId; 2]> = if self.mark_sources > 0 {
            self.battlefield
                .iter()
                .copied()
                .filter(|id| {
                    self.objects[*id].damage > 0
                        && self
                            .marks_in_force(*id)
                            .has(crate::card::Marks::KEEPS_DAMAGE)
                })
                .collect()
        } else {
            smallvec::SmallVec::new()
        };
        let objects = &mut self.objects;
        let damaged = self
            .battlefield
            .iter()
            .chain(self.phased_out.iter().map(|p| &p.id));
        for id in damaged {
            let Some(o) = objects.get_mut(*id) else {
                continue;
            };
            if keep.contains(id) {
                continue;
            }
            o.damage = 0;
            o.deathtouch_damage = false;
        }
        let (p, turn) = (self.active_player, self.turn_number);
        let ended: Vec<ObjId> = self
            .effects
            .iter()
            .filter(|e| e.duration.ends_at_cleanup(p, turn))
            .flat_map(|e| match &e.affected {
                crate::state::Affected::Objects(set) => set.to_vec(),
                crate::state::Affected::Filter { .. } => Vec::new(),
            })
            .collect();
        let effects_before = self.effects.len();
        self.effects
            .retain(|e| !e.duration.ends_at_cleanup(p, turn));
        let effects_ended = self.effects.len() != effects_before;
        self.text_changes
            .retain(|t| !t.duration.ends_at_cleanup(p, turn));
        self.replacements.retain(|e| !e.duration.ends_with_turn());
        self.rules.retain(|e| !e.duration.ends_with_turn());
        // "for the rest of the game" (Stigma Lasher) stays.
        self.player_rules.retain(|r| r.kind.for_game());
        self.cast_caps.clear();
        if !self.cast_bans.is_empty() {
            self.cast_bans
                .retain(|b| !b.duration.ends_at_cleanup(p, turn));
        }
        self.untargetable.clear();
        self.untargetable_groups.clear();
        if !self.temp_copies.is_empty() {
            self.end_temp_copies(None);
        }
        self.placed_together.clear();
        if !self.face_statuses.is_empty() {
            let objects = &self.objects;
            self.face_statuses.retain(|s| objects.contains_key(s.obj));
        }
        if !self.player_grants.is_empty() {
            self.player_grants.retain(|g| !g.duration.ends_with_turn());
        }
        self.granted_flashback.clear();
        self.granted_flashback_free.clear();
        self.granted_graveyard_cast.clear();
        self.granted_graveyard_play.clear();
        self.top_grants.clear();
        self.loyalty_any_time.clear();
        self.loyalty_twice.clear();
        self.loyalty_again.clear();
        self.loyalty_twice_walkers.clear();
        self.grave_turn_grants.clear();
        self.granted_harmonize.clear();
        self.granted_embalm.clear();
        self.end_delayed_triggers(p, turn);
        self.end_turn_permissions();
        // "Until end of turn, whenever a player taps an Island for mana"
        // (High Tide) ended with them.
        self.mana_trigger_sources -= std::mem::take(&mut self.eot_mana_triggers);
        // "Until end of turn, if you tap a land you control for mana, it
        // produces {U} instead of any other type." (Deep Water).
        if !self.turn_mana_shifts.is_empty() {
            self.turn_mana_shifts.clear();
            self.cbump();
        }
        // "This turn, creatures can't attack unless their controller pays
        // {X} for each attacking creature they control." (War Tax).
        self.turn_combat_taxes.clear();
        if !self.spell_grants.is_empty() {
            self.spell_grants.clear();
        }
        // What an effect gave may have kept an Aura or Equipment legally
        // attached, or a creature alive (CR 704.5).
        if !ended.is_empty() {
            self.sba_touch();
        }
        // The effects that ended were on the board. The rest of what ends
        // with the turn (damage, rules, grants, permissions) is off it.
        let ended_bump = |state: &mut GameState| {
            if effects_ended {
                state.cbump();
            } else {
                state.off_board_bump();
                state.sba_touch();
            }
        };
        // Before the events: what watches them reads characteristics.
        ended_bump(self);
        for affected in ended {
            self.emit(Event::EffectEnded { affected });
        }
        ended_bump(self);
        // Control effects that ended: permanents go back to their owners
        // (or to whatever effect still applies).
        self.return_ended_control();
        self.sync_control();
        let acted = self.sba_loop();
        // CR 603.8: a state trigger may be waiting for the turn's effects
        // to end ("When you control no Islands, sacrifice this creature",
        // 724.1f), and is put on the stack in this step.
        if self.state_trigger_sources > 0 {
            self.check_state_triggers();
        }
        if acted || !self.pending_triggers.is_empty() {
            // CR 514.3a: players get priority, then another cleanup step.
            self.cleanup_repeat = true;
            self.give_priority(self.active_player);
        } else {
            self.flow = Flow::EndStep;
        }
    }

    /// "If you had no cards in hand at the beginning of this turn"
    /// (Mindstorm Crown): each player's hand as the turn begins.
    pub(crate) fn record_turn_start_hands(&mut self) {
        self.hand_empty_at_turn_start = self
            .players
            .iter()
            .enumerate()
            .filter(|(_, p)| p.hand.is_empty())
            .fold(0, |a, (i, _)| a | (1 << i.min(7)));
    }

    /// "If it attacked during your last turn": the turn ending is now the
    /// active player's last turn.
    fn record_attacked_last_turn(&mut self) {
        let ending = self.active_player;
        self.combat_damaged_since_turn &= !(1 << ending.index().min(7));
        self.last_turn_ended_at.retain(|(p, _)| *p != ending);
        self.last_turn_ended_at.push((ending, self.next_timestamp));
        self.attacked_last_turn.retain(|(p, _)| *p != ending);
        self.attacked_last_turn
            .extend(self.attackers_this_turn.drain(..).map(|id| (ending, id)));
        if !self.battle_attackers_this_turn.is_empty() {
            self.battle_attackers_this_turn.clear();
            self.cbump();
        }
        self.player_attackers_this_turn.clear();
        self.combat_attacks_from = 0;
    }

    /// The step after the current one: the next in the turn's order,
    /// except that additional phases (CR 500.8) begin as the phase they
    /// were added after ends, and the turn goes on after them with what
    /// would have followed it. `None` after cleanup.
    fn next_step(&self) -> Option<Step> {
        let phase_ends = self.phase_ends();
        if phase_ends && (!self.extra_phases.is_empty() || self.resume_step.is_some()) {
            return self.extra_phases.first().copied().or(self.resume_step);
        }
        self.step.next()
    }

    /// Takes the next additional phase off the queue as it begins (or the
    /// step the turn resumes with after the last).
    /// Whether the current step is the last of its phase (an additional
    /// beginning phase of only an upkeep step ends with it).
    fn phase_ends(&self) -> bool {
        matches!(
            self.step,
            Step::Draw | Step::PrecombatMain | Step::EndOfCombat | Step::PostcombatMain
        ) || (self.upkeep_phase && self.step == Step::Upkeep)
    }

    /// World at War's additional combat and main phases go after the
    /// current one, the turn's second main phase, before any added there
    /// earlier (CR 500.8).
    pub(super) fn queue_late_combat(&mut self, anchor: u32) {
        self.extra_phases
            .splice(0..0, [Step::BeginningOfCombat, Step::PostcombatMain]);
        self.late_combats_queued
            .push((self.extra_phases.len() - 1, anchor));
    }

    /// How many untapped lands each player controls as the turn begins.
    fn count_untapped_lands(&mut self) {
        let mut n = [0u16; 4];
        for id in &self.battlefield {
            let o = &self.objects[*id];
            if !o.tapped && self.characteristics(*id).is_some_and(|c| c.is_land()) {
                n[o.controller.index().min(3)] += 1;
            }
        }
        self.untapped_lands_at_start = n;
    }

    fn take_extra_phase(&mut self, next: Step) {
        if !self.phase_ends() {
            return;
        }
        self.begin_phase(next);
    }

    /// The phase that `next` begins starts: an additional one comes off
    /// the queue, or the turn resumes after the last.
    fn begin_phase(&mut self, next: Step) {
        self.upkeep_phase = false;
        // The restricted combat phase is over.
        if self.step == Step::EndOfCombat {
            self.combat_attackers = None;
        }
        if self.extra_phases.first() == Some(&next) {
            if next == Step::BeginningOfCombat
                && self
                    .pending_combat_attackers
                    .as_ref()
                    .is_some_and(|(_, after)| *after + 1 == self.extra_phases.len())
            {
                self.combat_attackers = self.pending_combat_attackers.take().map(|(f, _)| f);
            }
            // "At the beginning of that combat" (World at War): its delayed
            // trigger is bound to this turn now.
            if next == Step::BeginningOfCombat
                && let Some(i) = self
                    .late_combats_queued
                    .iter()
                    .position(|(after, _)| *after + 1 == self.extra_phases.len())
            {
                let (_, anchor) = self.late_combats_queued.swap_remove(i);
                for dt in &mut self.delayed_triggers {
                    if dt.turn == anchor {
                        dt.turn = self.turn_number;
                    }
                }
            }
            self.extra_phases.remove(0);
            if self.resume_step.is_none() {
                self.resume_step = self.step.next();
            }
            // "additional upkeep steps after this phase": a beginning
            // phase whose untap and draw steps are skipped.
            self.upkeep_phase = next == Step::Upkeep;
        } else if self.resume_step == Some(next) {
            self.resume_step = None;
        }
    }

    /// What follows a skipped combat phase (CR 500.11): the postcombat
    /// main phase, or for an additional combat phase (`queued`) the phase
    /// that comes after it, an additional main phase only if one was
    /// added with it. `queued` becomes whether that one is additional too.
    fn after_skipped_combat(&mut self, queued: &mut bool) -> Step {
        if !*queued {
            return Step::PostcombatMain;
        }
        let Some(after) = self.extra_phases.first().copied().or(self.resume_step) else {
            *queued = false;
            return Step::PostcombatMain;
        };
        *queued = self.extra_phases.first() == Some(&after);
        // The combat phase is over before it began.
        self.combat_attackers = None;
        self.begin_phase(after);
        after
    }

    /// The player whose extra turn comes next, if one is in the game.
    fn next_extra_turn(&mut self) -> Option<PlayerId> {
        self.no_powerup_turn = false;
        self.unpreventable_turn = false;
        self.skip_untap_turn = false;
        self.extra_turn_now = false;
        while let Some(p) = self.extra_turns.pop() {
            // Kang the Conqueror: "During that turn, power-up abilities
            // can't be activated."
            let at = self.extra_turns.len();
            let banned = self.no_powerup_extra.iter().position(|i| *i == at);
            if let Some(i) = banned {
                self.no_powerup_extra.swap_remove(i);
            }
            // Alchemist's Gambit: "During that turn, damage can't be
            // prevented."
            let unpreventable = self.unpreventable_extra.iter().position(|i| *i == at);
            if let Some(i) = unpreventable {
                self.unpreventable_extra.swap_remove(i);
            }
            // Savor the Moment: "Skip the untap step of that turn."
            let no_untap = self.skip_untap_extra.iter().position(|i| *i == at);
            if let Some(i) = no_untap {
                self.skip_untap_extra.swap_remove(i);
            }
            // "If a player would begin an extra turn, that player skips
            // that turn instead." (Ugin's Nexus, CR 614.10).
            let begins = self.player(p).lost.is_none() && !self.extra_turns_skipped(p);
            // "At the beginning of that turn's end step" (Chance for
            // Glory): bound to this turn's number; a turn that is skipped
            // never has an end step.
            if !self.delayed_triggers.is_empty() {
                let anchor = crate::state::extra_turn_anchor(at);
                let now = if begins { self.turn_number } else { 0 };
                for dt in &mut self.delayed_triggers {
                    if dt.turn == anchor {
                        dt.turn = now;
                    }
                }
            }
            if begins {
                self.no_powerup_turn = banned.is_some();
                self.unpreventable_turn = unpreventable.is_some();
                self.skip_untap_turn = no_untap.is_some();
                self.player_mut(p).began_extra_turn = true;
                self.extra_turn_now = true;
                return Some(p);
            }
        }
        None
    }

    /// The mana each player doesn't lose as this step ends (`kept_mana`
    /// bits, by player index): red for the turn ("until end of turn, you
    /// don't lose unspent red mana"; not through the cleanup step), and
    /// what static abilities keep.
    #[cold]
    #[inline(never)]
    fn kept_mana_players(&self, cleanup: bool) -> smallvec::SmallVec<[u8; 4]> {
        let mut out = smallvec::SmallVec::new();
        for i in 0..self.players.len() {
            let p = PlayerId(u8::try_from(i).unwrap_or(0));
            let mut bits = self.kept_mana(p);
            if self.players[i].keep_red_turn && !cleanup {
                bits |= 1 << (crate::mana::Color::Red as u8);
            }
            out.push(bits);
        }
        out
    }

    /// What `p`'s unspent mana becomes if they would lose it ("If you would
    /// lose unspent mana, that mana becomes colorless instead.", Horizon
    /// Stone; "... becomes red instead.", Ozai): of two such effects `p`
    /// chooses one, and no mana would then be lost for the other to
    /// replace (CR 616.1, 616.1f). `None` without any.
    #[cold]
    #[inline(never)]
    fn lost_mana_becomes(&mut self, p: PlayerId) -> Option<crate::mana::Mana> {
        use crate::card::PlayerStaticKind as K;
        let mut red = None;
        let mut colorless = None;
        for (who, kind, src) in self.player_statics_of() {
            match kind {
                K::LostManaBecomesRed if who == p => red = red.or(Some(src)),
                K::LostManaBecomesColorless if who == p => colorless = colorless.or(Some(src)),
                _ => {}
            }
        }
        let to_red = match (red, colorless) {
            (None, None) => return None,
            (Some(r), Some(c)) => {
                let options = [r, c]
                    .iter()
                    .enumerate()
                    .map(|(index, src)| Choice::Replacement {
                        index,
                        def: self.objects[*src].def,
                    })
                    .collect();
                self.choose_mid(p, DecisionKind::ChooseReplacement, options) == 0
            }
            (r, _) => r.is_some(),
        };
        Some(if to_red {
            crate::mana::Mana::Colored(crate::mana::Color::Red)
        } else {
            crate::mana::Mana::Colorless
        })
    }

    /// `p` loses their unspent mana (CR 106.4) but for `stays` and the
    /// restricted mana `held` names; what they would lose becomes red or
    /// colorless instead if an effect says so (`lost_mana_becomes`),
    /// keeping its restriction or rider (the cards' rulings).
    fn lose_mana_but(
        &mut self,
        p: PlayerId,
        stays: crate::mana::ManaPool,
        held: impl Fn(&crate::state::RestrictedMana) -> bool,
    ) {
        let had = self.player(p).mana_pool;
        let mut lost = had;
        for c in 0..5 {
            lost.colored[c] = had.colored[c].saturating_sub(stays.colored[c]);
        }
        lost.colorless = had.colorless.saturating_sub(stays.colorless);
        let goes = |u: &crate::state::RestrictedMana| u.player == p && !held(u);
        let restricted = self.restricted_pool.iter().any(goes);
        if lost.is_empty() && !restricted {
            let ps = self.player_mut(p);
            ps.treasure_mana = ps.treasure_mana.min_each(&had);
            return;
        }
        let becomes = if self.player_static_sources > 0 {
            self.lost_mana_becomes(p)
        } else {
            None
        };
        if restricted {
            if let Some(mana) = becomes {
                for u in self.restricted_pool.iter_mut().filter(|u| goes(u)) {
                    u.mana = mana;
                }
            } else {
                self.restricted_pool.retain(|u| !goes(u));
            }
        }
        let ps = self.player_mut(p);
        ps.mana_pool = stays.min_each(&had);
        // What is lost of a kind is the mana a Treasure made first: the
        // mana that stays is of another source (firebending, Savage
        // Ventmaw), or all of its kind does.
        let mut treasure = 0;
        if !ps.treasure_mana.is_empty() {
            let gone = ps.treasure_mana.min_each(&lost);
            treasure = gone.total();
            for c in 0..5 {
                ps.treasure_mana.colored[c] -= gone.colored[c];
            }
            ps.treasure_mana.colorless -= gone.colorless;
        }
        if let Some(mana) = becomes {
            ps.mana_pool.add_n(mana, lost.total());
            ps.treasure_mana.add_n(mana, treasure);
        }
        ps.treasure_mana = ps.treasure_mana.min_each(&ps.mana_pool);
    }

    /// "Loses all unspent mana" (Power Sink, Worldpurge): what keeps mana
    /// "as steps and phases end" doesn't apply.
    pub(super) fn lose_all_mana(&mut self, p: PlayerId) {
        self.lose_mana_but(p, crate::mana::ManaPool::default(), |_| false);
        let ps = self.player_mut(p);
        ps.combat_mana = 0;
        ps.turn_mana.empty();
    }

    /// The players' mana empties as a step or phase ends (CR 106.4, 500.5).
    /// `combat`: the combat phase goes on, so firebending's mana lasts (CR
    /// 702.189a). `cleanup`: it is the cleanup step, and what lasts "until
    /// end of turn" is over (CR 514.2).
    fn empty_pools(&mut self, combat: bool, cleanup: bool) {
        // "You don't lose unspent red mana as steps and phases end."
        // "Players don't lose unspent mana ..." (Upwelling), "... unspent
        // green mana" (Omnath, Locus of Mana).
        let kept_by: smallvec::SmallVec<[u8; 4]> =
            if self.player_static_sources > 0 || self.players.iter().any(|p| p.keep_red_turn) {
                self.kept_mana_players(cleanup)
            } else {
                smallvec::SmallVec::new()
            };
        let red = crate::mana::Color::Red as usize;
        // In turn order from the active player, as two may have a choice
        // to make (CR 616.1, 101.4).
        let mut p = self.active_player;
        for _ in 0..self.players.len() {
            let kept_bits = kept_by.get(p.index()).copied().unwrap_or(0);
            let ps = self.player_mut(p);
            let pool = ps.mana_pool;
            let keep = if combat {
                ps.combat_mana.min(pool.colored[red])
            } else {
                0
            };
            // "Until end of turn, you don't lose this mana": what is left of
            // it, through the cleanup step (CR 500.5).
            let mut kept = crate::mana::ManaPool::default();
            if !cleanup && !ps.turn_mana.is_empty() {
                kept = ps.turn_mana.min_each(&pool);
                kept.colored[red] = kept.colored[red].min(pool.colored[red] - keep);
            }
            ps.turn_mana = kept;
            ps.combat_mana = keep;
            let mut stays = kept;
            stays.colored[red] += keep;
            // What a static ability (or the turn's rule) keeps stays whole.
            for c in 0..5 {
                if kept_bits & (1 << c) != 0 {
                    stays.colored[c] = pool.colored[c];
                }
            }
            if kept_bits & (1 << 5) != 0 {
                stays.colorless = pool.colorless;
            }
            // Restricted mana of a kept kind stays too, as does what is
            // kept until end of turn.
            self.lose_mana_but(p, stays, |u| {
                let bit = match u.mana {
                    crate::mana::Mana::Colored(c) => 1u8 << (c as u8),
                    _ => 1 << 5,
                };
                kept_bits & bit != 0 || (u.turn && !cleanup)
            });
            p = self.next_player(p);
        }
    }

    /// The current step ends (CR 500.2): mana empties, combat clears, and the
    /// next step or turn begins.
    #[allow(clippy::too_many_lines)] // one line per turn record
    fn end_step(&mut self) {
        // CR 702.189a: firebending's mana lasts until end of combat.
        let combat = matches!(
            self.step,
            Step::BeginningOfCombat
                | Step::DeclareAttackers
                | Step::DeclareBlockers
                | Step::FirstStrikeDamage
                | Step::CombatDamage
        );
        if self.step == Step::Upkeep {
            self.end_upkeep_effects();
        }
        let cleanup = self.step == Step::Cleanup;
        self.empty_pools(combat, cleanup);
        if !self.uncounterable_spells.is_empty() {
            self.uncounterable_spells.clear();
        }
        if self.step == Step::EndOfCombat {
            // "assigns no combat damage this combat" ends.
            if !self.no_combat_damage.is_empty() {
                self.no_combat_damage.retain(|(_, combat)| !combat);
            }
            if self.combat.take().is_some() {
                // Filters on attacking and blocking creatures see the change.
                self.combat_bump();
            }
            if self.combat_durations > 0 {
                self.end_combat_effects();
            }
        }
        if self.step == Step::Cleanup && self.cleanup_repeat {
            self.cleanup_repeat = false;
            self.flow = Flow::BeginStep;
            return;
        }
        // CR 500.10: an additional step comes directly after the step it
        // was added after.
        let added = if self.extra_steps.is_empty() {
            None
        } else {
            Some(self.extra_steps.remove(0))
        };
        if let Some(mut next) = added.or_else(|| self.next_step()) {
            // An additional phase (CR 500.8), taken off the queue as it
            // begins.
            let mut queued =
                added.is_none() && self.phase_ends() && self.extra_phases.first() == Some(&next);
            if added.is_none() {
                self.take_extra_phase(next);
            }
            // CR 500.11: a skipped step or phase doesn't happen; the game
            // proceeds to the one after it.
            let ap = self.active_player.index();
            // "Players skip their upkeep steps.", "Skip your draw step."
            // (static abilities; the turn's own beginning phase only).
            if added.is_none() && self.player_static_sources > 0 && !self.upkeep_phase {
                if next == Step::Upkeep
                    && self.step == Step::Untap
                    && self.step_skipped(self.active_player, Step::Upkeep)
                {
                    next = Step::Draw;
                }
                if next == Step::Draw && self.step_skipped(self.active_player, Step::Draw) {
                    next = Step::PrecombatMain;
                }
            }
            // An additional beginning phase of only an upkeep step (Obeka,
            // Splitter of Seconds) is skipped whole with its upkeep ("Players
            // skip their upkeep steps.", CR 500.11); the turn goes on with
            // the phase after it.
            while added.is_none()
                && self.upkeep_phase
                && next == Step::Upkeep
                && self.step_skipped(self.active_player, Step::Upkeep)
            {
                let Some(after) = self.extra_phases.first().copied().or(self.resume_step) else {
                    break;
                };
                self.begin_phase(after);
                next = after;
            }
            // CR 103.8a: the starting player skips the draw step of their
            // first turn; nothing triggers at its beginning. That is the
            // draw step the turn has by itself: one an effect adds, as a
            // step or in an additional beginning phase (CR 500.8, 500.9),
            // happens.
            if added.is_none()
                && self.resume_step.is_none()
                && next == Step::Draw
                && self.turn_number == 1
                && self.active_player == self.starting_player
            {
                next = Step::PrecombatMain;
            }
            if added.is_none() && next == Step::Draw && self.players[ap].skip_draw > 0 {
                self.players[ap].skip_draw -= 1;
                next = Step::PrecombatMain;
            } else if added.is_none()
                && next == Step::BeginningOfCombat
                && (self.players[ap].skip_combat > 0 || self.players[ap].skip_combat_this_turn > 0)
            {
                let p = &mut self.players[ap];
                if p.skip_combat_this_turn > 0 {
                    p.skip_combat_this_turn -= 1;
                } else {
                    p.skip_combat -= 1;
                }
                next = self.after_skipped_combat(&mut queued);
            }
            // "The player skips each instance of the chosen step or phase
            // this turn." (Fatespinner, CR 500.11).
            let fate = self.players[ap].fate_skip;
            if fate != 0 {
                use crate::state::{FATE_SKIP_COMBAT, FATE_SKIP_DRAW, FATE_SKIP_MAIN};
                loop {
                    next = match next {
                        Step::Draw if fate & FATE_SKIP_DRAW != 0 => Step::PrecombatMain,
                        Step::PrecombatMain if fate & FATE_SKIP_MAIN != 0 => {
                            Step::BeginningOfCombat
                        }
                        Step::BeginningOfCombat if fate & FATE_SKIP_COMBAT != 0 => {
                            self.after_skipped_combat(&mut queued)
                        }
                        Step::PostcombatMain if fate & FATE_SKIP_MAIN != 0 => Step::End,
                        _ => break,
                    };
                }
            }
            if self.step == Step::Upkeep && !self.fought_since_upkeep.is_empty() {
                let p = self.active_player;
                self.fought_since_upkeep.retain(|(q, _)| *q != p);
            }
            self.step = next;
            // "Unblocked attacking Ninjas you control have lifelink"
            // (Throatseeker): an attacker is blocked or unblocked only from
            // the declare blockers step on (CR 509.1h), and the filter reads
            // the step.
            if next == Step::DeclareBlockers && self.combat.is_some() {
                self.combat_bump();
            }
            // "Until your next end step": the permission ends as it begins.
            if next == Step::End
                && let Some(e) = &mut self.exile_casts
                && !e.playable.is_empty()
            {
                let active = self.active_player;
                e.playable.retain(|pe| {
                    pe.until != crate::card::PlayUntil::YourNextEndStep || pe.player != active
                });
            }
            // A static ability conditioned on a part of the turn (CR
            // 611.3a) changes with the step.
            if self.turn_static_sources > 0
                && self
                    .battlefield
                    .iter()
                    .any(|id| self.pool.get(self.objects[*id].def).step_static)
            {
                self.cbump();
            }
        } else {
            // A delayed trigger about an object that has left keeps its
            // last known information ("at the beginning of the next end
            // step, create a token that's a copy of that artifact"), and
            // so does its source, for the trail to the card it became
            // ("exile Obzedat. ... return it to the battlefield ... at the
            // beginning of your next upkeep", CR 400.7).
            self.unattached_from.clear();
            if self.delayed_triggers.is_empty() {
                self.lki.clear();
            } else {
                let keep: Vec<ObjId> = self
                    .delayed_triggers
                    .iter()
                    .flat_map(|d| [d.ability.trigger_obj, Some(d.ability.source)])
                    .flatten()
                    .filter(|id| !self.objects.contains_key(*id))
                    .collect();
                self.lki.retain(|id, _| keep.contains(id));
            }
            // Costs of spells and abilities that never resolved.
            self.paid_costs.clear();
            self.craft_exiled.clear();
            self.exile_cast_costs.clear();
            self.granters.clear();
            self.stack_batches.clear();
            self.stack_revealed.clear();
            if !self.spent_mana.is_empty() {
                let objects = &self.objects;
                self.spent_mana
                    .retain(|(id, _)| objects.get(*id).is_some_and(|o| o.zone == Zone::Stack));
            }
            if !self.cast_by_other.is_empty() {
                let objects = &self.objects;
                self.cast_by_other.retain(|(id, _)| {
                    objects.get(*id).is_some_and(|o| {
                        matches!(o.zone, Zone::Stack | Zone::Battlefield | Zone::PhasedOut)
                    })
                });
            }
            if !self.convoked.is_empty() {
                let objects = &self.objects;
                self.convoked
                    .retain(|(id, _)| objects.get(*id).is_some_and(|o| o.zone == Zone::Stack));
            }
            self.loyalty_activated.clear();
            self.walkers_activated.clear();
            self.activated_once.clear();
            self.borrowed_uses.retain(|u| u.ever);
            self.grave_types_used.clear();
            self.limited_this_turn.clear();
            self.done_this_turn.clear();
            self.limited_granted_this_turn.clear();
            self.resolved_this_turn.clear();
            self.modes_chosen.retain(|e| !e.3);
            self.record_attacked_last_turn();
            self.blockers_this_turn.clear();
            self.blocks_this_turn.clear();
            self.targeted_by_controller.clear();
            self.targeted_this_turn.clear();
            if !self.cast_held.is_empty() {
                let objects = &self.objects;
                self.cast_held.retain(|(id, _)| objects.contains_key(*id));
            }
            if self.delayed_triggers.is_empty() {
                self.delayed_after_move.clear();
            }
            self.dealt_damage_this_turn.clear();
            self.damaged_players_this_turn.clear();
            self.combat_damaged_players_this_turn.clear();
            self.pirate_hits_this_turn.clear();
            self.combat_hits_this_turn.clear();
            self.creature_damaged_players_this_turn.clear();
            self.counters_put_this_turn.clear();
            self.lore_put_this_turn.clear();
            self.object_events.clear();
            self.entered_this_turn.clear();
            self.entered_as.clear();
            self.damaged_by_this_turn.clear();
            self.damage_dealt_to_this_turn.clear();
            self.damaged_by_player_this_turn.clear();
            self.combat_damaged_creature_this_turn.clear();
            self.noncombat_damaged_this_turn.clear();
            self.combat_choosers.clear();
            self.damage_to_players_this_turn.clear();
            self.damage_by_source_this_turn.clear();
            self.crewed.clear();
            self.drawn_this_turn.clear();
            self.control_changes.clear();
            self.turn_started_at = self.next_timestamp;
            self.record_turn_start_hands();
            self.turn_number += 1;
            self.attacked_this_turn.clear();
            self.attack_bans.clear();
            self.resolutions_this_turn = 0;
            // "During turns other than yours, this Vehicle is an artifact
            // creature" (Midnight Mangler): a new turn can stop a
            // permanent being a creature, and an Aura on it is then
            // illegally attached (CR 704.5m). Only a static ability or a
            // stored effect can change with the turn (`layers::pass`
            // derives the printed values without either), so a board
            // without one needs no check.
            if self.turn_may_change_characteristics() {
                self.sba_touch();
            }
            self.extra_phases.clear();
            self.extra_steps.clear();
            self.upkeep_phase = false;
            self.resume_step = None;
            self.combats_this_turn = 0;
            self.end_steps_this_turn = 0;
            self.upkeeps_this_turn = 0;
            self.mains_this_turn = 0;
            self.late_combats.clear();
            self.late_combats_queued.clear();
            for p in &mut self.players {
                p.skip_combat_this_turn = 0;
                p.fate_skip = 0;
                p.keep_red_turn = false;
            }
            let cast = self.turn_log.tally[crate::card::TurnEvent::Cast as usize];
            self.spells_last_turn = cast.map(|n| u8::try_from(n).unwrap_or(u8::MAX));
            self.noncombat_last_turn = self.turn_log.tally
                [crate::card::TurnEvent::NoncombatDamaged as usize]
                .iter()
                .enumerate()
                .filter(|(_, n)| **n > 0)
                .fold(0, |a, (i, _)| a | (1 << i));
            self.lost_life_last_turn = self.turn_log.tally
                [crate::card::TurnEvent::LifeLost as usize]
                .iter()
                .enumerate()
                .filter(|(_, n)| **n > 0)
                .fold(0, |a, (i, _)| a | (1 << i));
            self.creatures_entered_last = std::mem::take(&mut self.creatures_entered);
            self.mains_begun = 0;
            self.creature_entered_last_turn = self.turn_log.tally
                [crate::card::TurnEvent::CreatureEntered as usize]
                .iter()
                .enumerate()
                .filter(|(_, n)| **n > 0)
                .fold(0, |a, (i, _)| a | (1 << i));
            self.spell_gains.clear();
            self.spell_counters.clear();
            self.spell_bloodthirst.clear();
            self.mana_spent_this_turn = [0; 4];
            self.mana_spent_before_cast = [0; 4];
            self.prowl_damage.clear();
            if !self.enter_notes.is_empty() {
                let objects = &self.objects;
                self.enter_notes.retain(|(o, _)| {
                    objects
                        .get(*o)
                        .is_some_and(|o| o.zone == crate::state::Zone::Battlefield)
                });
            }
            self.block_demands.clear();
            self.block_bans.clear();
            self.block_group_bans.clear();
            self.player_block_bans.clear();
            self.no_combat_damage.clear();
            self.died_this_turn.clear();
            self.sacrificed_this_turn.clear();
            self.mayhem_discarded.clear();
            self.discarded_this_turn.clear();
            self.cast_this_turn.clear();
            self.cast_as.clear();
            self.turn_log = crate::state::TurnLog::default();
            // "As long as you've drawn two or more cards this turn" and
            // the other this-turn statics start over (CR 611.3a):
            // once every record of the turn is cleared, and nothing above may
            // ask for characteristics, which would read it half cleared.
            if self.turn_static_sources > 0 {
                self.cbump();
            }
            if let Some(e) = &mut self.exile_casts {
                e.foretold_this_turn.clear();
                e.miracle_granted.clear();
                if !e.playable.is_empty() {
                    // Those that end with this turn ended in its cleanup
                    // step (`end_turn_permissions`); the rest count it.
                    let (objects, active) = (&self.objects, self.active_player);
                    e.playable.retain_mut(|pe| {
                        if !objects
                            .get(pe.card)
                            .is_some_and(|o| matches!(o.zone, Zone::Exile | Zone::Graveyard))
                        {
                            return false;
                        }
                        match pe.until {
                            crate::card::PlayUntil::ThisTurn => false,
                            crate::card::PlayUntil::EndOfYourNextTurn
                            | crate::card::PlayUntil::DuringYourNextTurn => {
                                if pe.player == active {
                                    pe.own_ends = pe.own_ends.saturating_sub(1);
                                }
                                pe.own_ends > 0
                            }
                            // CR 702.185a: a warped card, castable from
                            // the next turn on.
                            crate::card::PlayUntil::Forever => {
                                if pe.own_ends == crate::state::WARP_LATER {
                                    pe.own_ends = 0;
                                }
                                true
                            }
                            crate::card::PlayUntil::YourNextEndStep
                            | crate::card::PlayUntil::UntilYourNextTurn
                            | crate::card::PlayUntil::UntilAnotherExiled => true,
                            // Ends when its source leaves or changes
                            // control (CR 400.7).
                            crate::card::PlayUntil::WhileYouControlSource => {
                                objects.get(pe.source).is_some_and(|s| {
                                    s.zone == Zone::Battlefield && s.controller == pe.player
                                })
                            }
                            crate::card::PlayUntil::WhileSourceRemains => objects
                                .get(pe.source)
                                .is_some_and(|s| s.zone == Zone::Battlefield),
                            // No lore counter goes on a Saga gone from the
                            // battlefield (CR 400.7).
                            crate::card::PlayUntil::LoreCounterTurns => objects
                                .get(pe.source)
                                .is_some_and(|s| s.zone == Zone::Battlefield),
                        }
                    });
                }
            }
            self.eot_grants = self.lasting_grants;
            self.desig.last_active = Some(self.active_player);
            self.desig.sped = 0;
            self.desig.ventured = 0;
            // CR 500.7: an extra turn comes directly after this one, the
            // most recently created first.
            // The turn order then goes on from the player whose regular
            // turn this would have been.
            // CR 500.11: a skipped turn doesn't happen; the turn after it
            // is chosen as if it had (each skip is used up once).
            // "After that turn, that player takes an extra turn." (Emrakul,
            // the Promised End): created as the turn it follows ends, so
            // it comes next (CR 500.7).
            if !self.extra_after_next.is_empty() {
                // The turn that is ending (`turn_number` already counts
                // the next one).
                let turn = self.turn_number.saturating_sub(1);
                let mut i = 0;
                while i < self.extra_after_next.len() {
                    if self.extra_after_next[i].1 == Some(turn) {
                        let (p, _) = self.extra_after_next.remove(i);
                        if self.player(p).lost.is_none() {
                            self.extra_turns.push(p);
                        }
                    } else {
                        i += 1;
                    }
                }
            }
            let mut current = self.active_player;
            self.active_player = loop {
                let next = match self.next_extra_turn() {
                    Some(p) => {
                        if self.resume_player.is_none() {
                            self.resume_player = Some(self.next_player_in_game(current));
                        }
                        p
                    }
                    None => match self.resume_player.take() {
                        Some(p) if self.player(p).lost.is_none() => p,
                        Some(p) => self.next_player_in_game(p),
                        None => self.next_player_in_game(current),
                    },
                };
                if self.players[next.index()].skip_turns > 0 {
                    // CR 500.11: a skipped extra turn's "that turn's end
                    // step" never comes.
                    if self.extra_turn_now {
                        let now = self.turn_number;
                        let pool = &self.pool;
                        for dt in &mut self.delayed_triggers {
                            if dt.turn == now
                                && matches!(
                                    pool.ability(dt.ability.ability),
                                    crate::card::AbilityDef::Triggered(t)
                                        if matches!(t.trigger, crate::card::TriggerSpec::ThatExtraTurnStep(_))
                                )
                            {
                                dt.turn = 0;
                            }
                        }
                    }
                    self.players[next.index()].skip_turns -= 1;
                    current = next;
                    continue;
                }
                // "skips all combat phases of their next turn" (False
                // Peace, CR 500.11): that turn is this one.
                let p = &mut self.players[next.index()];
                if p.skip_combats_turns > 0 {
                    p.skip_combats_turns -= 1;
                    p.fate_skip |= crate::state::FATE_SKIP_COMBAT;
                }
                break next;
            };
            self.player_mut(self.active_player).turns_begun += 1;
            // CR 611.2b: "until your next turn" ends as that turn begins.
            let ends = Duration::UntilYourNextTurn(self.active_player);
            if !self.player_rules.is_empty() {
                let p = self.active_player;
                self.player_rules.retain(|r| {
                    r.player != p
                        || r.kind != crate::card::PlayerRuleKind::LifeCantChangeUntilYourTurn
                });
            }
            if !self.turn_spell_changes.is_empty() {
                let p = self.active_player;
                self.turn_spell_changes
                    .retain(|tc| tc.until_turn_of != Some(p));
            }
            if let Some(e) = &mut self.exile_casts
                && !e.playable.is_empty()
            {
                let me = u8::try_from(self.active_player.index()).unwrap_or(0);
                e.playable.retain(|pe| {
                    pe.until != crate::card::PlayUntil::UntilYourNextTurn || pe.own_ends != me
                });
            }
            let effects_ended = self.effects.iter().any(|e| e.duration == ends);
            if effects_ended {
                self.effects.retain(|e| e.duration != ends);
            }
            if self.replacements.iter().any(|e| e.duration == ends) {
                self.replacements.retain(|e| e.duration != ends);
            }
            if self.rules.iter().any(|e| e.duration == ends) {
                self.rules.retain(|e| e.duration != ends);
            }
            if !self.name_rules.is_empty() {
                let p = self.active_player;
                self.name_rules.retain(|r| r.until != p);
            }
            if !self.hand_only_casts.is_empty() {
                let p = self.active_player;
                self.hand_only_casts.retain(|q| *q != p);
            }
            if !self.attack_you_bans.is_empty() {
                let p = self.active_player;
                self.attack_you_bans.retain(|q| *q != p);
            }
            if !self.attack_bans_until.is_empty() {
                let p = self.active_player;
                self.attack_bans_until.retain(|(_, q)| *q != p);
            }
            if !self.attack_you_taxes.is_empty() {
                let p = self.active_player;
                self.attack_you_taxes.retain(|(q, _)| *q != p);
            }
            if !self.cast_bans.is_empty() {
                self.cast_bans.retain(|b| b.duration != ends);
            }
            // CR 723.1: a player-controlling effect lasts until the next
            // turn begins, and one waiting applies to the next turn its
            // player takes.
            if !self.player_control.is_empty() {
                let (p, turn) = (self.active_player, self.turn_number);
                self.player_control
                    .retain(|c| c.turn.is_none_or(|t| t == turn));
                for c in &mut self.player_control {
                    if c.controlled == p && c.turn.is_none() && !c.combat_only {
                        c.turn = Some(turn);
                    }
                }
            }
            // "After that turn": the turn that player takes next.
            if !self.extra_after_next.is_empty() {
                let (p, turn) = (self.active_player, self.turn_number);
                for (q, t) in &mut self.extra_after_next {
                    if *q == p && t.is_none() {
                        *t = Some(turn);
                    }
                }
            }
            if !self.delayed_triggers.is_empty() {
                let p = self.active_player;
                self.delayed_triggers.retain(|d| {
                    !(d.until == crate::state::DelayedUntil::YourNextTurn && d.controller == p)
                });
            }
            if !self.player_grants.is_empty() {
                self.player_grants.retain(|g| g.duration != ends);
            }
            if !self.goads.is_empty() {
                let p = self.active_player;
                self.goads.retain(|(_, by)| *by != p);
            }
            // Attack requirements (CR 508.1d): "this turn" ones end, a
            // "next turn" one begins in the turn of the player whose
            // creatures it binds (of whoever controls the creature then)
            // and ends after it, "until your next turn" ones end.
            if !self.attack_demands.is_empty() {
                use crate::card::DemandSpan;
                let (p, turn) = (self.active_player, self.turn_number);
                let objects = &self.objects;
                self.attack_demands.retain_mut(|d| match d.span {
                    DemandSpan::ThisTurn | DemandSpan::ThisCombat => false,
                    DemandSpan::UntilYourNextTurn => d.by != p,
                    // Ends with the first turn of its controller after the
                    // one it was made in: as the next turn begins.
                    DemandSpan::UntilEndOfYourNextTurn => {
                        if d.started.is_some_and(|t| t < turn) {
                            return false;
                        }
                        if d.by == p && turn > d.created {
                            d.started = Some(turn);
                        }
                        true
                    }
                    // Its combat came in an earlier turn.
                    DemandSpan::NextCombat => {
                        d.started.is_none()
                            && d.creature.is_none_or(|c| {
                                objects.get(c).is_some_and(|o| o.zone == Zone::Battlefield)
                            })
                    }
                    DemandSpan::NextTurn => {
                        if d.started.is_some() {
                            return false;
                        }
                        let theirs = match d.creature {
                            Some(c) => objects
                                .get(c)
                                .is_some_and(|o| o.zone == Zone::Battlefield && o.controller == p),
                            None => d.player == p,
                        };
                        if theirs && turn > d.created {
                            d.started = Some(turn);
                        }
                        // A creature gone from the battlefield is a new
                        // object if it returns (CR 400.7).
                        d.creature.is_none_or(|c| {
                            objects.get(c).is_some_and(|o| o.zone == Zone::Battlefield)
                        })
                    }
                });
            }
            if !self.temp_copies.is_empty() {
                self.end_temp_copies(Some(self.active_player));
            }
            // "During your turn" static abilities (CR 611.3a) change with
            // it, a toughness among them (CR 704.3). Whose turn it is is
            // off the board; the effects that ended were on it.
            if effects_ended {
                self.cbump();
            } else {
                self.off_board_bump();
                self.sba_touch();
            }
            // After the bump: it asks which permanents are lands now.
            self.count_untapped_lands();
            self.step = Step::Untap;
            self.emit(Event::TurnBegin {
                turn: self.turn_number,
                player: self.active_player,
            });
        }
        self.flow = Flow::BeginStep;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::test_pool;
    use crate::state::LossReason;

    fn deck(pool: &CardPool, spec: &[(&str, usize)]) -> Vec<CardRef> {
        spec.iter()
            .flat_map(|(name, n)| std::iter::repeat_n(pool.lookup(name).expect(name), *n))
            .collect()
    }

    fn config(pool: &CardPool, seed: u64) -> GameConfig {
        GameConfig {
            decks: vec![
                deck(
                    pool,
                    &[
                        ("Mountain", 12),
                        ("Raging Goblin", 8),
                        ("Lightning Bolt", 8),
                    ],
                ),
                deck(
                    pool,
                    &[("Forest", 12), ("Grizzly Bears", 8), ("Giant Growth", 8)],
                ),
            ],
            starting_life: 20,
            seed,
            logging: true,
            sideboards: Vec::new(),
            starting_player: None,
        }
    }

    /// Always pick the first option: keep, pass, no attacks. Games end by
    /// decking.
    #[test]
    fn passing_game_ends_by_decking() {
        let pool = Arc::new(test_pool());
        let mut engine = Engine::new(pool.clone(), &config(&pool, 1));
        let mut steps = 0;
        while !engine.is_over() {
            engine.step(0).unwrap();
            steps += 1;
            assert!(steps < 100_000, "game did not end");
        }
        let state = engine.state();
        let loser = state
            .players
            .iter()
            .position(|p| p.lost == Some(LossReason::DrewFromEmptyLibrary))
            .expect("someone decked");
        assert_eq!(
            state.result,
            Some(GameResult::Win {
                winner: state.opponent(PlayerId(u8::try_from(loser).unwrap()))
            })
        );
        // 28-card decks, 7 drawn: the first player to run out draws on their
        // 22nd draw step.
        assert!(state.turn_number >= 40, "turn {}", state.turn_number);
    }

    /// CR 103.8a skips the draw step of the starting player's first turn:
    /// the turn's own, not one an effect adds, as a step (CR 500.9) or in an
    /// additional beginning phase (CR 500.8).
    #[test]
    fn an_additional_draw_step_on_the_first_turn_draws() {
        let pool = Arc::new(test_pool());
        for phase in [false, true] {
            let mut e = Engine::new(pool.clone(), &config(&pool, 5));
            while e.state().step != Step::PrecombatMain {
                e.step(0).unwrap();
            }
            let p = e.state().active_player;
            assert_eq!(e.state().turn_number, 1);
            let library = |e: &Engine| e.state().players[p.index()].library.len();
            let before = library(&e);
            assert_eq!(before, 21, "no draw in the turn's own draw step");
            if phase {
                e.state.extra_phases.push(Step::Untap);
            } else {
                e.state.extra_steps.push(Step::Draw);
            }
            while e.state().turn_number == 1 {
                e.step(0).unwrap();
            }
            assert_eq!(library(&e), before - 1, "phase: {phase}");
        }
    }

    #[test]
    fn same_seed_and_actions_replay_identically() {
        let pool = Arc::new(test_pool());
        let cfg = config(&pool, 7);
        let mut a = Engine::new(pool.clone(), &cfg);
        // Alternate between the last and first options to exercise casting
        // and attacking without an RNG.
        let mut i = 0u32;
        while !a.is_over() && i < 4000 {
            let n = u32::try_from(a.current().decision().unwrap().options.len()).unwrap();
            let choice = if i.is_multiple_of(3) { n - 1 } else { i % n };
            a.step(choice).unwrap();
            i += 1;
        }
        let record = crate::record::GameRecord::from_engine(&a, &pool, &cfg);
        let b = record.replay(pool.clone(), true).unwrap();
        assert_eq!(a.state().version, b.state().version);
        assert_eq!(a.state().turn_number, b.state().turn_number);
        assert_eq!(a.state().log.len(), b.state().log.len());
        for (p, q) in a.state().players.iter().zip(&b.state().players) {
            assert_eq!(p.life, q.life);
            assert_eq!(p.hand.len(), q.hand.len());
            assert_eq!(p.library.len(), q.library.len());
        }
    }

    #[test]
    fn objects_are_conserved() {
        let pool = Arc::new(test_pool());
        let cfg = config(&pool, 3);
        let mut e = Engine::new(pool.clone(), &cfg);
        let total = cfg.decks.iter().map(Vec::len).sum::<usize>();
        let mut i = 0u32;
        while !e.is_over() && i < 3000 {
            let s = e.state();
            let in_zones: usize = s
                .players
                .iter()
                .map(|p| p.library.len() + p.hand.len() + p.graveyard.len() + p.exile.len())
                .sum::<usize>()
                + s.battlefield.len()
                + s.stack.len();
            let abilities = s
                .stack
                .iter()
                .filter(|id| s.objects[**id].kind == ObjKind::Ability)
                .count();
            assert_eq!(
                in_zones - abilities,
                total,
                "zone lists lost or duplicated objects"
            );
            assert_eq!(
                s.objects.len() - abilities,
                total,
                "arena out of sync with zones"
            );
            let n = u32::try_from(e.current().decision().unwrap().options.len()).unwrap();
            e.step((i * 7) % n).unwrap();
            i += 1;
        }
    }

    #[test]
    fn bad_choice_is_rejected() {
        let pool = Arc::new(test_pool());
        let mut e = Engine::new(pool.clone(), &config(&pool, 1));
        let n = e.current().decision().unwrap().options.len();
        assert!(matches!(
            e.step(u32::try_from(n).unwrap()),
            Err(EngineError::BadChoice { .. })
        ));
    }

    #[test]
    fn divisions_give_each_target_at_least_one() {
        // CR 601.2d.
        assert_eq!(casting::divisions(3, 2), vec![vec![1, 2], vec![2, 1]]);
        assert_eq!(casting::divisions(3, 3), vec![vec![1, 1, 1]]);
        assert_eq!(casting::divisions(2, 3), Vec::<Vec<u32>>::new());
        assert_eq!(casting::divisions(5, 2).len(), 4);
        // Past the option cap: one heavy target each, and the even split.
        let many = casting::divisions(30, 6);
        assert_eq!(many.len(), 7);
        assert!(
            many.iter()
                .all(|d| d.iter().sum::<u32>() == 30 && d.iter().all(|n| *n >= 1))
        );
        assert!(many.contains(&vec![5; 6]));
    }
}
