//! Game records: a game is fully determined by its configuration, decks,
//! seed, and action history (design §4.8).
//!
//! The action history is a list of option indices, so it means the same
//! game only to an engine and card pool that list the same options in the
//! same order. A record therefore carries what a later build needs to
//! tell: a format version, the engine version, a fingerprint of the cards
//! in its decks ([`card_fingerprint`]), and optionally a [`Trace`] of what
//! was offered at each decision. [`GameRecord::compatibility`] compares
//! the first three with the running build; [`GameRecord::replay_verified`]
//! replays against the trace and says where the game first differs.

use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::card::{CardPool, CardRef};
use crate::decision::{ChoiceId, Decision, StepResult};
use crate::engine::{Engine, EngineError, GameConfig};
use crate::ids::PlayerId;
use crate::state::{GameResult, GameState};

/// The record format this build writes. A record without the field
/// (`format` 0) predates versioning: it loads, and is reported as
/// unversioned.
///
/// 1: `format`, `cards` and the optional `trace`.
/// 2: the optional `starting_player`, without which a game whose starting
/// player was chosen would replay from the seed's coin flip.
pub const RECORD_FORMAT: u32 = 2;

/// A state hash is kept in a [`Trace`] every this many decisions.
pub const STATE_HASH_EVERY: u32 = 50;

/// How many events before a divergence its report shows.
const RECENT_EVENTS: usize = 8;

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's signature
fn is_zero_u32(x: &u32) -> bool {
    *x == 0
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's signature
fn is_zero_u8(x: &u8) -> bool {
    *x == 0
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GameRecord {
    /// [`RECORD_FORMAT`] as the record was written; 0 in a record from
    /// before the field.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub format: u32,
    pub engine_version: String,
    /// [`card_fingerprint`] of the decks and sideboards as the pool that
    /// played the game defined them; empty in a record from before the
    /// field.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cards: String,
    pub seed: u64,
    pub starting_life: i32,
    /// Decks as card names, one list per player.
    pub decks: Vec<Vec<String>>,
    /// Sideboards as card names, one list per player (`GameConfig::sideboards`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sideboards: Vec<Vec<String>>,
    /// The players who paid their costs by hand, a bit for each
    /// (`Engine::set_pay_by_hand`): they were asked how.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub by_hand: u8,
    /// `GameConfig::starting_player`; absent if the seed settled it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starting_player: Option<PlayerId>,
    pub actions: Vec<ChoiceId>,
    pub result: Option<GameResult>,
    pub turns: u32,
    /// Free-form labels: agent names, tags.
    #[serde(default)]
    pub meta: Vec<(String, String)>,
    /// What a model said and spent at each decision it made (the
    /// benchmark harness, design §9.5).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<DecisionNote>,
    /// What was offered at each decision, and state hashes along the way
    /// ([`GameRecord::add_trace`]). Without it a replay can only check the
    /// final result and turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace: Option<Trace>,
}

/// FNV-1a, 64 bits: the same on every platform and toolchain, which
/// `std`'s hasher does not promise.
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= u64::from(*b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    /// A string and a terminator, so that ("ab", "c") and ("a", "bc")
    /// differ.
    fn text(&mut self, s: &str) {
        self.bytes(s.as_bytes());
        self.bytes(&[0xff]);
    }

    fn num(&mut self, n: i64) {
        self.bytes(&n.to_le_bytes());
    }

    fn hex64(&self) -> String {
        format!("{:016x}", self.0)
    }

    /// Folded to 32 bits: enough to tell one decision's options from
    /// another's, at half the size in a record with thousands of them.
    fn hex32(&self) -> String {
        format!("{:08x}", (self.0 ^ (self.0 >> 32)) & 0xffff_ffff)
    }
}

/// A fingerprint of the given cards as `pool` defines them: each distinct
/// card's name, cost, type line, power and toughness, and rules text, for
/// every face (`view::card_text`), in name order. It changes when one of
/// these cards is reworded, and not when other cards are added or changed.
/// It does not see a change in how the engine carries the same text out:
/// the trace catches that.
pub fn card_fingerprint(pool: &CardPool, cards: impl IntoIterator<Item = CardRef>) -> String {
    let mut refs: Vec<CardRef> = cards.into_iter().collect();
    refs.sort_unstable_by_key(|r| r.0);
    refs.dedup();
    let mut texts: Vec<String> = refs
        .into_iter()
        .map(|r| crate::view::card_text(pool, r))
        .collect();
    texts.sort_unstable();
    let mut h = Fnv::new();
    for t in &texts {
        h.text(t);
    }
    h.hex64()
}

/// The variant's name alone: `ChooseTarget { spell: .., index: 0 }` names
/// objects by ids that mean nothing outside the game.
fn kind_name(d: &Decision) -> String {
    let full = format!("{:?}", d.kind);
    let end = full
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(full.len());
    full[..end].to_string()
}

/// A hash of what both players see: turn, step, life, zones by card name,
/// permanents with their status. By name and not by object id, so that it
/// compares across builds that number objects differently. Library order
/// is not in it.
pub fn state_hash(state: &GameState) -> String {
    use crate::view::ObjectView;
    fn objects(h: &mut Fnv, list: &[ObjectView]) {
        h.num(i64::try_from(list.len()).unwrap_or(i64::MAX));
        for o in list {
            h.text(&o.name);
            h.num(i64::from(o.controller.0));
            h.num(i64::from(o.tapped));
            h.num(i64::from(o.damage));
            h.num(i64::from(o.power));
            h.num(i64::from(o.toughness));
        }
    }
    let mut h = Fnv::new();
    for i in 0..state.num_players() {
        let viewer = PlayerId(u8::try_from(i).unwrap_or(0));
        let view = state.observe(viewer);
        if i == 0 {
            h.num(i64::from(view.turn));
            h.num(i64::from(view.active_player.0));
            h.text(&format!("{:?}", view.step));
            h.num(i64::from(view.priority.0));
            objects(&mut h, &view.battlefield);
            objects(&mut h, &view.stack);
        }
        // Each player's own view shows their hand.
        let Some(p) = view.players.get(i) else {
            continue;
        };
        h.num(i64::from(p.life));
        h.num(i64::try_from(p.library_count).unwrap_or(i64::MAX));
        h.num(i64::from(p.lost));
        h.text(&format!("{:?}", p.mana_pool));
        objects(&mut h, p.hand.as_deref().unwrap_or(&[]));
        objects(&mut h, &p.graveyard);
        objects(&mut h, &p.exile);
    }
    h.hex64()
}

/// What one decision looked like, small enough to keep for every decision
/// of a game. In JSON an array: `[player, kind, options, hash, chosen]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    from = "(u8, String, u32, String, String)",
    into = "(u8, String, u32, String, String)"
)]
pub struct DecisionMark {
    /// The player asked, from 0.
    pub player: u8,
    /// The `DecisionKind` variant's name.
    pub kind: String,
    /// How many options were listed.
    pub options: u32,
    /// A hash of every option's text, in order.
    pub hash: String,
    /// A hash of the text of the option taken; empty if the index was out
    /// of range.
    pub chosen: String,
}

