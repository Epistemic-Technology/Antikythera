//! Playing one benchmark game: each seat is a built-in agent or a model,
//! over the engine's seat driver (`antikythera_agents::seat`).

use std::fmt::Write as _;
use std::sync::Arc;

use antikythera_agents::seat::{self, Answer, Controller, Rules, SeatError};
use antikythera_agents::{Agent, GreedyAgent};
use antikythera_core::card::{CardPool, CardRef};
use antikythera_core::decision::{Choice, ChoiceId, Decision, DecisionKind};
use antikythera_core::engine::{Engine, GameConfig};
use antikythera_core::ids::PlayerId;
use antikythera_core::record::{DecisionNote, GameRecord};
use antikythera_core::state::GameResult;
use anyhow::Result;
use regex::Regex;

use crate::llm::Model;

/// The fixed auto-pass policy (design §9.5), the same for every model:
/// a decision with one option is taken without asking, and opening hands
/// are kept. Everything else goes to the model.
pub fn automatic(d: &Decision) -> Option<ChoiceId> {
    if d.options.len() == 1 {
        return Some(0);
    }
    if d.kind == DecisionKind::Mulligan {
        return d
            .options
            .iter()
            .position(|c| *c == Choice::Keep)
            .and_then(|i| u32::try_from(i).ok());
    }
    None
}

/// The policy of a game between two models: only a decision with one
/// option is taken without asking, so each model decides its own mulligans.
pub fn forced(d: &Decision) -> Option<ChoiceId> {
    (d.options.len() == 1).then_some(0)
}

/// What a model is told about the decks of an open-decklist game: both
/// lists, and the text of every card in them (a model cannot be assumed
/// to know a card, least of all a recent one). `me` is the seat told.
pub fn deck_briefing(pool: &CardPool, decks: &[Vec<CardRef>], me: usize) -> String {
    let mut s = String::from("\n\nDecklists are open.");
    let mut all: Vec<CardRef> = Vec::new();
    for (i, deck) in decks.iter().enumerate() {
        let mut counts: Vec<(CardRef, u32)> = Vec::new();
        for r in deck {
            match counts.iter_mut().find(|(c, _)| c == r) {
                Some((_, n)) => *n += 1,
                None => counts.push((*r, 1)),
            }
            if !all.contains(r) {
                all.push(*r);
            }
        }
        let who = if i == me { "Your" } else { "Your opponent's" };
        let _ = write!(s, "\n\n{who} deck ({} cards):", deck.len());
        for (r, n) in counts {
            let _ = write!(s, "\n{n} {}", pool.get(r).name);
        }
    }
    all.sort_by(|a, b| pool.get(*a).name.cmp(&pool.get(*b).name));
    s.push_str("\n\nThe cards:");
    for r in all {
        let _ = write!(s, "\n\n{}", antikythera_core::view::card_text(pool, r));
    }
    s
}

pub const SYSTEM: &str = "You are playing a game of Magic: The Gathering through a rules engine. \
Each message shows the game from your seat (objects carry #n labels), the events since your last \
decision, and the numbered legal options for the decision in front of you. Think briefly, then end \
your reply with a final line `ANSWER: <number>` naming exactly one of the options. Only the listed \
options are legal; the engine handles everything else (mana payment, untapping, drawing). You are \
not asked when all you could do is pass or tap a permanent for mana you have no use for: those \
passes are made for you. The option `pass until something happens` passes now and keeps passing \
for the rest of the turn, asking you again only when something is reported to you (a spell, an \
ability, an attack, a card drawn), when your own main phase begins, or when you have another \
kind of decision to make.";

/// The option added to a priority decision with an empty stack: pass now
/// and at each later priority of the turn while nothing happens.
const YIELD: &str = "pass until something happens";

/// A numbered option of a prompt.
enum Shown {
    /// The engine's option at this index (the first of those that read
    /// the same).
    Option(ChoiceId),
    /// `YIELD`: the pass at this index, repeated.
    Yield(ChoiceId),
}

/// A model that chose `YIELD`: where it was, to tell when to ask again.
struct Yielding {
    turn: u32,
    step: antikythera_core::turn::Step,
    /// The log's length when it yielded.
    log: usize,
}

