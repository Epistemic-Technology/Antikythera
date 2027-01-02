//! A match record as the page shows it: the score, each game's result and
//! the sideboarding before it. The games are played back one at a time by
//! [`crate::play_back`].

use antikythera_core::ENGINE_VERSION;
use antikythera_match::{CardCount, DeckNames, DeckRules, Ending, GameEntry, MatchRecord};
use serde::Serialize;

use crate::result_text;

/// A deck as names and counts, in the order the cards were listed.
#[derive(Clone, Debug, Serialize)]
pub struct DeckShown {
    pub main: Vec<CardCount>,
    pub sideboard: Vec<CardCount>,
}

/// What one player brought to one game.
#[derive(Clone, Debug, Serialize)]
pub struct SeatDeck {
    /// The deck the game was played with.
    pub deck: DeckShown,
    /// Whether the player was asked to sideboard for this game.
    pub asked: bool,
    /// What moved since the game before.
    pub brought_in: Vec<CardCount>,
    pub took_out: Vec<CardCount>,
    /// How the deck differs from the registered one.
    pub added: Vec<CardCount>,
    pub removed: Vec<CardCount>,
}

/// One game of the match, over or not.
#[derive(Clone, Debug, Serialize)]
pub struct GameDetail {
    /// From 1.
    pub number: usize,
    /// Who chose to play or draw, from 0, and what they chose.
    pub chooser: u8,
    pub choice: String,
    pub starting_player: Option<u8>,
    /// `P1`, `P2`, `draw`, or `unfinished`.
    pub result: String,
    /// `played`, `turn_limit`, `decision_limit`, or empty if unfinished.
    pub ending: String,
    pub turns: u32,
    pub actions: usize,
    pub seed: u64,
    /// Games won by each player once this one is counted.
    pub score: [u32; 2],
    pub seats: Vec<SeatDeck>,
}

/// An answer given for a game that has not started.
#[derive(Clone, Debug, Serialize)]
pub struct PendingAnswer {
    pub game: u32,
    pub player: u8,
    pub choice: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct MatchDetail {
    pub best_of: u32,
    pub wins_needed: u32,
    pub max_games: u32,
    /// The deck rules in words: `constructed`, `limited`, or the sizes.
    pub rules: String,
    pub max_turns: u32,
    pub max_decisions: u32,
    pub engine_version: String,
    /// The version playing it back.
    pub engine: String,
    pub registered: Vec<DeckShown>,
    pub games: Vec<GameDetail>,
    pub pending: Vec<PendingAnswer>,
    pub wins: [u32; 2],
    pub draws: u32,
    /// `P1`, `P2`, `draw`, or `unfinished`.
    pub result: String,
    /// See [`match_ending`].
    pub ending: String,
}

pub(crate) fn rules_text(rules: DeckRules) -> String {
    match rules {
        DeckRules::CONSTRUCTED => "constructed".to_string(),
        DeckRules::LIMITED => "limited".to_string(),
        DeckRules {
            min_main,
            max_sideboard,
        } => {
            let most = max_sideboard.map_or(String::new(), |m| format!(", sideboard up to {m}"));
            format!("decks of {min_main} or more{most}")
        }
    }
}

/// Games won by each player, and games drawn.
pub(crate) fn score(games: &[GameEntry]) -> ([u32; 2], u32) {
    use antikythera_core::state::GameResult;
    let (mut wins, mut draws) = ([0; 2], 0);
    for g in games {
        match g.result {
            Some(GameResult::Win { winner }) => wins[winner.index()] += 1,
            Some(GameResult::Draw) => draws += 1,
            None => {}
        }
    }
    (wins, draws)
}

/// How a match came to its result: `won` (a player won the games needed),
/// `game_cap` (the most games it may take were played first, and whoever
/// was ahead won or no one did), or empty if it is unfinished.
pub(crate) fn match_ending(rec: &MatchRecord) -> &'static str {
    let (wins, _) = score(&rec.games);
    if rec.result.is_none() {
        ""
    } else if wins.iter().any(|w| *w > rec.best_of / 2) {
        "won"
    } else {
        "game_cap"
    }
}