impl From<(u8, String, u32, String, String)> for DecisionMark {
    fn from((player, kind, options, hash, chosen): (u8, String, u32, String, String)) -> Self {
        DecisionMark {
            player,
            kind,
            options,
            hash,
            chosen,
        }
    }
}

impl From<DecisionMark> for (u8, String, u32, String, String) {
    fn from(m: DecisionMark) -> Self {
        (m.player, m.kind, m.options, m.hash, m.chosen)
    }
}

impl DecisionMark {
    /// The mark of `d`, answered with option `choice`, with its options'
    /// texts.
    fn of(d: &Decision, choice: ChoiceId, state: &GameState) -> (DecisionMark, Vec<String>) {
        let texts = d.describe_options(state);
        let mut h = Fnv::new();
        for t in &texts {
            h.text(t);
        }
        let chosen = texts.get(choice as usize).map_or_else(String::new, |t| {
            let mut c = Fnv::new();
            c.text(t);
            c.hex32()
        });
        let mark = DecisionMark {
            player: d.player.0,
            kind: kind_name(d),
            options: u32::try_from(texts.len()).unwrap_or(u32::MAX),
            hash: h.hex32(),
            chosen,
        };
        (mark, texts)
    }
}

impl fmt::Display for DecisionMark {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "P{}, {}, {} options [{}]",
            self.player + 1,
            self.kind,
            self.options,
            self.hash
        )
    }
}

/// What a game offered at every decision, for a later replay to compare
/// with ([`GameRecord::replay_verified`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trace {
    /// One for each of the record's actions.
    pub decisions: Vec<DecisionMark>,
    /// `states[k]` is the [`state_hash`] at decision `(k + 1) *
    /// state_every`, before it is answered.
    pub state_every: u32,
    pub states: Vec<String>,
    /// The [`state_hash`] after the last action.
    pub end_state: String,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's signature
fn is_zero(x: &f64) -> bool {
    *x == 0.0
}

/// One model decision, kept with the record.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct DecisionNote {
    /// Index into `actions`.
    pub action: usize,
    pub player: u8,
    /// The model's reasoning text, as it replied.
    pub reasoning: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub latency_ms: u64,
    /// What the requests cost in USD, where the API reported it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cost: f64,
    /// Replies that named no legal option before this one was accepted.
    pub invalid: u32,
    /// No legal reply came; the fallback agent chose.
    pub fallback: bool,
}