/// A model in a seat, with its running totals.
pub struct ModelSeat {
    pub model: Arc<Model>,
    /// Replies that named no legal option, in all.
    pub invalid: u32,
    pub fallbacks: u32,
    /// Retries allowed after an illegal reply before the fallback agent
    /// chooses.
    pub retries: u32,
    /// Model decisions allowed in one game; after that the fallback agent
    /// plays the seat (a cost cap, recorded).
    pub max_decisions: u32,
    pub decisions: u32,
    /// USD spent, where the API reports it.
    pub cost: f64,
    /// Print each decision as it is made.
    pub verbose: bool,
    system: String,
    log_cursor: usize,
    yielding: Option<Yielding>,
    fallback: GreedyAgent,
    answer: Regex,
}

impl ModelSeat {
    pub fn new(model: Arc<Model>, max_decisions: u32) -> Self {
        ModelSeat {
            model,
            invalid: 0,
            fallbacks: 0,
            retries: 2,
            max_decisions,
            decisions: 0,
            cost: 0.0,
            verbose: false,
            system: SYSTEM.to_string(),
            log_cursor: 0,
            yielding: None,
            fallback: GreedyAgent::default(),
            answer: Regex::new(r"(?i)ANSWER:\s*\**\s*(\d+)").unwrap(),
        }
    }

    /// Add to the system prompt (a game's deck briefing).
    #[must_use]
    pub fn briefed(mut self, briefing: &str) -> Self {
        self.system.push_str(briefing);
        self
    }

    /// The options as the model is shown them: those that read the same
    /// once (the model could not tell them apart), and `YIELD` after the
    /// pass of a priority decision with an empty stack.
    fn shown(engine: &Engine, d: &Decision) -> Vec<(String, Shown)> {
        let state = engine.state();
        let mut out: Vec<(String, Shown)> = Vec::new();
        // A choice among every card name shows the names the seat knows
        // (`Decision::listed`); the model chooses among those.
        for (i, text) in d.describe_listed(state).into_iter().enumerate() {
            if !out.iter().any(|(t, _)| *t == text) {
                out.push((text, Shown::Option(u32::try_from(i).unwrap_or(0))));
            }
        }
        // Of a loop's numbers, some larger than those listed: the model can
        // only answer with what it is shown.
        if d.listed() < d.options.len()
            && matches!(
                d.kind,
                DecisionKind::LoopCount | DecisionKind::LoopResponse { .. }
            )
        {
            for n in [20, 30, 50, 100, 200, 500, d.options.len() - 1] {
                if n >= d.listed() && n < d.options.len() {
                    out.push((
                        d.describe_option(n, state),
                        Shown::Option(u32::try_from(n).unwrap_or(0)),
                    ));
                }
            }
        }
        if d.kind == DecisionKind::PriorityAction
            && state.stack.is_empty()
            && let Some(pass) = d.options.iter().position(|c| *c == Choice::Pass)
        {
            out.push((
                YIELD.to_string(),
                Shown::Yield(u32::try_from(pass).unwrap_or(0)),
            ));
        }
        out
    }

    /// The pass to make without asking: nothing to do but tap for mana
    /// (`Decision::idle_pass`), or the model is yielding and nothing has
    /// happened.
    fn quiet_pass(&mut self, engine: &Engine, d: &Decision) -> Option<ChoiceId> {
        if let Some(pass) = d.idle_pass(engine.state()) {
            return Some(pass);
        }
        let y = self.yielding.take()?;
        let state = engine.state();
        let me = d.player;
        let own_main = state.active_player == me && state.step.is_main() && state.step != y.step;
        let happened = state.log[y.log.min(state.log.len())..].iter().any(|e| {
            !matches!(e, antikythera_core::event::Event::StepBegin { .. })
                && antikythera_core::event_text::describe(state, e, me).is_some()
        });
        if d.kind != DecisionKind::PriorityAction
            || state.turn_number != y.turn
            || !state.stack.is_empty()
            || own_main
            || happened
        {
            return None;
        }
        let pass = d.options.iter().position(|c| *c == Choice::Pass)?;
        self.yielding = Some(y);
        u32::try_from(pass).ok()
    }

