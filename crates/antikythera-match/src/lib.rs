//! Matches: best-of-N play between two decks with sideboards (CR 100.4,
//! 100.6a, 103.1; Magic Tournament Rules 2.1, 2.2, 3.16). The choices made
//! here are explained in `docs/decisions/matches.md`.
//!
//! A [`Match`] is to a match what `Engine` is to a game: it runs to the
//! next question, says who is asked and what the legal answers are, and
//! goes on when it is answered. Between games it asks its own questions
//! ([`MatchDecision`]: sideboarding, then who plays first); during one it
//! holds the game's `Engine`. [`Match::step`] answers whichever is open.
//!
//! A match is fully determined by its [`MatchConfig`] and the answers, and
//! a [`MatchRecord`] keeps both.

mod record;

pub use record::{
    ChoiceRecord, DeckNames, GameEntry, MATCH_FORMAT, MatchRecord, MatchReplayError, MatchVerified,
};

use std::sync::Arc;

use antikythera_core::card::{CardPool, CardRef};
use antikythera_core::decision::{ChoiceId, StepResult};
use antikythera_core::engine::{Engine, EngineError, GameConfig};
use antikythera_core::ids::PlayerId;
use antikythera_core::record::DecisionNote;
use antikythera_core::state::GameResult;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// A main deck and a sideboard, one `CardRef` a card.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeckList {
    pub main: Vec<CardRef>,
    pub sideboard: Vec<CardRef>,
}

/// The sizes a deck must have when it is presented for a game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckRules {
    pub min_main: u32,
    /// `None`: any number (limited play).
    pub max_sideboard: Option<u32>,
}

impl DeckRules {
    /// CR 100.2a, 100.4a.
    pub const CONSTRUCTED: DeckRules = DeckRules {
        min_main: 60,
        max_sideboard: Some(15),
    };
    /// CR 100.2b, 100.4b.
    pub const LIMITED: DeckRules = DeckRules {
        min_main: 40,
        max_sideboard: None,
    };

    fn allows(self, main: usize, sideboard: usize) -> bool {
        main >= self.min_main as usize && self.max_sideboard.is_none_or(|m| sideboard <= m as usize)
    }
}

/// When a game that would not end is ended, as a draw. Not a rule of the
/// game: it stands in for a tournament round's clock. A loop within a turn
/// is the engine's to deal with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameLimits {
    /// The game is a draw once this many turns (both players' together)
    /// are over.
    pub max_turns: u32,
    /// The game is a draw once this many decisions are taken.
    pub max_decisions: u32,
}

impl Default for GameLimits {
    /// Far beyond real games: two 60-card decks are drawn out by turn 108.
    fn default() -> Self {
        GameLimits {
            max_turns: 200,
            max_decisions: 50_000,
        }
    }
}

impl GameLimits {
    /// The limit `engine`'s game has met, if any.
    pub fn reached(&self, engine: &Engine) -> Option<Ending> {
        if engine.state().turn_number > self.max_turns {
            Some(Ending::TurnLimit)
        } else if engine.history().len() >= self.max_decisions as usize {
            Some(Ending::DecisionLimit)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug)]
pub struct MatchConfig {
    /// The decks as registered: what game one is played with.
    pub decks: [DeckList; 2],
    /// Odd: the first player to win more than half of this many games wins.
    pub best_of: u32,
    /// The match ends after this many games, drawn ones included, whoever
    /// is ahead winning.
    pub max_games: u32,
    /// The first game players may sideboard for, from 1. Two everywhere
    /// but where an event says otherwise.
    pub sideboard_from: u32,
    /// Who chooses to play or draw in game one. `None`: the seed's coin
    /// flip says.
    pub first_chooser: Option<PlayerId>,
    pub rules: DeckRules,
    pub limits: GameLimits,
    pub starting_life: i32,
    /// Every game's seed comes from this ([`game_seed`]).
    pub seed: u64,
    /// Keep the games' event logs.
    pub logging: bool,
    /// The players asked how each cost is paid
    /// (`Engine::set_pay_by_hand`).
    pub pay_by_hand: [bool; 2],
}

impl MatchConfig {
    /// A constructed match under the usual rules. It may take two games
    /// more than `best_of` if games are drawn.
    pub fn new(decks: [DeckList; 2], best_of: u32, seed: u64) -> MatchConfig {
        MatchConfig {
            decks,
            best_of,
            max_games: best_of.saturating_add(2),
            sideboard_from: 2,
            first_chooser: None,
            rules: DeckRules::CONSTRUCTED,
            limits: GameLimits::default(),
            starting_life: 20,
            seed,
            logging: false,
            pay_by_hand: [false; 2],
        }
    }