impl GameRecord {
    pub fn from_engine(engine: &Engine, pool: &CardPool, config: &GameConfig) -> GameRecord {
        let names = |lists: &[Vec<crate::card::CardRef>]| -> Vec<Vec<String>> {
            lists
                .iter()
                .map(|d| d.iter().map(|r| pool.get(*r).name.clone()).collect())
                .collect()
        };
        GameRecord {
            format: RECORD_FORMAT,
            cards: card_fingerprint(
                pool,
                config
                    .decks
                    .iter()
                    .chain(&config.sideboards)
                    .flatten()
                    .copied(),
            ),
            engine_version: crate::ENGINE_VERSION.to_string(),
            seed: config.seed,
            starting_life: config.starting_life,
            decks: names(&config.decks),
            sideboards: names(&config.sideboards),
            by_hand: engine.state().pay_asks,
            starting_player: config.starting_player,
            actions: engine.history().to_vec(),
            result: engine.state().result,
            turns: engine.state().turn_number,
            meta: Vec::new(),
            notes: Vec::new(),
            trace: None,
        }
    }

    pub fn config(&self, pool: &CardPool, logging: bool) -> Option<GameConfig> {
        let refs = |lists: &[Vec<String>]| {
            lists
                .iter()
                .map(|d| d.iter().map(|n| pool.lookup(n)).collect::<Option<Vec<_>>>())
                .collect::<Option<Vec<_>>>()
        };
        Some(GameConfig {
            decks: refs(&self.decks)?,
            starting_life: self.starting_life,
            seed: self.seed,
            logging,
            sideboards: refs(&self.sideboards)?,
            starting_player: self.starting_player,
        })
    }