    fn prompt(&mut self, engine: &Engine, d: &Decision, shown: &[(String, Shown)]) -> String {
        let state = engine.state();
        let me = d.player;
        let mut s = format!("You are P{}.\n\n{}\n", me.0 + 1, state.describe(me));
        // CR 723.5: a decision made for a player `me` controls.
        if let Some(q) = engine.controlled_player() {
            let _ = writeln!(
                s,
                "You control P{} this turn: this decision is theirs, made by you with their cards and mana.",
                q.0 + 1
            );
        }
        let events: Vec<String> = state.log[self.log_cursor.min(state.log.len())..]
            .iter()
            .filter_map(|e| antikythera_core::event_text::describe(state, e, me))
            .collect();
        self.log_cursor = state.log.len();
        // A step in which nothing happened is not worth a line; the
        // decision names the step it is in.
        let marker = |e: &String| e.starts_with('[');
        let kept: Vec<&String> = events
            .iter()
            .enumerate()
            .filter(|(i, e)| {
                !marker(e)
                    || events
                        .get(i + 1)
                        .is_some_and(|next| !marker(next) && !next.starts_with("---"))
            })
            .map(|(_, e)| e)
            .collect();
        if !kept.is_empty() {
            s.push_str("\nSince your last decision:\n");
            for e in kept.iter().rev().take(40).rev() {
                let _ = writeln!(s, "- {e}");
            }
        }
        let _ = writeln!(
            s,
            "\nDecision (turn {}, {:?}): {} Options:",
            state.turn_number,
            state.step,
            d.question(state)
        );
        for (i, (text, _)) in shown.iter().enumerate() {
            let _ = writeln!(s, "  {}. {text}", i + 1);
        }
        s
    }

    /// The system prompt, with any briefing.
    pub fn system(&self) -> &str {
        &self.system
    }

    /// The prompt a recorded decision was asked with. Called for each
    /// of the seat's recorded decisions in order, it rebuilds what the
    /// model saw. With it, the option the reply named, as it was shown
    /// (its number and text), if it named one.
    pub fn replayed(
        &mut self,
        engine: &Engine,
        d: &Decision,
        reply: &str,
    ) -> (String, Option<(usize, String)>) {
        let shown = Self::shown(engine, d);
        let prompt = self.prompt(engine, d, &shown);
        let named = self
            .answer
            .captures_iter(reply)
            .last()
            .and_then(|c| c[1].parse::<usize>().ok())
            .filter(|n| (1..=shown.len()).contains(n))
            .map(|n| (n, shown[n - 1].0.clone()));
        (prompt, named)
    }

    /// Ask the model; return its choice and the note for the record.
    pub fn ask(&mut self, engine: &Engine, d: &Decision) -> Result<(ChoiceId, DecisionNote)> {
        let mut note = DecisionNote {
            player: d.player.0,
            ..DecisionNote::default()
        };
        if self.decisions >= self.max_decisions {
            note.fallback = true;
            self.fallbacks += 1;
            return Ok((self.fallback.choose_in(engine, d), note));
        }
        self.decisions += 1;
        let shown = Self::shown(engine, d);
        let mut turns = vec![self.prompt(engine, d, &shown)];
        for attempt in 0..=self.retries {
            let r = self.model.ask(&self.system, &turns)?;
            let u = r.usage;
            note.input_tokens += u.input_tokens;
            note.output_tokens += u.output_tokens;
            note.cache_read_tokens += u.cache_read_tokens;
            note.latency_ms += u.latency_ms;
            note.cost += u.cost;
            self.cost += u.cost;
            let reply = r.text;
            // What is kept for the replay: the reasoning, then the answer.
            let said = if r.thinking.is_empty() {
                reply.clone()
            } else {
                format!("{}\n\n{reply}", r.thinking)
            };
            let n = self
                .answer
                .captures_iter(&reply)
                .last()
                .and_then(|c| c[1].parse::<usize>().ok());
            if let Some(n) = n
                && n >= 1
                && n <= shown.len()
            {
                note.reasoning = said;
                let state = engine.state();
                let choice = match shown[n - 1].1 {
                    Shown::Option(choice) => choice,
                    Shown::Yield(pass) => {
                        self.yielding = Some(Yielding {
                            turn: state.turn_number,
                            step: state.step,
                            log: state.log.len(),
                        });
                        pass
                    }
                };
                if self.verbose {
                    let state = engine.state();
                    eprintln!(
                        "turn {} P{} {}: {} ({:.1}s, ${:.2} so far)",
                        state.turn_number,
                        d.player.0 + 1,
                        self.model.name,
                        shown[n - 1].0,
                        std::time::Duration::from_millis(note.latency_ms).as_secs_f64(),
                        self.cost
                    );
                }
                return Ok((choice, note));
            }
            note.invalid += 1;
            self.invalid += 1;
            if attempt < self.retries {
                turns.push(reply);
                turns.push(format!(
                    "That does not name a legal option. Reply with `ANSWER: <number>` for one of options 1 to {}.",
                    shown.len()
                ));
            } else {
                note.reasoning = said;
            }
        }
        note.fallback = true;
        self.fallbacks += 1;
        Ok((self.fallback.choose_in(engine, d), note))
    }
}