fn count(names: &[String]) -> Vec<CardCount> {
    let mut out: Vec<CardCount> = Vec::new();
    for name in names {
        match out.iter_mut().find(|c| c.name == *name) {
            Some(c) => c.count += 1,
            None => out.push(CardCount {
                name: name.clone(),
                count: 1,
            }),
        }
    }
    out
}

/// The cards `a` has beyond those of `b`.
fn beyond(a: &[CardCount], b: &[CardCount]) -> Vec<CardCount> {
    a.iter()
        .filter_map(|c| {
            let other = b.iter().find(|x| x.name == c.name).map_or(0, |x| x.count);
            (c.count > other).then(|| CardCount {
                name: c.name.clone(),
                count: c.count - other,
            })
        })
        .collect()
}

fn shown(d: &DeckNames) -> DeckShown {
    DeckShown {
        main: count(&d.main),
        sideboard: count(&d.sideboard),
    }
}

fn ending_text(e: Option<Ending>) -> &'static str {
    match e {
        Some(Ending::Played) => "played",
        Some(Ending::TurnLimit) => "turn_limit",
        Some(Ending::DecisionLimit) => "decision_limit",
        None => "",
    }
}

/// The record without its games' actions. The sideboarding is worked out
/// from the decks each game was played with, not from the answers.
pub fn detail(rec: &MatchRecord) -> MatchDetail {
    let registered: Vec<DeckShown> = rec.decks.iter().map(shown).collect();
    let mut before = registered.clone();
    let mut games = Vec::with_capacity(rec.games.len());
    for (i, g) in rec.games.iter().enumerate() {
        let number = i + 1;
        let answers = || {
            rec.choices
                .iter()
                .filter(move |c| c.game as usize == number)
        };
        let is_play_or_draw = |c: &str| c == "play first" || c == "draw first";
        let seats: Vec<SeatDeck> = (0..2u8)
            .map(|p| {
                let at = usize::from(p);
                let list = |l: &[Vec<String>]| l.get(at).map(|d| count(d)).unwrap_or_default();
                let deck = DeckShown {
                    main: list(&g.record.decks),
                    sideboard: list(&g.record.sideboards),
                };
                SeatDeck {
                    asked: answers().any(|c| c.player == p && !is_play_or_draw(&c.choice)),
                    brought_in: beyond(&deck.main, &before[at].main),
                    took_out: beyond(&before[at].main, &deck.main),
                    added: beyond(&deck.main, &registered[at].main),
                    removed: beyond(&registered[at].main, &deck.main),
                    deck,
                }
            })
            .collect();
        before = seats.iter().map(|s| s.deck.clone()).collect();
        games.push(GameDetail {
            number,
            chooser: g.chooser,
            choice: answers()
                .find(|c| is_play_or_draw(&c.choice))
                .map(|c| c.choice.clone())
                .unwrap_or_default(),
            starting_player: g.record.starting_player.map(|p| p.0),
            result: result_text(g.result),
            ending: ending_text(g.ending).to_string(),
            turns: g.record.turns,
            actions: g.record.actions.len(),
            seed: g.record.seed,
            score: score(&rec.games[..=i]).0,
            seats,
        });
    }
    let (wins, draws) = score(&rec.games);
    MatchDetail {
        best_of: rec.best_of,
        wins_needed: rec.best_of / 2 + 1,
        max_games: rec.max_games,
        rules: rules_text(rec.rules),
        max_turns: rec.limits.max_turns,
        max_decisions: rec.limits.max_decisions,
        engine_version: rec.engine_version.clone(),
        engine: ENGINE_VERSION.to_string(),
        registered,
        pending: rec
            .choices
            .iter()
            .filter(|c| c.game as usize > rec.games.len())
            .map(|c| PendingAnswer {
                game: c.game,
                player: c.player,
                choice: c.choice.clone(),
            })
            .collect(),
        games,
        wins,
        draws,
        result: result_text(rec.result),
        ending: match_ending(rec).to_string(),
    }
}
