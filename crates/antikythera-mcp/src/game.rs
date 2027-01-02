//! What a `game_id` names: a single game or a match, and who plays it.

use std::fmt::Write as _;

use antikythera_core::card::{CardPool, CardRef};
use antikythera_core::decision::{Decision, StepResult};
use antikythera_core::engine::{Engine, GameConfig};
use antikythera_core::ids::PlayerId;
use antikythera_core::state::GameResult;
use antikythera_match::{
    CardCount, Ending, Match, MatchChoice, MatchDecision, MatchDecisionKind, MatchStep, MatchView,
};

/// A single game, or a match with its games.
pub enum Play {
    Game {
        engine: Box<Engine>,
        config: GameConfig,
    },
    Match(Box<Match>),
}

/// The question a [`Play`] waits on.
pub enum Open<'a> {
    Game(&'a Engine, &'a Decision),
    /// Between the games of a match.
    Between(&'a MatchDecision),
    Over(GameResult),
}

impl Play {
    pub fn open(&self) -> Open<'_> {
        let engine: &Engine = match self {
            Play::Game { engine, .. } => engine,
            Play::Match(m) => match m.current() {
                MatchStep::Between(d) => return Open::Between(d),
                MatchStep::Over(r) => return Open::Over(r),
                MatchStep::Game(engine) => engine,
            },
        };
        match engine.current() {
            StepResult::Decision(d) => Open::Game(engine, d),
            StepResult::Over(r) => Open::Over(*r),
        }
    }

    pub fn step(&mut self, choice: u32) -> Result<(), String> {
        match self {
            Play::Game { engine, .. } => {
                engine.step(choice).map_err(|e| e.to_string())?;
                Ok(())
            }
            Play::Match(m) => m.step(choice).map_err(|e| e.to_string()),
        }
    }

    /// The game to show: the one under way, or else the last one played.
    /// `None` before the first game of a match.
    pub fn board(&self) -> Option<&Engine> {
        match self {
            Play::Game { engine, .. } => Some(engine),
            Play::Match(m) => match m.current() {
                MatchStep::Game(engine) => Some(engine),
                _ => m.games().last().map(|g| &g.engine),
            },
        }
    }

    pub fn as_match(&self) -> Option<&Match> {
        match self {
            Play::Game { .. } => None,
            Play::Match(m) => Some(m),
        }
    }
}

/// One game or match and who plays it.
pub struct Game {
    pub play: Play,
    /// The caller's seat.
    pub seat: PlayerId,
    /// Plays the other seat; `None` when the caller plays both.
    pub opponent: Option<Box<dyn antikythera_agents::Agent + Send>>,
    pub opponent_name: String,
    pub deck_names: [String; 2],
    /// Log cursor for `act` replies.
    pub log_cursor: usize,
}

impl Game {
    /// Let the built-in opponent act until the caller's seat must decide
    /// or the play ends.
    pub fn autoplay(&mut self) {
        let Some(agent) = self.opponent.as_mut() else {
            return;
        };
        loop {
            let choice = match self.play.open() {
                Open::Game(engine, d) if d.player != self.seat => agent.choose_in(engine, d),
                Open::Between(d) if d.player != self.seat => {
                    let Play::Match(m) = &self.play else { return };
                    agent.choose_between(&m.view(d.player), d)
                }
                _ => return,
            };
            if self.play.step(choice).is_err() {
                return;
            }
        }
    }

    /// The player asked; `None` when it is over.
    pub fn to_act(&self) -> Option<PlayerId> {
        match self.play.open() {
            Open::Game(_, d) => Some(d.player),
            Open::Between(d) => Some(d.player),
            Open::Over(_) => None,
        }
    }

    pub fn is_over(&self) -> bool {
        matches!(self.play.open(), Open::Over(_))
    }

    /// The seat that may look at the state for a tool call: the caller's
    /// seat, or the one to act when the caller plays both.
    pub fn viewer(&self, requested: Option<u8>) -> PlayerId {
        match requested {
            Some(p) if p < 2 && (self.opponent.is_none() || PlayerId(p) == self.seat) => {
                PlayerId(p)
            }
            _ if self.opponent.is_none() => self.to_act().unwrap_or(self.seat),
            _ => self.seat,
        }
    }

