//! Match records: the registered decks, the settings, the answers given
//! between games, and a `GameRecord` for each game. Like a game record it
//! is versioned and replays to the same match.

use std::fmt::Write as _;
use std::sync::Arc;

use antikythera_core::card::{CardPool, CardRef};
use antikythera_core::engine::{Engine, GameConfig};
use antikythera_core::ids::PlayerId;
use antikythera_core::record::{
    DecisionNote, GameRecord, Mismatch, Mismatches, ReplayError, card_fingerprint,
};
use antikythera_core::state::GameResult;
use serde::{Deserialize, Serialize};

use crate::{
    DeckList, DeckRules, Ending, GameLimits, Match, MatchConfig, MatchDecision, MatchError,
    MatchStep, Stage,
};

/// The match record format this build writes. Each game inside carries its
/// own `RECORD_FORMAT` as well.
pub const MATCH_FORMAT: u32 = 1;

/// A deck by card name, one entry a card.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckNames {
    pub main: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sideboard: Vec<String>,
}

/// An answer given between games. In JSON an array: `[game, player,
/// choice]`, the choice in the words of `MatchChoice::text`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "(u32, u8, String)", into = "(u32, u8, String)")]
pub struct ChoiceRecord {
    /// The game it was about, from 1.
    pub game: u32,
    /// The player asked, from 0.
    pub player: u8,
    pub choice: String,
}

impl From<(u32, u8, String)> for ChoiceRecord {
    fn from((game, player, choice): (u32, u8, String)) -> Self {
        ChoiceRecord {
            game,
            player,
            choice,
        }
    }
}

impl From<ChoiceRecord> for (u32, u8, String) {
    fn from(c: ChoiceRecord) -> Self {
        (c.game, c.player, c.choice)
    }
}

/// One game of a match, over or not.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GameEntry {
    /// Who chose to play or draw, from 0.
    pub chooser: u8,
    /// What the game counts as; `None` if it was still going on. A game
    /// ended by a limit is a draw here and has no result in `record`.
    pub result: Option<GameResult>,
    pub ending: Option<Ending>,
    /// The game itself, with the decks as they were sideboarded and the
    /// starting player. It stands alone: `aky replay` takes it.
    pub record: GameRecord,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MatchRecord {
    /// [`MATCH_FORMAT`] as the record was written. Its presence tells a
    /// match record from a game record.
    pub match_format: u32,
    pub engine_version: String,
    /// `card_fingerprint` of both registered decks and sideboards.
    pub cards: String,
    pub best_of: u32,
    pub max_games: u32,
    pub sideboard_from: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_chooser: Option<u8>,
    pub rules: DeckRules,
    pub limits: GameLimits,
    pub starting_life: i32,
    /// The players asked how each cost is paid
    /// (`MatchConfig::pay_by_hand`), by seat; absent if neither was.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by_hand: Vec<u8>,
    pub seed: u64,
    /// The decks as registered, one per player.
    pub decks: [DeckNames; 2],
    pub choices: Vec<ChoiceRecord>,
    pub games: Vec<GameEntry>,
    /// `None` if the match was not finished.
    pub result: Option<GameResult>,
    /// Free-form labels, as in `GameRecord::meta`.
    #[serde(default)]
    pub meta: Vec<(String, String)>,
}

#[derive(Debug, thiserror::Error)]
pub enum MatchReplayError {
    #[error("the record names a card that is not in the pool: {0}")]
    UnknownCard(String),
    #[error("the record was not made by this build:\n{0}")]
    Incompatible(Mismatches),
    #[error("the record's settings are not a match: {0}")]
    Settings(#[from] MatchError),
    #[error("game {game}: {source}")]
    Game {
        game: usize,
        #[source]
        source: ReplayError,
    },
}

fn all_cards(decks: &[DeckList; 2]) -> impl Iterator<Item = CardRef> + '_ {
    decks
        .iter()
        .flat_map(|d| d.main.iter().chain(&d.sideboard))
        .copied()
}

fn entry(
    pool: &CardPool,
    chooser: PlayerId,
    over: Option<(GameResult, Ending)>,
    engine: &Engine,
    config: &GameConfig,
    notes: &[DecisionNote],
) -> GameEntry {
    let mut record = GameRecord::from_engine(engine, pool, config);
    record.notes = notes.to_vec();
    GameEntry {
        chooser: chooser.0,
        result: over.map(|o| o.0),
        ending: over.map(|o| o.1),
        record,
    }
}