impl Controller for ModelSeat {
    fn decide(&mut self, engine: &Engine, d: &Decision) -> Result<Answer, SeatError> {
        if let Some(choice) = self.quiet_pass(engine, d) {
            return Ok(choice.into());
        }
        let (choice, note) = self.ask(engine, d)?;
        Ok(Answer {
            choice,
            note: Some(note),
        })
    }
}

/// Who plays a seat.
pub enum Seat {
    Agent(Box<dyn Agent + Send>),
    Model(Box<ModelSeat>),
}

impl Controller for Seat {
    fn decide(&mut self, engine: &Engine, d: &Decision) -> Result<Answer, SeatError> {
        match self {
            Seat::Agent(a) => a.decide(engine, d),
            Seat::Model(m) => m.decide(engine, d),
        }
    }
}

/// A finished benchmark game.
pub struct Played {
    pub result: Option<GameResult>,
    pub record: GameRecord,
    pub decisions: u32,
}

/// The harness's rules for one game.
#[derive(Clone, Copy)]
pub struct Policy<'a> {
    pub max_decisions: u32,
    /// Decisions taken without asking the seat.
    pub automatic: &'a dyn Fn(&Decision) -> Option<ChoiceId>,
    /// Ends the game early as a non-result.
    pub stop: &'a dyn Fn(&Engine) -> bool,
}

/// Play to the end (or `max_decisions`), with `stop` able to end the game
/// early as a non-result (puzzles stop when the turn ends).
pub fn play(
    pool: &Arc<CardPool>,
    engine: Engine,
    config: &GameConfig,
    seats: &mut [Seat; 2],
    max_decisions: u32,
    stop: &dyn Fn(&Engine) -> bool,
) -> Result<Played> {
    let policy = Policy {
        max_decisions,
        automatic: &automatic,
        stop,
    };
    let (played, failed) = play_kept(pool, engine, config, seats, &policy);
    match failed {
        Some(e) => Err(e),
        None => Ok(played),
    }
}

/// As [`play`], but a game a seat could not finish (a model's API failed)
/// is returned as far as it went, with the error: the record of a game
/// that cost money is worth keeping.
pub fn play_kept(
    pool: &Arc<CardPool>,
    mut engine: Engine,
    config: &GameConfig,
    seats: &mut [Seat; 2],
    policy: &Policy<'_>,
) -> (Played, Option<anyhow::Error>) {
    let mut notes = Vec::new();
    let [a, b] = seats;
    let played = seat::play(
        &mut engine,
        &mut [a, b],
        &Rules {
            max_decisions: policy.max_decisions,
            automatic: Some(policy.automatic),
            stop: Some(policy.stop),
        },
        &mut notes,
    );
    let mut record = GameRecord::from_engine(&engine, pool, config);
    record.add_trace(pool);
    record.notes = notes;
    let (result, decisions, failed) = match played {
        Ok(p) => (p.end.result(), p.decisions, None),
        Err(e) => (
            None,
            u32::try_from(record.actions.len()).unwrap_or(u32::MAX),
            Some(e.into()),
        ),
    };
    (
        Played {
            result,
            record,
            decisions,
        },
        failed,
    )
}

/// Score of a result for `p`: 1, 0, or 0.5 (a draw or unfinished game).
pub fn score(r: Option<GameResult>, p: PlayerId) -> f64 {
    match r {
        Some(GameResult::Win { winner }) if winner == p => 1.0,
        Some(GameResult::Win { .. }) => 0.0,
        _ => 0.5,
    }
}