    /// The open question as numbered text.
    pub fn decision_text(&self) -> String {
        match self.play.open() {
            Open::Over(r) => {
                let result = result_text(r, self.seat);
                match self.play.as_match() {
                    Some(m) => format!("Match over: {result}. Games won: {}.", score(m.wins())),
                    None => format!("Game over: {result}."),
                }
            }
            Open::Game(engine, d) => {
                let state = engine.state();
                let mut s = self.play.as_match().map_or(String::new(), |m| {
                    format!(
                        "[Match: game {}, games won {}] ",
                        m.game_number(),
                        score(m.wins())
                    )
                });
                let _ = writeln!(
                    s,
                    "P{} to act{} (turn {}, {:?}): {} Options:",
                    d.player.0 + 1,
                    for_controlled(engine),
                    state.turn_number,
                    state.step,
                    d.question(state)
                );
                let _ = writeln!(s, "{}", numbered(&d.describe_listed(state)));
                if let Some(more) = d.unlisted_note() {
                    let _ = writeln!(s, "  {more}");
                }
                s
            }
            Open::Between(d) => self.between_text(d),
        }
    }

    fn between_text(&self, d: &MatchDecision) -> String {
        let Some(m) = self.play.as_match() else {
            return String::new();
        };
        let mut s = format!(
            "P{} to choose, before game {} (games won: {}). {}\n",
            d.player.0 + 1,
            d.game,
            score(m.wins()),
            between_question(d)
        );
        if matches!(d.kind, MatchDecisionKind::Sideboard { .. }) {
            let view = m.view(d.player);
            let _ = writeln!(
                s,
                "Main deck: {}\nSideboard: {}",
                card_list(&view.main),
                card_list(&view.sideboard)
            );
        }
        let _ = writeln!(s, "Options:\n{}", numbered(&d.describe_options(m.pool())));
        s
    }

    /// The words of an option of the open question.
    pub fn option_text(&self, option: u32) -> String {
        match self.play.open() {
            Open::Game(engine, d) => d.describe_option(option as usize, engine.state()),
            Open::Between(d) => self
                .play
                .as_match()
                .zip(d.options.get(option as usize))
                .map_or(String::new(), |(m, c)| c.text(m.pool())),
            Open::Over(_) => String::new(),
        }
    }

    /// Resolve what the caller named: a 1-based index, the exact option
    /// text, or a phrase that matches exactly one option (an `#n` label,
    /// a card name, "pass").
    pub fn resolve(&self, option: &str) -> Result<u32, String> {
        let text = option.trim();
        match self.play.open() {
            Open::Over(_) => Err(match self.play {
                Play::Game { .. } => "the game is over".to_string(),
                Play::Match(_) => "the match is over".to_string(),
            }),
            Open::Game(engine, d) => resolve_in_game(engine, d, text),
            Open::Between(d) => {
                let Some(m) = self.play.as_match() else {
                    return Err("no match is being played".to_string());
                };
                let texts = d.describe_options(m.pool());
                if let Some(n) = by_number(text, texts.len()) {
                    return n;
                }
                // The start of an option before any part of one: "done" is
                // also in the middle of some card names.
                let lower = text.to_ascii_lowercase();
                let starts: Vec<usize> = (0..texts.len())
                    .filter(|i| texts[*i].to_ascii_lowercase().starts_with(&lower))
                    .collect();
                let exact = starts.iter().find(|i| texts[**i].len() == text.len());
                match (exact, starts.as_slice()) {
                    (Some(i), _) | (None, [i]) => Ok(u32::try_from(*i).unwrap_or(0)),
                    _ => by_phrase(text, &lower, &texts),
                }
            }
        }
    }

    /// Answer the whole sideboarding question. Each entry is a card name,
    /// with a count before it for more than one copy. Returns the change in
    /// words; nothing changes on an error.
    pub fn sideboard(&mut self, out: &[String], bring_in: &[String]) -> Result<String, String> {
        let Play::Match(m) = &mut self.play else {
            return Err(
                "this is a single game: only a match (new_game with best_of) has sideboarding"
                    .to_string(),
            );
        };
        let Some(player) = m.to_act() else {
            return Err("the match is over".to_string());
        };
        let pool = m.pool().clone();
        let deck = m.deck(player);
        let (out, bring_in) = (
            cards(&pool, &deck.main, out)?,
            cards(&pool, &deck.sideboard, bring_in)?,
        );
        m.sideboard(&out, &bring_in)
            .map_err(|e| format!("{e}; nothing was changed"))?;
        let mut words: Vec<String> = Vec::new();
        for (list, choice) in [
            (&out, MatchChoice::Out as fn(CardRef) -> MatchChoice),
            (&bring_in, MatchChoice::In),
        ] {
            words.extend(list.iter().map(|c| choice(*c).text(&pool)));
        }
        words.push(MatchChoice::Done.text(&pool));
        Ok(words.join(", "))
    }