impl Match {
    /// The match so far as a record; `MatchRecord::replay_verified` gives
    /// back a match at the same point. The games have no trace
    /// ([`MatchRecord::add_traces`]).
    pub fn record(&self) -> MatchRecord {
        let pool = &*self.pool;
        let names = |cards: &[CardRef]| -> Vec<String> {
            cards.iter().map(|c| pool.get(*c).name.clone()).collect()
        };
        let c = &self.config;
        let mut games: Vec<GameEntry> = self
            .games
            .iter()
            .map(|g| {
                let over = Some((g.result, g.ending));
                entry(pool, g.chooser, over, &g.engine, &g.config, &g.notes)
            })
            .collect();
        if let Stage::Game(g) = &self.stage {
            games.push(entry(
                pool,
                self.chooser,
                None,
                &g.engine,
                &g.config,
                &g.notes,
            ));
        }
        MatchRecord {
            match_format: MATCH_FORMAT,
            engine_version: antikythera_core::ENGINE_VERSION.to_string(),
            cards: card_fingerprint(pool, all_cards(&c.decks)),
            best_of: c.best_of,
            max_games: c.max_games,
            sideboard_from: c.sideboard_from,
            first_chooser: c.first_chooser.map(|p| p.0),
            rules: c.rules,
            limits: c.limits,
            starting_life: c.starting_life,
            by_hand: (0..2).filter(|p| c.pay_by_hand[usize::from(*p)]).collect(),
            seed: c.seed,
            decks: c.decks.each_ref().map(|d| DeckNames {
                main: names(&d.main),
                sideboard: names(&d.sideboard),
            }),
            choices: self
                .answers
                .iter()
                .map(|a| ChoiceRecord {
                    game: a.game,
                    player: a.player.0,
                    choice: a.choice.text(pool),
                })
                .collect(),
            games,
            result: self.result(),
            meta: Vec::new(),
        }
    }

    /// Put a replayed game in the place of the one just started, which has
    /// the same configuration.
    fn adopt(&mut self, engine: Engine, notes: &[DecisionNote]) {
        if let Stage::Game(g) = &mut self.stage {
            g.engine = engine;
            g.notes = notes.to_vec();
        }
        self.settle();
    }
}

/// A checked replay of a match.
pub struct MatchVerified {
    /// The match where the replay got to. A record of an unfinished match
    /// that `reproduced` is ready to be played on from here.
    pub replayed: Match,
    /// Version fields that differ from this build: empty unless the replay
    /// was asked for as best effort.
    pub mismatches: Vec<Mismatch>,
    /// For each game replayed, what `Verified::report` says of it.
    pub games: Vec<String>,
    /// The first way in which the replay is not the recorded match.
    pub problem: Option<String>,
}

impl MatchVerified {
    pub fn reproduced(&self) -> bool {
        self.problem.is_none()
    }

    /// The check as text.
    pub fn report(&self) -> String {
        let mut s = String::new();
        if !self.mismatches.is_empty() {
            let _ = writeln!(
                s,
                "best-effort replay of a match recorded by another build:\n{}",
                Mismatches(self.mismatches.clone())
            );
        }
        for (i, g) in self.games.iter().enumerate() {
            let _ = write!(s, "game {}: {g}", i + 1);
        }
        match &self.problem {
            Some(p) => {
                let _ = writeln!(s, "{p}\nreplay does not reproduce the match");
            }
            None => {
                let _ = writeln!(s, "replay matches the match record");
            }
        }
        s
    }
}

impl MatchRecord {
    /// The settings and registered decks as this pool has them.
    pub fn config(&self, pool: &CardPool, logging: bool) -> Result<MatchConfig, MatchReplayError> {
        let cards = |names: &[String]| -> Result<Vec<CardRef>, MatchReplayError> {
            names
                .iter()
                .map(|n| {
                    pool.lookup(n)
                        .ok_or_else(|| MatchReplayError::UnknownCard(n.clone()))
                })
                .collect()
        };
        let deck = |d: &DeckNames| -> Result<DeckList, MatchReplayError> {
            Ok(DeckList {
                main: cards(&d.main)?,
                sideboard: cards(&d.sideboard)?,
            })
        };
        Ok(MatchConfig {
            decks: [deck(&self.decks[0])?, deck(&self.decks[1])?],
            best_of: self.best_of,
            max_games: self.max_games,
            sideboard_from: self.sideboard_from,
            first_chooser: self.first_chooser.map(PlayerId),
            rules: self.rules,
            limits: self.limits,
            starting_life: self.starting_life,
            seed: self.seed,
            logging,
            pay_by_hand: [self.by_hand.contains(&0), self.by_hand.contains(&1)],
        })
    }

    /// Give each game a trace of its decisions (`GameRecord::add_trace`),
    /// which plays each a second time.
    pub fn add_traces(&mut self, pool: &Arc<CardPool>) {
        for g in &mut self.games {
            g.record.add_trace(pool);
        }
    }

    fn compatibility(&self, pool: &CardPool, config: &MatchConfig) -> Vec<Mismatch> {
        let mut out = Vec::new();
        let mut differs = |field, recorded: &str, current: &str| {
            out.push(Mismatch {
                field,
                recorded: recorded.to_string(),
                current: current.to_string(),
            });
        };
        if self.match_format > MATCH_FORMAT {
            differs(
                "match_format",
                &self.match_format.to_string(),
                &MATCH_FORMAT.to_string(),
            );
        }
        if self.engine_version != antikythera_core::ENGINE_VERSION {
            differs(
                "engine_version",
                &self.engine_version,
                antikythera_core::ENGINE_VERSION,
            );
        }
        let cards = card_fingerprint(pool, all_cards(&config.decks));
        if self.cards != cards {
            differs("cards", &self.cards, &cards);
        }
        out
    }