    /// The first card the record names that `pool` lacks.
    fn unknown_card<'a>(&'a self, pool: &CardPool) -> Option<&'a str> {
        self.decks
            .iter()
            .chain(&self.sideboards)
            .flatten()
            .map(String::as_str)
            .find(|n| pool.lookup(n).is_none())
    }

    fn config_or_err(&self, pool: &CardPool, logging: bool) -> Result<GameConfig, ReplayError> {
        self.config(pool, logging).ok_or_else(|| {
            ReplayError::UnknownCard(self.unknown_card(pool).unwrap_or("?").to_string())
        })
    }

    /// The game at its first decision, paid for as it was.
    fn start(&self, pool: Arc<CardPool>, config: &GameConfig) -> Engine {
        let mut engine = Engine::new(pool, config);
        for i in 0..2 {
            if self.by_hand & (1 << i) != 0 {
                engine.set_pay_by_hand(PlayerId(i), true);
            }
        }
        engine
    }

    /// Re-simulate the record, checking nothing: the recorded indices are
    /// applied to whatever this build offers. Returns the engine positioned
    /// after the last recorded action. For a replay that says whether it
    /// is the recorded game, see [`GameRecord::replay_verified`].
    pub fn replay(&self, pool: Arc<CardPool>, logging: bool) -> Result<Engine, ReplayError> {
        let config = self.config_or_err(&pool, logging)?;
        let mut engine = self.start(pool, &config);
        for (i, a) in self.actions.iter().enumerate() {
            engine
                .step(*a)
                .map_err(|e| ReplayError::Engine { at: i, source: e })?;
        }
        Ok(engine)
    }

    /// Whether the record says which format it is in. One that does not
    /// was written before records were versioned: its engine version can
    /// still be compared, its cards cannot.
    pub fn versioned(&self) -> bool {
        self.format != 0
    }

    /// Where the record's version fields differ from this build and
    /// `pool`: the format (a newer one than this build reads), the engine
    /// version, the card fingerprint. Empty if this build can be expected
    /// to replay it faithfully, as far as those fields tell.
    pub fn compatibility(&self, pool: &CardPool) -> Vec<Mismatch> {
        let mut out = Vec::new();
        if self.format > RECORD_FORMAT {
            out.push(Mismatch {
                field: "format",
                recorded: self.format.to_string(),
                current: RECORD_FORMAT.to_string(),
            });
        }
        if self.engine_version != crate::ENGINE_VERSION {
            out.push(Mismatch {
                field: "engine_version",
                recorded: self.engine_version.clone(),
                current: crate::ENGINE_VERSION.to_string(),
            });
        }
        if !self.cards.is_empty() {
            let current = match self.config(pool, false) {
                Some(c) => {
                    card_fingerprint(pool, c.decks.iter().chain(&c.sideboards).flatten().copied())
                }
                None => format!(
                    "no card named {:?} in the pool",
                    self.unknown_card(pool).unwrap_or("?")
                ),
            };
            if current != self.cards {
                out.push(Mismatch {
                    field: "cards",
                    recorded: self.cards.clone(),
                    current,
                });
            }
        }
        out
    }

    /// Replay the record and keep what each decision offered and periodic
    /// state hashes in `trace`. This plays the game a second time, so it is
    /// for records that are kept, as they are written. Returns whether a
    /// trace was made: not if the replay fails or panics (the record of a
    /// game that panicked), which leaves the record without one.
    pub fn add_trace(&mut self, pool: &Arc<CardPool>) -> bool {
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.make_trace(pool)));
        self.trace = made.ok().flatten();
        self.trace.is_some()
    }

    fn make_trace(&self, pool: &Arc<CardPool>) -> Option<Trace> {
        let config = self.config(pool, false)?;
        let mut engine = self.start(pool.clone(), &config);
        let mut trace = Trace {
            decisions: Vec::with_capacity(self.actions.len()),
            state_every: STATE_HASH_EVERY,
            states: Vec::new(),
            end_state: String::new(),
        };
        for (i, a) in self.actions.iter().enumerate() {
            if i > 0 && i.is_multiple_of(STATE_HASH_EVERY as usize) {
                trace.states.push(state_hash(engine.state()));
            }
            let StepResult::Decision(d) = engine.current() else {
                return None;
            };
            trace
                .decisions
                .push(DecisionMark::of(d, *a, engine.state()).0);
            engine.step(*a).ok()?;
        }
        trace.end_state = state_hash(engine.state());
        Some(trace)
    }

    /// Replay the record and check it against what was recorded.
    ///
    /// The version fields come first ([`GameRecord::compatibility`]): a
    /// mismatch is [`ReplayError::Incompatible`] unless `best_effort`,
    /// which replays anyway and reports the mismatches with the rest.
    ///
    /// Then each decision is compared with the record's trace, if it has
    /// one, before the recorded choice is applied: the player asked, the
    /// kind of decision, the options and the option chosen. The first
    /// difference is the [`Divergence`]; so are a recorded choice that is
    /// out of range, a game that ends early, and a state hash that
    /// differs. The replay then carries on unchecked for as long as the
    /// recorded choices can be applied. Last, the result, the turn and the
    /// final state hash are compared (`end`).
    ///
    /// The replay logs events, so the engine returned has the game's log.
    pub fn replay_verified(
        &self,
        pool: Arc<CardPool>,
        best_effort: bool,
    ) -> Result<Verified, ReplayError> {
        let mismatches = self.compatibility(&pool);
        if !mismatches.is_empty() && !best_effort {
            return Err(ReplayError::Incompatible(Mismatches(mismatches)));
        }
        let config = self.config_or_err(&pool, true)?;
        let mut engine = self.start(pool, &config);
        let trace = self.trace.as_ref();
        let mut divergence: Option<Divergence> = None;
        let mut applied = 0;
        for (i, a) in self.actions.iter().enumerate() {
            if divergence.is_none() {
                divergence = self.check_decision(&engine, i, *a);
            }
            if engine.step(*a).is_err() {
                break;
            }
            applied = i + 1;
        }
        let mut end = Vec::new();
        let state = engine.state();
        if state.result != self.result {
            end.push(Mismatch {
                field: "result",
                recorded: format!("{:?}", self.result),
                current: format!("{:?}", state.result),
            });
        }
        if state.turn_number != self.turns {
            end.push(Mismatch {
                field: "turns",
                recorded: self.turns.to_string(),
                current: state.turn_number.to_string(),
            });
        }
        if let Some(t) = trace {
            let current = state_hash(state);
            if current != t.end_state {
                end.push(Mismatch {
                    field: "end_state",
                    recorded: t.end_state.clone(),
                    current,
                });
            }
        }
        Ok(Verified {
            versioned: self.versioned(),
            traced: trace.is_some(),
            mismatches,
            divergence,
            end,
            applied,
            actions: self.actions.len(),
            engine,
        })
    }

    /// Decision `index` of a replay, about to be answered with `choice`,
    /// against the record: `None` if nothing recorded says it differs.
    fn check_decision(
        &self,
        engine: &Engine,
        index: usize,
        choice: ChoiceId,
    ) -> Option<Divergence> {
        let state = engine.state();
        let recorded = self.trace.as_ref().and_then(|t| t.decisions.get(index));
        let StepResult::Decision(d) = engine.current() else {
            return Some(Divergence::at(
                state,
                index,
                vec![Differs::GameOver],
                recorded,
                choice,
                None,
            ));
        };
        let (mark, texts) = DecisionMark::of(d, choice, state);
        let mut differs = Vec::new();
        if let Some(r) = recorded {
            if r.player != mark.player {
                differs.push(Differs::Player);
            }
            if r.kind != mark.kind {
                differs.push(Differs::Kind);
            }
            if r.options != mark.options || r.hash != mark.hash {
                differs.push(Differs::Options);
            }
            if r.chosen != mark.chosen {
                differs.push(Differs::Chosen);
            }
        }
        if choice as usize >= texts.len() && !differs.contains(&Differs::Chosen) {
            differs.push(Differs::Chosen);
        }
        if differs.is_empty() {
            // The same decision as recorded: is it asked of the same game?
            let t = self.trace.as_ref()?;
            let every = t.state_every.max(1) as usize;
            if index == 0 || !index.is_multiple_of(every) {
                return None;
            }
            let was = t.states.get(index / every - 1)?;
            let now = state_hash(state);
            if *was == now {
                return None;
            }
            differs.push(Differs::State {
                recorded: was.clone(),
                current: now,
            });
        }
        let offered = Offered {
            mark,
            kind: format!("{:?}", d.kind),
            options: texts,
        };
        Some(Divergence::at(
            state,
            index,
            differs,
            recorded,
            choice,
            Some(offered),
        ))
    }
}