    /// The log from `since` on, as text for the viewer, and the cursor
    /// after it. A match has one log: each game's events between a line
    /// that opens the game and one that closes it.
    pub fn log_since(&self, since: usize, viewer: PlayerId) -> (Vec<String>, usize) {
        let events = |engine: &Engine, from: usize| -> Vec<String> {
            let state = engine.state();
            state.log[from.min(state.log.len())..]
                .iter()
                .filter_map(|e| antikythera_core::event_text::describe(state, e, viewer))
                .collect()
        };
        let m = match &self.play {
            Play::Game { engine, .. } => {
                return (events(engine, since), engine.state().log.len());
            }
            Play::Match(m) => m,
        };
        let under_way = match m.current() {
            MatchStep::Game(engine) => Some(engine),
            _ => None,
        };
        let mut starts = m
            .answers()
            .iter()
            .filter(|a| matches!(a.choice, MatchChoice::PlayFirst | MatchChoice::DrawFirst));
        let mut wins = [0u32; 2];
        let (mut lines, mut at) = (Vec::new(), 0usize);
        let finished = m.games().iter().map(|g| (&g.engine, Some(g)));
        for (i, (engine, over)) in finished.chain(under_way.map(|e| (e, None))).enumerate() {
            if at >= since {
                let chose = starts.next().map_or(String::new(), |a| {
                    format!(": P{} chose to {}", a.player.0 + 1, a.choice.text(m.pool()))
                });
                lines.push(format!("=== Game {} of the match{chose} ===", i + 1));
            } else {
                starts.next();
            }
            at += 1;
            lines.extend(events(engine, since.saturating_sub(at)));
            at += engine.state().log.len();
            if let Some(g) = over {
                if let GameResult::Win { winner } = g.result {
                    wins[winner.index()] += 1;
                }
                if at >= since {
                    lines.push(format!(
                        "=== Game {} over: {}. Games won: {} ===",
                        i + 1,
                        ended(g.result, g.ending, engine.state().turn_number),
                        score(wins)
                    ));
                }
                at += 1;
            }
        }
        (lines, at)
    }

    /// Log lines since the cursor, as text for the viewer; advances the
    /// cursor.
    pub fn drain_events(&mut self, viewer: PlayerId) -> Vec<String> {
        let (lines, cursor) = self.log_since(self.log_cursor, viewer);
        self.log_cursor = cursor;
        lines
    }
}

/// A question between games, with how to answer it.
pub fn between_question(d: &MatchDecision) -> String {
    let mut s = d.question();
    if matches!(d.kind, MatchDecisionKind::Sideboard { .. }) {
        s += " Make the whole change with the sideboard tool, or move one card at a time with \
              act and then choose \"done sideboarding\".";
    }
    s
}

/// A match as its viewer may see it, as text.
pub fn match_text(v: &MatchView) -> String {
    let me = v.player.0 + 1;
    let mut s = format!(
        "Match: best of {}, game {}. Games won: {}.\n",
        v.best_of,
        v.game,
        score(v.wins)
    );
    for (i, g) in v.games.iter().enumerate() {
        let _ = writeln!(
            s,
            "Game {}: {}; P{} played first.",
            i + 1,
            ended(g.result, g.ending, g.turns),
            g.starting_player.0 + 1
        );
    }
    let _ = writeln!(s, "P{me}'s main deck now: {}", card_list(&v.main));
    let _ = writeln!(s, "P{me}'s sideboard now: {}", card_list(&v.sideboard));
    if (&v.main, &v.sideboard) != (&v.registered_main, &v.registered_sideboard) {
        let _ = writeln!(
            s,
            "As registered: {}\nSideboard as registered: {}",
            card_list(&v.registered_main),
            card_list(&v.registered_sideboard)
        );
    }
    s
}

fn ended(result: GameResult, ending: Ending, turn: u32) -> String {
    match (result, ending) {
        (GameResult::Win { winner }, _) => format!("P{} won on turn {turn}", winner.0 + 1),
        (GameResult::Draw, Ending::Played) => format!("a draw on turn {turn}"),
        (GameResult::Draw, Ending::TurnLimit) => "a draw at the turn limit".to_string(),
        (GameResult::Draw, Ending::DecisionLimit) => "a draw at the decision limit".to_string(),
    }
}