    /// Replay the match and check it: every answer between games against
    /// what is asked, every game's decks, seed and starting player against
    /// what those answers lead to, every game by
    /// `GameRecord::replay_verified`, and the results. It stops at the
    /// first difference.
    ///
    /// A record another build made is an error unless `best_effort`. The
    /// games are replayed with their event logs.
    pub fn replay_verified(
        &self,
        pool: &Arc<CardPool>,
        best_effort: bool,
    ) -> Result<MatchVerified, MatchReplayError> {
        let config = self.config(pool, true)?;
        let mismatches = self.compatibility(pool, &config);
        if !mismatches.is_empty() && !best_effort {
            return Err(MatchReplayError::Incompatible(Mismatches(mismatches)));
        }
        let mut m = Match::new(pool.clone(), config)?;
        let mut games = Vec::new();
        let problem = self.follow(&mut m, &mut games, best_effort)?;
        Ok(MatchVerified {
            replayed: m,
            mismatches,
            games,
            problem,
        })
    }

    /// Take `m` through the record. The first difference, if any.
    fn follow(
        &self,
        m: &mut Match,
        reports: &mut Vec<String>,
        best_effort: bool,
    ) -> Result<Option<String>, MatchReplayError> {
        let mut choices = self.choices.iter();
        let mut played = 0;
        loop {
            match m.current() {
                MatchStep::Between(d) => {
                    let Some(c) = choices.next() else { break };
                    let Some(i) = find(d, c, m.pool()) else {
                        return Ok(Some(format!(
                            "the record has player {} choose {:?} for game {}, which is not \
                             offered; the replay asks player {}: {}",
                            c.player + 1,
                            c.choice,
                            c.game,
                            d.player.0 + 1,
                            d.question()
                        )));
                    };
                    m.step(i)?;
                }
                MatchStep::Game(_) => {
                    let Some(g) = self.games.get(played) else {
                        break;
                    };
                    played += 1;
                    let failed = |source| MatchReplayError::Game {
                        game: played,
                        source,
                    };
                    if let Some(what) = differs(m, g) {
                        return Ok(Some(format!("game {played}: {what}")));
                    }
                    let v = g
                        .record
                        .replay_verified(m.pool().clone(), best_effort)
                        .map_err(failed)?;
                    reports.push(v.report());
                    if !v.reproduced() {
                        return Ok(Some(format!("game {played} is not the recorded game")));
                    }
                    m.adopt(v.engine, &g.record.notes);
                    let over = m.games().get(played - 1).map(|f| (f.result, f.ending));
                    if over != g.result.zip(g.ending) {
                        return Ok(Some(format!(
                            "game {played}: recorded as {:?}, replayed as {over:?}",
                            g.result.zip(g.ending)
                        )));
                    }
                    // A game left unfinished is the end of the record.
                    if over.is_none() {
                        break;
                    }
                }
                MatchStep::Over(_) => break,
            }
        }
        let left = choices.count();
        if left > 0 || played < self.games.len() {
            return Ok(Some(format!(
                "the record goes on where the replay stops: {left} answers and {} games are left",
                self.games.len() - played
            )));
        }
        if m.result() != self.result {
            return Ok(Some(format!(
                "match result: recorded {:?}, replayed {:?}",
                self.result,
                m.result()
            )));
        }
        Ok(None)
    }
}

/// The option of `d` that `c` names.
fn find(d: &MatchDecision, c: &ChoiceRecord, pool: &CardPool) -> Option<u32> {
    if c.game != d.game || c.player != d.player.0 {
        return None;
    }
    d.options
        .iter()
        .position(|o| o.text(pool) == c.choice)
        .and_then(|i| u32::try_from(i).ok())
}

/// How the recorded game's setup differs from the one `m` has started.
fn differs(m: &Match, g: &GameEntry) -> Option<&'static str> {
    let Stage::Game(now) = &m.stage else {
        return Some("no game has started");
    };
    let names = |lists: &[Vec<CardRef>]| -> Vec<Vec<String>> {
        lists
            .iter()
            .map(|l| l.iter().map(|c| m.pool.get(*c).name.clone()).collect())
            .collect()
    };
    let r = &g.record;
    if g.chooser != m.chooser.0 {
        Some("another player chose to play or draw")
    } else if r.seed != now.config.seed || r.starting_life != now.config.starting_life {
        Some("the seed or the starting life differs")
    } else if r.starting_player != now.config.starting_player {
        Some("the starting player is not the one chosen")
    } else if r.decks != names(&now.config.decks) || r.sideboards != names(&now.config.sideboards) {
        Some("the decks are not the ones sideboarding led to")
    } else {
        None
    }
}