/// One field of a record that differs from this build, or from what the
/// replay came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mismatch {
    pub field: &'static str,
    pub recorded: String,
    pub current: String,
}

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: recorded {}, current {}",
            self.field, self.recorded, self.current
        )
    }
}

/// Mismatches, one to a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mismatches(pub Vec<Mismatch>);

impl fmt::Display for Mismatches {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, m) in self.0.iter().enumerate() {
            if i > 0 {
                writeln!(f)?;
            }
            write!(f, "  {m}")?;
        }
        Ok(())
    }
}

/// How a replayed decision differs from the recorded one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Differs {
    /// Another player is asked.
    Player,
    /// Another kind of decision is asked.
    Kind,
    /// The options listed differ, in number or in text.
    Options,
    /// The recorded index now names another option, or none.
    Chosen,
    /// The decision is the same and the game around it is not.
    State { recorded: String, current: String },
    /// The game is over and the record has more actions.
    GameOver,
}

/// A decision as the replay offers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offered {
    pub mark: DecisionMark,
    /// The `DecisionKind` in full.
    pub kind: String,
    /// Every option's text.
    pub options: Vec<String>,
}

/// The first decision at which a replay is not the recorded game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Divergence {
    /// Index into the record's `actions`.
    pub index: usize,
    pub differs: Vec<Differs>,
    pub turn: u32,
    pub step: String,
    /// The decision as recorded; `None` if the record has no trace.
    pub recorded: Option<DecisionMark>,
    /// The recorded choice.
    pub choice: ChoiceId,
    /// The decision as the replay offers it; `None` if the game is over.
    pub current: Option<Offered>,
    /// The last events before it, oldest first, each with its index in
    /// the log.
    pub recent_events: Vec<(usize, String)>,
}

impl Divergence {
    fn at(
        state: &GameState,
        index: usize,
        differs: Vec<Differs>,
        recorded: Option<&DecisionMark>,
        choice: ChoiceId,
        current: Option<Offered>,
    ) -> Divergence {
        let from = state.log.len().saturating_sub(RECENT_EVENTS);
        Divergence {
            index,
            differs,
            turn: state.turn_number,
            step: format!("{:?}", state.step),
            recorded: recorded.cloned(),
            choice,
            current,
            recent_events: state
                .log
                .iter()
                .enumerate()
                .skip(from)
                .map(|(i, e)| (i, format!("{e:?}")))
                .collect(),
        }
    }
}

impl fmt::Display for Divergence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what: Vec<&str> = self
            .differs
            .iter()
            .map(|d| match d {
                Differs::Player => "another player is asked",
                Differs::Kind => "the kind of decision differs",
                Differs::Options => "the options differ",
                Differs::Chosen => "the chosen option differs",
                Differs::State { .. } => "the decision is the same but the game state differs",
                Differs::GameOver => "the game is already over",
            })
            .collect();
        writeln!(
            f,
            "diverges at decision {} (turn {}, {}): {}",
            self.index,
            self.turn,
            self.step,
            what.join("; ")
        )?;
        match &self.recorded {
            Some(r) => writeln!(
                f,
                "  recorded: {r}, chose option {} [{}]",
                self.choice, r.chosen
            )?,
            None => writeln!(
                f,
                "  recorded: chose option {} (the record has no trace of the decision)",
                self.choice
            )?,
        }
        for d in &self.differs {
            if let Differs::State { recorded, current } = d {
                writeln!(f, "  state hash: recorded {recorded}, current {current}")?;
            }
        }
        match &self.current {
            Some(o) => {
                let m = &o.mark;
                match o.options.get(self.choice as usize) {
                    Some(t) => writeln!(
                        f,
                        "  current:  {m}, option {} is {t:?} [{}]",
                        self.choice, m.chosen
                    )?,
                    None => writeln!(f, "  current:  {m}, there is no option {}", self.choice)?,
                }
                writeln!(f, "  current decision: {}", o.kind)?;
                for (i, t) in o.options.iter().enumerate().take(Decision::HEAD) {
                    writeln!(f, "    {i:3} {t}")?;
                }
                if o.options.len() > Decision::HEAD {
                    writeln!(f, "        ... {} more", o.options.len() - Decision::HEAD)?;
                }
            }
            None => writeln!(f, "  current:  no decision")?,
        }
        write!(f, "  last events:")?;
        if self.recent_events.is_empty() {
            write!(f, " none")?;
        }
        for (i, e) in &self.recent_events {
            write!(f, "\n    {i:5} {e}")?;
        }
        Ok(())
    }
}