    /// Games a player must win to win the match outright.
    pub fn wins_needed(&self) -> u32 {
        self.best_of / 2 + 1
    }
}

/// The seed of game `game` (from 1) of a match, or, for 0, the number whose
/// lowest bit is the coin flip for game one. `SplitMix64`, cut to 53 bits so
/// that a JSON reader using floating point keeps it whole.
pub fn game_seed(match_seed: u64, game: u32) -> u64 {
    let mut z = match_seed.wrapping_add(
        u64::from(game)
            .wrapping_add(1)
            .wrapping_mul(0x9e37_79b9_7f4a_7c15),
    );
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (z ^ (z >> 31)) >> 11
}

/// How a game came to its result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ending {
    /// By the rules of the game.
    Played,
    /// Drawn at [`GameLimits::max_turns`].
    TurnLimit,
    /// Drawn at [`GameLimits::max_decisions`].
    DecisionLimit,
}

/// One answer to a [`MatchDecision`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchChoice {
    PlayFirst,
    DrawFirst,
    /// Present the deck as it stands.
    Done,
    /// Move one copy from the main deck to the sideboard.
    Out(CardRef),
    /// Move one copy from the sideboard to the main deck.
    In(CardRef),
}

impl MatchChoice {
    /// The choice in words. No two options of a decision share them, and a
    /// match record keeps a choice as these words.
    pub fn text(self, pool: &CardPool) -> String {
        match self {
            MatchChoice::PlayFirst => "play first".into(),
            MatchChoice::DrawFirst => "draw first".into(),
            MatchChoice::Done => "done sideboarding".into(),
            MatchChoice::Out(c) => format!("take out {}", pool.get(c).name),
            MatchChoice::In(c) => format!("bring in {}", pool.get(c).name),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchDecisionKind {
    /// Change the deck for the next game one card at a time, then `Done`
    /// (MTR 3.16). `Done` is offered when the deck is legal.
    Sideboard {
        main: u32,
        sideboard: u32,
        rules: DeckRules,
    },
    /// Take the first turn or not (CR 103.1).
    PlayOrDraw,
}

/// A question between games. Every option is legal and nothing else is.
/// Option 0 is always a sensible default: `Done`, unless a change under way
/// has left the deck illegal, or playing first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchDecision {
    pub player: PlayerId,
    /// The game it is about, from 1.
    pub game: u32,
    pub kind: MatchDecisionKind,
    pub options: Vec<MatchChoice>,
}

impl MatchDecision {
    pub fn question(&self) -> String {
        match self.kind {
            MatchDecisionKind::PlayOrDraw => {
                format!("Game {}: play first or draw first?", self.game)
            }
            MatchDecisionKind::Sideboard {
                main,
                sideboard,
                rules,
            } => {
                let most = rules
                    .max_sideboard
                    .map_or(String::new(), |m| format!(", at most {m}"));
                format!(
                    "Sideboard for game {}: {main} cards in the main deck (at least {}), \
                     {sideboard} in the sideboard{most}.",
                    self.game, rules.min_main
                )
            }
        }
    }

    pub fn describe_options(&self, pool: &CardPool) -> Vec<String> {
        self.options.iter().map(|c| c.text(pool)).collect()
    }
}

/// What a match is waiting for.
#[derive(Clone, Copy)]
pub enum MatchStep<'a> {
    /// An answer between games.
    Between(&'a MatchDecision),
    /// An answer in the game under way (`Engine::current` has it).
    Game(&'a Engine),
    Over(GameResult),
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum MatchError {
    #[error("a match is the best of an odd number of games, not {0}")]
    BestOf(u32),
    #[error("a best of {best_of} can't be over in {max_games} games")]
    MaxGames { best_of: u32, max_games: u32 },
    #[error("game limits must allow at least one turn and one decision")]
    Limits,
    #[error("player {} doesn't exist", .0.0 + 1)]
    Player(PlayerId),
    #[error(
        "player {}'s deck has {main} cards and {sideboard} in the sideboard; \
         the main deck needs at least {}{}",
        player.0 + 1,
        rules.min_main,
        rules.max_sideboard.map_or(String::new(), |m| format!(" and the sideboard at most {m}"))
    )]
    DeckSize {
        player: PlayerId,
        main: usize,
        sideboard: usize,
        rules: DeckRules,
    },
    #[error("no copy of {name} left in the {from}")]
    NoCopy { name: String, from: &'static str },
    #[error("no one is sideboarding now")]
    NotSideboarding,
    #[error("the match is over")]
    Over,
    #[error("choice {choice} out of range (decision has {options} options)")]
    BadChoice { choice: ChoiceId, options: usize },
    #[error(transparent)]
    Engine(#[from] EngineError),
}

/// A game of the match that is over.
#[derive(Clone)]
pub struct FinishedGame {
    pub result: GameResult,
    pub ending: Ending,
    /// Who chose to play or draw.
    pub chooser: PlayerId,
    /// The decks, sideboards, seed and starting player it was played with.
    pub config: GameConfig,
    /// The game where it stopped, its log included if the match keeps logs.
    pub engine: Engine,
    pub notes: Vec<DecisionNote>,
}

/// An answer given between games, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answered {
    /// The game it was about, from 1.
    pub game: u32,
    pub player: PlayerId,
    pub choice: MatchChoice,
}

/// The game under way.
#[derive(Clone)]
struct Current {
    config: GameConfig,
    engine: Engine,
    notes: Vec<DecisionNote>,
}

#[derive(Clone)]
enum Stage {
    Between(MatchDecision),
    Game(Box<Current>),
    Over(GameResult),
}

/// A match in progress. See the crate's documentation.
#[derive(Clone)]
pub struct Match {
    pool: Arc<CardPool>,
    config: MatchConfig,
    /// The decks as they stand; the registered ones are in `config`.
    decks: [DeckList; 2],
    games: Vec<FinishedGame>,
    answers: Vec<Answered>,
    /// Who chooses to play or draw in the next game, or did in this one.
    chooser: PlayerId,
    stage: Stage,
}

impl Match {
    /// Start a match and run to the first question: game one's play or
    /// draw.
    pub fn new(pool: Arc<CardPool>, config: MatchConfig) -> Result<Match, MatchError> {
        if config.best_of.is_multiple_of(2) {
            return Err(MatchError::BestOf(config.best_of));
        }
        if config.max_games < config.wins_needed() {
            return Err(MatchError::MaxGames {
                best_of: config.best_of,
                max_games: config.max_games,
            });
        }
        if config.limits.max_turns == 0 || config.limits.max_decisions == 0 {
            return Err(MatchError::Limits);
        }
        for (p, d) in [PlayerId(0), PlayerId(1)].into_iter().zip(&config.decks) {
            if !config.rules.allows(d.main.len(), d.sideboard.len()) {
                return Err(MatchError::DeckSize {
                    player: p,
                    main: d.main.len(),
                    sideboard: d.sideboard.len(),
                    rules: config.rules,
                });
            }
        }
        let flipped = PlayerId(u8::from(game_seed(config.seed, 0) & 1 == 1));
        let chooser = config.first_chooser.unwrap_or(flipped);
        if chooser.0 > 1 {
            return Err(MatchError::Player(chooser));
        }
        let mut m = Match {
            pool,
            decks: config.decks.clone(),
            config,
            games: Vec::new(),
            answers: Vec::new(),
            chooser,
            stage: Stage::Over(GameResult::Draw),
        };
        m.before_game();
        Ok(m)
    }

    pub fn pool(&self) -> &Arc<CardPool> {
        &self.pool
    }

    pub fn config(&self) -> &MatchConfig {
        &self.config
    }

    pub fn current(&self) -> MatchStep<'_> {
        match &self.stage {
            Stage::Between(d) => MatchStep::Between(d),
            Stage::Game(g) => MatchStep::Game(&g.engine),
            Stage::Over(r) => MatchStep::Over(*r),
        }
    }

    /// The match's result, once it has one.
    pub fn result(&self) -> Option<GameResult> {
        match self.stage {
            Stage::Over(r) => Some(r),
            _ => None,
        }
    }

    /// The player asked; `None` when the match is over.
    pub fn to_act(&self) -> Option<PlayerId> {
        match self.current() {
            MatchStep::Between(d) => Some(d.player),
            MatchStep::Game(e) => match e.current() {
                StepResult::Decision(d) => Some(d.player),
                StepResult::Over(_) => None,
            },
            MatchStep::Over(_) => None,
        }
    }

    /// The games finished so far.
    pub fn games(&self) -> &[FinishedGame] {
        &self.games
    }

    /// The answers given between games so far.
    pub fn answers(&self) -> &[Answered] {
        &self.answers
    }

    /// The number, from 1, of the game under way, about to start, or last
    /// played.
    pub fn game_number(&self) -> u32 {
        let done = u32::try_from(self.games.len()).unwrap_or(u32::MAX);
        match self.stage {
            Stage::Over(_) => done,
            _ => done + 1,
        }
    }

    /// Games won by each player.
    pub fn wins(&self) -> [u32; 2] {
        let mut wins = [0; 2];
        for g in &self.games {
            if let GameResult::Win { winner } = g.result {
                wins[winner.index()] += 1;
            }
        }
        wins
    }

    /// `player`'s deck as it stands. The opponent may not see it.
    pub fn deck(&self, player: PlayerId) -> &DeckList {
        &self.decks[player.index()]
    }

    /// Answer the open question, between games or in one.
    pub fn step(&mut self, choice: ChoiceId) -> Result<(), MatchError> {
        match &mut self.stage {
            Stage::Between(d) => {
                let chosen =
                    d.options
                        .get(choice as usize)
                        .copied()
                        .ok_or(MatchError::BadChoice {
                            choice,
                            options: d.options.len(),
                        })?;
                self.answer(chosen);
                Ok(())
            }
            Stage::Game(g) => {
                g.engine.step(choice)?;
                self.settle();
                Ok(())
            }
            Stage::Over(_) => Err(MatchError::Over),
        }
    }

    /// Hand the game under way to `f`, which may step it as far as
    /// `limits` allow and add notes about its decisions, then take account
    /// of where it got to. `None` if no game is under way.
    pub fn with_game<R>(
        &mut self,
        f: impl FnOnce(&mut Engine, &GameLimits, &mut Vec<DecisionNote>) -> R,
    ) -> Option<R> {
        let Stage::Game(g) = &mut self.stage else {
            return None;
        };
        let out = f(&mut g.engine, &self.config.limits, &mut g.notes);
        self.settle();
        Some(out)
    }

    /// Answer a whole sideboarding question at once: `out` leaves the main
    /// deck and `bring_in` the sideboard, a copy for each time a card is
    /// listed. It is the same as choosing each move and then `Done`; if any
    /// of it is illegal nothing changes.
    pub fn sideboard(&mut self, out: &[CardRef], bring_in: &[CardRef]) -> Result<(), MatchError> {
        let player = match &self.stage {
            Stage::Between(d) if matches!(d.kind, MatchDecisionKind::Sideboard { .. }) => d.player,
            _ => return Err(MatchError::NotSideboarding),
        };
        let choices: Vec<MatchChoice> = out
            .iter()
            .map(|c| MatchChoice::Out(*c))
            .chain(bring_in.iter().map(|c| MatchChoice::In(*c)))
            .collect();
        let mut deck = self.decks[player.index()].clone();
        for c in &choices {
            deck.change(*c, &self.pool)?;
        }
        if !self
            .config
            .rules
            .allows(deck.main.len(), deck.sideboard.len())
        {
            return Err(MatchError::DeckSize {
                player,
                main: deck.main.len(),
                sideboard: deck.sideboard.len(),
                rules: self.config.rules,
            });
        }
        for c in choices {
            self.answer(c);
        }
        self.answer(MatchChoice::Done);
        Ok(())
    }

    /// Carry out an answer that is known to be legal.
    fn answer(&mut self, choice: MatchChoice) {
        let Stage::Between(d) = &self.stage else {
            return;
        };
        let (game, player) = (d.game, d.player);
        self.answers.push(Answered {
            game,
            player,
            choice,
        });
        match choice {
            MatchChoice::Out(_) | MatchChoice::In(_) => {
                self.decks[player.index()]
                    .change(choice, &self.pool)
                    .expect("an offered change can be made");
                self.stage = Stage::Between(self.ask_sideboard(player));
            }
            MatchChoice::Done => self.after_sideboarding(player),
            MatchChoice::PlayFirst => self.start_game(player),
            MatchChoice::DrawFirst => self.start_game(PlayerId(1 - player.0)),
        }
    }

    /// Ask what is asked before a game: sideboarding, player 1 first, and
    /// then the play/draw choice, which may wait for it (MTR 2.2).
    fn before_game(&mut self) {
        if self.game_number_next() < self.config.sideboard_from {
            self.stage = Stage::Between(self.ask_play_or_draw());
        } else if self.can_sideboard(PlayerId(0)) {
            self.stage = Stage::Between(self.ask_sideboard(PlayerId(0)));
        } else {
            self.after_sideboarding(PlayerId(0));
        }
    }

    fn after_sideboarding(&mut self, player: PlayerId) {
        let other = PlayerId(1);
        self.stage = Stage::Between(if player != other && self.can_sideboard(other) {
            self.ask_sideboard(other)
        } else {
            self.ask_play_or_draw()
        });
    }

    fn game_number_next(&self) -> u32 {
        u32::try_from(self.games.len()).unwrap_or(u32::MAX - 1) + 1
    }

    /// Whether `player` has any other deck to present: not with nothing in
    /// the sideboard and a main deck of the minimum size.
    fn can_sideboard(&self, player: PlayerId) -> bool {
        let d = self.deck(player);
        !d.sideboard.is_empty() || d.main.len() > self.config.rules.min_main as usize
    }

    fn ask_sideboard(&self, player: PlayerId) -> MatchDecision {
        let deck = self.deck(player);
        let rules = self.config.rules;
        let mut options = Vec::new();
        if rules.allows(deck.main.len(), deck.sideboard.len()) {
            options.push(MatchChoice::Done);
        }
        let mut each = |cards: &[CardRef], choice: fn(CardRef) -> MatchChoice| {
            for (i, c) in cards.iter().enumerate() {
                if !cards[..i].contains(c) {
                    options.push(choice(*c));
                }
            }
        };
        each(&deck.sideboard, MatchChoice::In);
        each(&deck.main, MatchChoice::Out);
        MatchDecision {
            player,
            game: self.game_number_next(),
            kind: MatchDecisionKind::Sideboard {
                main: u32::try_from(deck.main.len()).unwrap_or(u32::MAX),
                sideboard: u32::try_from(deck.sideboard.len()).unwrap_or(u32::MAX),
                rules,
            },
            options,
        }
    }

    fn ask_play_or_draw(&self) -> MatchDecision {
        MatchDecision {
            player: self.chooser,
            game: self.game_number_next(),
            kind: MatchDecisionKind::PlayOrDraw,
            options: vec![MatchChoice::PlayFirst, MatchChoice::DrawFirst],
        }
    }

    fn start_game(&mut self, starting_player: PlayerId) {
        let config = GameConfig {
            decks: self.decks.iter().map(|d| d.main.clone()).collect(),
            starting_life: self.config.starting_life,
            seed: game_seed(self.config.seed, self.game_number_next()),
            logging: self.config.logging,
            sideboards: self.decks.iter().map(|d| d.sideboard.clone()).collect(),
            starting_player: Some(starting_player),
        };
        let mut engine = Engine::new(self.pool.clone(), &config);
        for (p, on) in [PlayerId(0), PlayerId(1)]
            .into_iter()
            .zip(self.config.pay_by_hand)
        {
            engine.set_pay_by_hand(p, on);
        }
        self.stage = Stage::Game(Box::new(Current {
            config,
            engine,
            notes: Vec::new(),
        }));
        self.settle();
    }

    /// If the game under way is over or has met a limit, count it and go on
    /// to what comes next.
    fn settle(&mut self) {
        let Stage::Game(g) = &self.stage else {
            return;
        };
        let (result, ending) = match g.engine.current() {
            StepResult::Over(r) => (*r, Ending::Played),
            StepResult::Decision(_) => match self.config.limits.reached(&g.engine) {
                Some(ending) => (GameResult::Draw, ending),
                None => return,
            },
        };
        let Stage::Game(g) = std::mem::replace(&mut self.stage, Stage::Over(GameResult::Draw))
        else {
            return;
        };
        self.games.push(FinishedGame {
            result,
            ending,
            chooser: self.chooser,
            config: g.config,
            engine: g.engine,
            notes: g.notes,
        });
        // CR 103.1: the loser chooses next; after a draw, whoever chose
        // before the drawn game does.
        if let GameResult::Win { winner } = result {
            self.chooser = PlayerId(1 - winner.0);
        }
        let wins = self.wins();
        let need = self.config.wins_needed();
        if wins.iter().all(|w| *w < need) && self.game_number_next() <= self.config.max_games {
            self.before_game();
            return;
        }
        // MTR 2.1: whoever has won more games, or a draw.
        self.stage = Stage::Over(match wins[0].cmp(&wins[1]) {
            std::cmp::Ordering::Greater => GameResult::Win {
                winner: PlayerId(0),
            },
            std::cmp::Ordering::Less => GameResult::Win {
                winner: PlayerId(1),
            },
            std::cmp::Ordering::Equal => GameResult::Draw,
        });
    }

    /// What `player` may know between games: the score, their own deck, and
    /// nothing about how the opponent sideboarded.
    pub fn view(&self, player: PlayerId) -> MatchView {
        let count = |cards: &[CardRef]| -> Vec<CardCount> {
            let mut out: Vec<(CardRef, u32)> = Vec::new();
            for c in cards {
                match out.iter_mut().find(|(r, _)| r == c) {
                    Some((_, n)) => *n += 1,
                    None => out.push((*c, 1)),
                }
            }
            out.into_iter()
                .map(|(r, count)| CardCount {
                    name: self.pool.get(r).name.clone(),
                    count,
                })
                .collect()
        };
        let registered = &self.config.decks[player.index()];
        let deck = self.deck(player);
        MatchView {
            player,
            best_of: self.config.best_of,
            wins_needed: self.config.wins_needed(),
            max_games: self.config.max_games,
            game: self.game_number(),
            wins: self.wins(),
            games: self
                .games
                .iter()
                .map(|g| GameLine {
                    result: g.result,
                    ending: g.ending,
                    starting_player: g.config.starting_player.unwrap_or(PlayerId(0)),
                    turns: g.engine.state().turn_number,
                })
                .collect(),
            result: self.result(),
            main: count(&deck.main),
            sideboard: count(&deck.sideboard),
            registered_main: count(&registered.main),
            registered_sideboard: count(&registered.sideboard),
        }
    }
}

impl DeckList {
    /// Make one sideboarding move.
    fn change(&mut self, choice: MatchChoice, pool: &CardPool) -> Result<(), MatchError> {
        let (card, from, to, name) = match choice {
            MatchChoice::Out(c) => (c, &mut self.main, &mut self.sideboard, "main deck"),
            MatchChoice::In(c) => (c, &mut self.sideboard, &mut self.main, "sideboard"),
            _ => return Ok(()),
        };
        let Some(i) = from.iter().position(|c| *c == card) else {
            return Err(MatchError::NoCopy {
                name: pool.get(card).name.clone(),
                from: name,
            });
        };
        to.push(from.remove(i));
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardCount {
    pub name: String,
    pub count: u32,
}

/// A finished game as both players know it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameLine {
    pub result: GameResult,
    pub ending: Ending,
    pub starting_player: PlayerId,
    pub turns: u32,
}

/// A match as one player sees it ([`Match::view`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchView {
    pub player: PlayerId,
    pub best_of: u32,
    pub wins_needed: u32,
    pub max_games: u32,
    /// [`Match::game_number`].
    pub game: u32,
    pub wins: [u32; 2],
    pub games: Vec<GameLine>,
    pub result: Option<GameResult>,
    /// The player's deck as it stands.
    pub main: Vec<CardCount>,
    pub sideboard: Vec<CardCount>,
    /// The player's deck as registered.
    pub registered_main: Vec<CardCount>,
    pub registered_sideboard: Vec<CardCount>,
}