fn score(wins: [u32; 2]) -> String {
    format!("P1 {}, P2 {}", wins[0], wins[1])
}

fn card_list(cards: &[CardCount]) -> String {
    if cards.is_empty() {
        return "(none)".to_string();
    }
    cards
        .iter()
        .map(|c| format!("{} {}", c.count, c.name))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The cards of `from` that `name` and `count name` entries ask for. That
/// there are as many is for the match to check.
fn cards(pool: &CardPool, from: &[CardRef], entries: &[String]) -> Result<Vec<CardRef>, String> {
    let find = |name: &str| {
        from.iter()
            .copied()
            .find(|c| pool.get(*c).name.eq_ignore_ascii_case(name.trim()))
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.trim();
        // The whole entry first: a card's name may begin with a number.
        let found = find(entry).map(|c| (1, c)).or_else(|| {
            let (n, name) = entry.split_once(char::is_whitespace)?;
            let n: usize = n.trim_end_matches(['x', 'X']).parse().ok()?;
            Some((n, find(name)?))
        });
        match found {
            Some((n, card)) if (1..=from.len()).contains(&n) => {
                out.extend(std::iter::repeat_n(card, n));
            }
            _ => {
                return Err(format!(
                    "{entry:?} is not among the cards it should come from: take_out names cards \
                     in your main deck and bring_in cards in your sideboard, each as \"Shock\" or \
                     \"2 Shock\"; nothing was changed"
                ));
            }
        }
    }
    Ok(out)
}

fn resolve_in_game(engine: &Engine, d: &Decision, text: &str) -> Result<u32, String> {
    let state = engine.state();
    if let Some(n) = by_number(text, d.options.len()) {
        return n;
    }
    // The exact text, or a card name alone for "name <card>".
    if let Some(i) = d.option_by_text(text, state) {
        return Ok(u32::try_from(i).unwrap_or(0));
    }
    // A long list (every card name) is matched by its whole text only.
    if d.listed() < d.options.len() {
        return Err(format!(
            "no option is {text:?}; give a listed option's number or \"name <exact card name>\""
        ));
    }
    // A label names an object: match options that mention the object.
    let needle = if let Some(id) = state.by_label(d.player, text) {
        state.name_of(id).to_ascii_lowercase()
    } else {
        text.to_ascii_lowercase()
    };
    by_phrase(text, &needle, &d.describe_options(state))
}

/// `text` as a 1-based option number; `None` if it isn't a number.
fn by_number(text: &str, options: usize) -> Option<Result<u32, String>> {
    let n = text.parse::<usize>().ok()?;
    Some(if n >= 1 && n <= options {
        Ok(u32::try_from(n - 1).unwrap_or(0))
    } else {
        Err(format!(
            "option {n} is out of range; there are {options} options"
        ))
    })
}

/// The one option that contains `needle`, which `text` stands for.
fn by_phrase(text: &str, needle: &str, options: &[String]) -> Result<u32, String> {
    let matches: Vec<usize> = options
        .iter()
        .enumerate()
        .filter(|(_, t)| t.to_ascii_lowercase().contains(needle))
        .map(|(i, _)| i)
        .collect();
    match matches.as_slice() {
        [one] => Ok(u32::try_from(*one).unwrap_or(0)),
        [] => Err(format!(
            "no option matches {text:?}; the options are:\n{}",
            numbered(options)
        )),
        many => Err(format!(
            "{text:?} is ambiguous; it matches options {}. Give the number.",
            many.iter()
                .map(|i| (i + 1).to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

fn numbered(items: &[String]) -> String {
    items
        .iter()
        .enumerate()
        .map(|(i, t)| format!("  {}. {t}", i + 1))
        .collect::<Vec<_>>()
        .join("\n")
}

/// " for P2": the controlled player whose decision the one to act makes
/// (CR 723.5), or nothing.
pub fn for_controlled(engine: &Engine) -> String {
    engine
        .controlled_player()
        .map(|p| format!(" for P{} (you control them this turn, CR 723)", p.0 + 1))
        .unwrap_or_default()
}

pub fn result_text(r: GameResult, seat: PlayerId) -> String {
    match r {
        GameResult::Win { winner } if winner == seat => "you win".to_string(),
        GameResult::Win { winner } => format!("P{} wins", winner.0 + 1),
        GameResult::Draw => "a draw".to_string(),
    }
}