/// A checked replay ([`GameRecord::replay_verified`]).
pub struct Verified {
    /// The engine after the last action that could be applied, with its
    /// event log.
    pub engine: Engine,
    /// Whether the record carries a format version.
    pub versioned: bool,
    /// Whether the record carries a trace to compare decisions with.
    pub traced: bool,
    /// Version fields that differ from this build: empty unless the
    /// replay was asked for as best effort.
    pub mismatches: Vec<Mismatch>,
    pub divergence: Option<Divergence>,
    /// What differs once the actions are applied: `result`, `turns`,
    /// `end_state`.
    pub end: Vec<Mismatch>,
    /// How many of the record's actions were applied.
    pub applied: usize,
    /// How many the record has.
    pub actions: usize,
}

impl Verified {
    /// The replay is the recorded game, as far as the record lets it be
    /// checked (see `traced`).
    pub fn reproduced(&self) -> bool {
        self.divergence.is_none() && self.end.is_empty() && self.applied == self.actions
    }

    /// The check as text: what could be compared, the version mismatches
    /// replayed over, the divergence, and the differences at the end.
    pub fn report(&self) -> String {
        use std::fmt::Write as _;
        let mut s = String::new();
        if !self.versioned {
            s.push_str(
                "unversioned record: it predates record versions, so its cards \
                 could not be compared with this build's\n",
            );
        }
        if !self.mismatches.is_empty() {
            let _ = writeln!(
                s,
                "best-effort replay of a record made by another build:\n{}",
                Mismatches(self.mismatches.clone())
            );
        }
        if !self.traced {
            s.push_str(
                "no decision trace in the record: only the result and the turn are checked\n",
            );
        }
        if let Some(d) = &self.divergence {
            let _ = writeln!(s, "{d}");
        }
        if self.applied < self.actions {
            let _ = writeln!(
                s,
                "stopped after {} of {} actions: the next could not be applied",
                self.applied, self.actions
            );
        }
        if !self.end.is_empty() {
            let _ = writeln!(
                s,
                "the replay ends differently:\n{}",
                Mismatches(self.end.clone())
            );
        }
        if self.reproduced() {
            let _ = writeln!(
                s,
                "replay matches the record: {} decisions{}",
                self.actions,
                if self.traced {
                    ", each as recorded"
                } else {
                    ""
                }
            );
        } else {
            s.push_str("replay does not reproduce the record\n");
        }
        s
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ReplayError {
    #[error("the record names a card that is not in the pool: {0}")]
    UnknownCard(String),
    #[error("action {at} rejected: {source}")]
    Engine { at: usize, source: EngineError },
    /// The record was made by another build
    /// ([`GameRecord::compatibility`]).
    #[error("the record was not made by this build:\n{0}")]
    Incompatible(Mismatches),
}

#[cfg(test)]
mod tests {
    use std::sync::OnceLock;

    use super::*;
    use crate::card::test_pool;

    /// A game between two small decks, played without an RNG, with its
    /// trace.
    fn played() -> &'static (Arc<CardPool>, GameRecord) {
        static GAME: OnceLock<(Arc<CardPool>, GameRecord)> = OnceLock::new();
        GAME.get_or_init(|| {
            let pool = Arc::new(test_pool());
            let deck = |spec: &[(&str, usize)]| -> Vec<CardRef> {
                spec.iter()
                    .flat_map(|(name, n)| std::iter::repeat_n(pool.lookup(name).expect(name), *n))
                    .collect()
            };
            let config = GameConfig {
                decks: vec![
                    deck(&[
                        ("Mountain", 12),
                        ("Raging Goblin", 8),
                        ("Lightning Bolt", 8),
                    ]),
                    deck(&[("Forest", 12), ("Grizzly Bears", 8), ("Giant Growth", 8)]),
                ],
                starting_life: 20,
                seed: 7,
                logging: false,
                sideboards: Vec::new(),
                starting_player: None,
            };
            let mut engine = Engine::new(pool.clone(), &config);
            let mut i = 0u32;
            while !engine.is_over() && i < 600 {
                let n = u32::try_from(engine.current().decision().unwrap().options.len()).unwrap();
                let choice = if i.is_multiple_of(3) { n - 1 } else { i % n };
                engine.step(choice).unwrap();
                i += 1;
            }
            let mut record = GameRecord::from_engine(&engine, &pool, &config);
            assert!(record.add_trace(&pool));
            (pool, record)
        })
    }

    /// A chosen starting player goes first whatever the seed's coin says,
    /// and the record brings the same game back.
    #[test]
    fn a_chosen_starting_player_is_recorded() {
        let (pool, record) = played();
        let base = record.config(pool, false).unwrap();
        assert_eq!(base.starting_player, None);
        for p in [PlayerId(0), PlayerId(1)] {
            let config = GameConfig {
                starting_player: Some(p),
                ..base.clone()
            };
            let mut engine = Engine::new(pool.clone(), &config);
            assert_eq!(engine.state().active_player, p);
            for _ in 0..20 {
                engine.step(0).unwrap();
            }
            let mut r = GameRecord::from_engine(&engine, pool, &config);
            assert!(r.add_trace(pool));
            let json = serde_json::to_string(&r).unwrap();
            let back: GameRecord = serde_json::from_str(&json).unwrap();
            assert_eq!(back.starting_player, Some(p));
            let again = back.replay_verified(pool.clone(), false).unwrap();
            assert!(again.reproduced(), "{}", again.report());
            assert_eq!(
                again.engine.state().active_player,
                engine.state().active_player
            );
        }
    }

    /// Format 1 had no starting player: such a record still replays, by
    /// the seed's coin.
    #[test]
    fn a_format_1_record_replays() {
        let (pool, record) = played();
        let old = GameRecord {
            format: 1,
            ..record.clone()
        };
        assert!(
            !serde_json::to_string(&old)
                .unwrap()
                .contains("starting_player")
        );
        let again = old.replay_verified(pool.clone(), false).unwrap();
        assert!(again.reproduced(), "{}", again.report());
    }

    #[test]
    fn a_fresh_record_replays_clean() {
        let (pool, record) = played();
        assert_eq!(record.format, RECORD_FORMAT);
        assert_eq!(record.compatibility(pool), Vec::<Mismatch>::new());
        let trace = record.trace.as_ref().unwrap();
        assert_eq!(trace.decisions.len(), record.actions.len());
        assert_eq!(
            trace.states.len(),
            (record.actions.len() - 1) / STATE_HASH_EVERY as usize
        );
        // Through JSON, as a record is kept.
        let back: GameRecord =
            serde_json::from_str(&serde_json::to_string(record).unwrap()).unwrap();
        assert_eq!(back.trace, record.trace);
        let v = back.replay_verified(pool.clone(), false).unwrap();
        assert!(v.reproduced(), "{}", v.report());
        assert!(v.versioned && v.traced);
        assert_eq!(v.applied, record.actions.len());
        assert!(v.report().contains("replay matches the record"));
        // The checked replay logs; the unchecked one ends in the same place.
        assert_ne!(v.engine.state().log.len(), 0);
        let plain = record.replay(pool.clone(), false).unwrap();
        assert_eq!(state_hash(plain.state()), state_hash(v.engine.state()));
    }

    /// The first decision from `from` on with an option that reads
    /// differently from the one taken, and that option.
    fn other_choice(pool: &Arc<CardPool>, record: &GameRecord, from: usize) -> (usize, ChoiceId) {
        let mut engine = Engine::new(pool.clone(), &record.config(pool, false).unwrap());
        for (i, a) in record.actions.iter().enumerate() {
            let d = engine.current().decision().unwrap();
            let texts = d.describe_options(engine.state());
            if i >= from
                && let Some(o) = texts.iter().position(|t| *t != texts[*a as usize])
            {
                return (i, u32::try_from(o).unwrap());
            }
            engine.step(*a).unwrap();
        }
        panic!("no decision with two different options");
    }

    #[test]
    fn a_tampered_choice_is_reported_at_its_decision() {
        let (pool, record) = played();
        let (at, other) = other_choice(pool, record, 120);
        let mut bad = record.clone();
        bad.actions[at] = other;
        let v = bad.replay_verified(pool.clone(), false).unwrap();
        assert!(!v.reproduced());
        let d = v.divergence.as_ref().expect("a divergence");
        assert_eq!(d.index, at);
        assert_eq!(d.differs, vec![Differs::Chosen]);
        assert_eq!(d.choice, other);
        assert_eq!(
            d.recorded.as_ref(),
            Some(&record.trace.as_ref().unwrap().decisions[at])
        );
        let current = d.current.as_ref().unwrap();
        assert_eq!(current.mark.hash, d.recorded.as_ref().unwrap().hash);
        assert_ne!(current.mark.chosen, d.recorded.as_ref().unwrap().chosen);
        assert!(d.turn >= 1);
        assert_ne!(d.recent_events.len(), 0);
        let report = v.report();
        assert!(
            report.contains(&format!(
                "diverges at decision {at} (turn {}, {})",
                d.turn, d.step
            )),
            "{report}"
        );
        assert!(report.contains("the chosen option differs"), "{report}");
        assert!(report.contains("last events:"), "{report}");
        assert!(report.contains("replay does not reproduce the record"));
    }

    #[test]
    fn a_choice_out_of_range_is_a_divergence_without_a_trace() {
        let (pool, record) = played();
        let mut bad = record.clone();
        bad.trace = None;
        bad.actions[40] = 10_000;
        let v = bad.replay_verified(pool.clone(), false).unwrap();
        let d = v.divergence.as_ref().expect("a divergence");
        assert_eq!((d.index, v.applied), (40, 40));
        assert_eq!(d.differs, vec![Differs::Chosen]);
        assert!(d.recorded.is_none());
        assert!(
            v.report().contains("there is no option 10000"),
            "{}",
            v.report()
        );
        assert!(v.report().contains("stopped after 40 of"), "{}", v.report());
    }

    #[test]
    fn a_changed_state_or_ending_is_reported() {
        let (pool, record) = played();
        let mut bad = record.clone();
        bad.trace.as_mut().unwrap().states[1] = "0".repeat(16);
        bad.turns += 1;
        let v = bad.replay_verified(pool.clone(), false).unwrap();
        let d = v.divergence.as_ref().expect("a divergence");
        assert_eq!(d.index, 2 * STATE_HASH_EVERY as usize);
        assert!(matches!(d.differs[..], [Differs::State { .. }]));
        assert_eq!(v.end.len(), 1);
        assert_eq!(v.end[0].field, "turns");
        assert!(
            v.report().contains(&format!(
                "turns: recorded {}, current {}",
                bad.turns, record.turns
            )),
            "{}",
            v.report()
        );
    }

    #[test]
    fn another_builds_record_is_refused_unless_best_effort() {
        let (pool, record) = played();
        let mut other = record.clone();
        other.cards = "00000000deadbeef".to_string();
        other.engine_version = "0.0.9".to_string();
        let Err(err) = other.replay_verified(pool.clone(), false) else {
            panic!("replayed a record from another build");
        };
        assert_eq!(
            err.to_string(),
            format!(
                "the record was not made by this build:\n  \
                 engine_version: recorded 0.0.9, current {}\n  \
                 cards: recorded 00000000deadbeef, current {}",
                crate::ENGINE_VERSION,
                record.cards
            )
        );
        let v = other.replay_verified(pool.clone(), true).unwrap();
        assert_eq!(v.mismatches.len(), 2);
        assert!(v.reproduced(), "{}", v.report());
        assert!(v.report().contains("best-effort replay"), "{}", v.report());

        let mut newer = record.clone();
        newer.format = RECORD_FORMAT + 1;
        let mismatches = newer.compatibility(pool);
        assert_eq!(mismatches.len(), 1);
        assert_eq!(mismatches[0].field, "format");
    }

    #[test]
    fn the_card_fingerprint_follows_the_cards_named() {
        let (pool, record) = played();
        let refs = |names: &[&str]| -> Vec<CardRef> {
            names.iter().map(|n| pool.lookup(n).unwrap()).collect()
        };
        let a = card_fingerprint(pool, refs(&["Mountain", "Lightning Bolt", "Mountain"]));
        let b = card_fingerprint(pool, refs(&["Lightning Bolt", "Mountain"]));
        let c = card_fingerprint(pool, refs(&["Lightning Bolt", "Forest"]));
        assert_eq!(a, b);
        assert_ne!(a, c);
        // A card the pool lacks is named.
        let mut other = record.clone();
        other.decks[0][0] = "Black Lotus of Nowhere".to_string();
        let m = other.compatibility(pool);
        assert_eq!(m.len(), 1);
        assert_eq!(
            m[0].current,
            "no card named \"Black Lotus of Nowhere\" in the pool"
        );
    }

    #[test]
    fn a_record_from_before_versions_still_loads() {
        let (pool, record) = played();
        let old = format!(
            r#"{{"engine_version":"{}","seed":{},"starting_life":20,"decks":{},"actions":{},"result":{},"turns":{},"meta":[["source","test"]]}}"#,
            crate::ENGINE_VERSION,
            record.seed,
            serde_json::to_string(&record.decks).unwrap(),
            serde_json::to_string(&record.actions).unwrap(),
            serde_json::to_string(&record.result).unwrap(),
            record.turns,
        );
        let rec: GameRecord = serde_json::from_str(&old).unwrap();
        assert!(!rec.versioned());
        assert_eq!((rec.format, rec.cards.as_str()), (0, ""));
        assert!(rec.trace.is_none());
        assert_eq!(rec.compatibility(pool), Vec::<Mismatch>::new());
        let v = rec.replay_verified(pool.clone(), false).unwrap();
        assert!(v.reproduced(), "{}", v.report());
        assert!(!v.versioned && !v.traced);
        assert!(
            v.report().starts_with("unversioned record"),
            "{}",
            v.report()
        );
        // Written again it is still unversioned: nothing is made up.
        let again = serde_json::to_string(&rec).unwrap();
        assert!(!again.contains("\"format\"") && !again.contains("\"cards\""));
    }
}
