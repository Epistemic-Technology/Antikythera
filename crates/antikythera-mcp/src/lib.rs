//! MCP server for the engine (design §9.2): games and matches live in a
//! table keyed by a `game_id` the server mints, every tool call names one, and the
//! caller's seat sees only what that player may see. The opponent seat is
//! played by a built-in agent unless the caller takes both seats.

#![allow(clippy::doc_markdown)] // rmcp, PettingZoo

mod game;

pub use game::{Game, Open, Play};

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use antikythera_core::card::CardPool;
use antikythera_core::engine::{Engine, GameConfig};
use antikythera_core::ids::PlayerId;
use antikythera_core::record::GameRecord;
use antikythera_match::{CardCount, DeckList, Match, MatchChoice, MatchConfig, MatchDecisionKind};
use game::{between_question, for_controlled, match_text, result_text};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ErrorData, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The games and matches this server holds.
pub struct Games {
    pub pool: Arc<CardPool>,
    table: Mutex<HashMap<String, Game>>,
    next: AtomicU64,
    /// The records of finished games and matches are written here.
    pub record_dir: Option<std::path::PathBuf>,
}

impl Games {
    pub fn new(pool: Arc<CardPool>) -> Self {
        Games {
            pool,
            table: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
            record_dir: None,
        }
    }

    #[must_use]
    pub fn with_record_dir(mut self, dir: Option<std::path::PathBuf>) -> Self {
        self.record_dir = dir;
        self
    }

    /// The record of a game or match as JSON, with the seat and opponent in
    /// its metadata.
    pub fn record(&self, game: &Game) -> serde_json::Result<String> {
        let labels = [
            ("seat", game.seat.0.to_string()),
            ("opponent", game.opponent_name.clone()),
            ("deck_a", game.deck_names[0].clone()),
            ("deck_b", game.deck_names[1].clone()),
            ("source", "aky-mcp".to_string()),
        ]
        .map(|(k, v)| (k.to_string(), v));
        match &game.play {
            Play::Game { engine, config } => {
                let mut rec = GameRecord::from_engine(engine, &self.pool, config);
                rec.meta.extend(labels);
                rec.add_trace(&self.pool);
                serde_json::to_string(&rec)
            }
            Play::Match(m) => {
                let mut rec = m.record();
                rec.meta.extend(labels);
                rec.add_traces(&self.pool);
                serde_json::to_string(&rec)
            }
        }
    }

    /// Write a finished game's or match's record to `record_dir`, if set.
    fn save(&self, id: &str, game: &Game) {
        let Some(dir) = &self.record_dir else {
            return;
        };
        if let Ok(text) = self.record(game) {
            let _ = std::fs::create_dir_all(dir);
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let _ = std::fs::write(dir.join(format!("mcp-{stamp}-{id}.json")), text);
        }
    }

    fn deck(&self, name: &str, seed: u64) -> Result<DeckList, String> {
        antikythera_sim::decks::with_sideboard_seeded(&self.pool, name, seed)
            .map(|(main, sideboard)| DeckList { main, sideboard })
            .ok_or_else(|| {
                if name.starts_with("file:") {
                    format!(
                        "can't use deck {name:?}: the file can't be read or names a card that \
                         is not in the corpus (aky deck-check says which)"
                    )
                } else {
                    format!("unknown deck {name:?}")
                }
            })
    }

    /// Start a game, or a match if `best_of` is given; returns its id.
    pub fn start(&self, p: &NewGameParams) -> Result<String, String> {
        let seed = p.seed.unwrap_or(0);
        let seat = p.seat.unwrap_or(0);
        let opponent = p.opponent.as_deref().unwrap_or("greedy");
        let decks = [
            self.deck(&p.deck_a, seed)?,
            self.deck(&p.deck_b, seed ^ 0x9e37_79b9)?,
        ];
        let agent = if opponent == "none" {
            None
        } else {
            Some(
                antikythera_agents::by_name(opponent, seed.wrapping_mul(7919)).ok_or_else(
                    || format!("unknown opponent {opponent:?} (greedy, random, none)"),
                )?,
            )
        };
        if seat > 1 {
            return Err("seat must be 0 or 1".to_string());
        }
        let by_hand =
            [0, 1].map(|s| p.pay_by_hand.unwrap_or(false) && (agent.is_none() || s == seat));
        let (play, prefix) = if let Some(best_of) = p.best_of {
            let mut config = MatchConfig::new(decks, best_of, seed);
            config.logging = true;
            config.pay_by_hand = by_hand;
            let m = Match::new(self.pool.clone(), config).map_err(|e| e.to_string())?;
            (Play::Match(Box::new(m)), 'm')
        } else {
            let [a, b] = decks;
            let config = GameConfig {
                decks: vec![a.main, b.main],
                starting_life: 20,
                seed,
                logging: true,
                sideboards: vec![a.sideboard, b.sideboard],
                starting_player: None,
            };
            let mut engine = Box::new(Engine::new(self.pool.clone(), &config));
            for (player, on) in [PlayerId(0), PlayerId(1)].into_iter().zip(by_hand) {
                engine.set_pay_by_hand(player, on);
            }
            (Play::Game { engine, config }, 'g')
        };
        let mut game = Game {
            play,
            seat: PlayerId(seat),
            opponent: agent,
            opponent_name: opponent.to_string(),
            deck_names: [p.deck_a.clone(), p.deck_b.clone()],
            log_cursor: 0,
        };
        game.autoplay();
        let id = format!("{prefix}{}", self.next.fetch_add(1, Ordering::Relaxed));
        self.table
            .lock()
            .expect("games table")
            .insert(id.clone(), game);
        Ok(id)
    }

    /// Run `f` on a game.
    pub fn with<T>(&self, id: &str, f: impl FnOnce(&mut Game) -> T) -> Result<T, String> {
        let mut table = self.table.lock().expect("games table");
        let game = table
            .get_mut(id)
            .ok_or_else(|| format!("no game {id:?}; start one with new_game"))?;
        Ok(f(game))
    }

    pub fn remove(&self, id: &str) -> bool {
        self.table.lock().expect("games table").remove(id).is_some()
    }

    pub fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .table
            .lock()
            .expect("games table")
            .keys()
            .cloned()
            .collect();
        ids.sort();
        ids
    }
}

// ----- tool parameters -----------------------------------------------------------

#[derive(Deserialize, JsonSchema)]
pub struct NewGameParams {
    /// Deck for seat 0: a built-in name (`mono-red`, `mono-green`,
    /// `mono-white`, `copy`, `triggers`, ... or `random:<seed>`), or
    /// `file:<path>` for a deck list file. The cards after its
    /// `Sideboard` line are the player's sideboard: the cards to change
    /// between games of a match, and those outside the game.
    pub deck_a: String,
    /// Deck for seat 1.
    pub deck_b: String,
    /// Play a match: the best of this many games (3, 5 or any odd number),
    /// with sideboarding between them. Decks need at least 60 cards and
    /// sideboards at most 15. Leave it out for a single game.
    #[serde(default)]
    pub best_of: Option<u32>,
    /// Shuffle seed (default 0).
    #[serde(default)]
    pub seed: Option<u64>,
    /// The seat you play: 0 or 1 (default 0).
    #[serde(default)]
    pub seat: Option<u8>,
    /// Who plays the other seat: `greedy` (default), `random`, or `none`
    /// to play both seats yourself.
    #[serde(default)]
    pub opponent: Option<String>,
    /// Choose how your costs are paid: which lands to tap, mana abilities
    /// to activate and mana to spend, a step at a time, and tap lands for
    /// mana whenever you have priority (default false: the engine pays).
    #[serde(default)]
    pub pay_by_hand: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
pub struct GameParams {
    pub game_id: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct StateParams {
    pub game_id: String,
    /// Which seat's view (only your own seat unless you play both).
    #[serde(default)]
    pub player: Option<u8>,
}

#[derive(Deserialize, JsonSchema)]
pub struct ActParams {
    pub game_id: String,
    /// The option: its number from get_decision, its exact text, or a
    /// phrase that picks exactly one option (a `#n` label, a card name,
    /// `pass`).
    pub option: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct SideboardParams {
    pub game_id: String,
    /// Cards to move from your main deck to your sideboard, each a name or
    /// a count and a name: `["2 Shock", "Mountain"]`. Empty or left out:
    /// none.
    #[serde(default)]
    pub take_out: Vec<String>,
    /// Cards to move from your sideboard to your main deck, written the
    /// same way.
    #[serde(default)]
    pub bring_in: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct LogParams {
    pub game_id: String,
    /// Event cursor from a previous call (default 0: from the start).
    #[serde(default)]
    pub since: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
pub struct CardParams {
    /// A card name.
    pub name: String,
}

#[derive(Serialize)]
struct OptionInfo {
    index: usize,
    text: String,
}

#[derive(Serialize)]
struct DecisionInfo {
    game_id: String,
    /// The game is over or, for a match, the whole match is.
    over: bool,
    result: Option<String>,
    player: Option<u8>,
    /// The player whose decision `player` makes for them (CR 723.5),
    /// when `player` controls another player this turn.
    #[serde(skip_serializing_if = "Option::is_none")]
    for_player: Option<u8>,
    /// The engine's kind of decision or, between the games of a match,
    /// `Sideboard` or `PlayOrDraw`.
    kind: Option<String>,
    question: Option<String>,
    /// 0 between the games of a match.
    turn: u32,
    /// `BetweenGames` between the games of a match.
    step: String,
    options: Vec<OptionInfo>,
    /// What happened since the last answer, as in `get_log`: some clients
    /// show a model this content and not the text.
    #[serde(skip_serializing_if = "Option::is_none")]
    events: Option<Vec<String>>,
    /// For a match only.
    #[serde(rename = "match", skip_serializing_if = "Option::is_none")]
    match_info: Option<MatchInfo>,
}

/// Where a match stands.
#[derive(Serialize)]
struct MatchInfo {
    best_of: u32,
    wins_needed: u32,
    /// The game under way, about to start or, at the end, last played;
    /// from 1.
    game: u32,
    /// Games won, by seat.
    wins: [u32; 2],
    /// While sideboarding, the deck of the player asked as it stands.
    #[serde(skip_serializing_if = "Option::is_none")]
    main: Option<Vec<CardCount>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sideboard: Option<Vec<CardCount>>,
}

// ----- the server ----------------------------------------------------------------

#[derive(Clone)]
pub struct MtgServer {
    games: Arc<Games>,
    tool_router: ToolRouter<Self>,
}

impl MtgServer {
    pub fn new(games: Arc<Games>) -> Self {
        MtgServer {
            games,
            tool_router: Self::tool_router(),
        }
    }

    fn text(s: String) -> CallToolResult {
        CallToolResult::success(vec![ContentBlock::text(s)])
    }

    fn fail(s: String) -> CallToolResult {
        CallToolResult::error(vec![ContentBlock::text(s)])
    }

    fn decision_info(game: &Game, id: &str) -> DecisionInfo {
        let options = |texts: Vec<String>| -> Vec<OptionInfo> {
            texts
                .into_iter()
                .enumerate()
                .map(|(i, text)| OptionInfo { index: i + 1, text })
                .collect()
        };
        let m = game.play.as_match();
        // What the engine shows, and then what the open question changes.
        let board = game.play.board();
        let mut info = DecisionInfo {
            game_id: id.to_string(),
            over: false,
            result: None,
            player: game.to_act().map(|p| p.0),
            for_player: None,
            kind: None,
            question: None,
            turn: board.map_or(0, |e| e.state().turn_number),
            step: board.map_or(String::new(), |e| format!("{:?}", e.state().step)),
            options: Vec::new(),
            events: None,
            match_info: m.map(|m| MatchInfo {
                best_of: m.config().best_of,
                wins_needed: m.config().wins_needed(),
                game: m.game_number(),
                wins: m.wins(),
                main: None,
                sideboard: None,
            }),
        };
        match game.play.open() {
            Open::Over(r) => {
                info.over = true;
                info.result = Some(result_text(r, game.seat));
            }
            Open::Game(engine, d) => {
                info.for_player = engine.controlled_player().map(|p| p.0);
                info.kind = Some(format!("{:?}", d.kind));
                info.question = Some(d.question(engine.state()));
                info.options = options(d.describe_listed(engine.state()));
            }
            Open::Between(d) => {
                let kind = match d.kind {
                    MatchDecisionKind::Sideboard { .. } => "Sideboard",
                    MatchDecisionKind::PlayOrDraw => "PlayOrDraw",
                };
                if let (Some(m), Some(now), "Sideboard") = (m, &mut info.match_info, kind) {
                    let view = m.view(d.player);
                    (now.main, now.sideboard) = (Some(view.main), Some(view.sideboard));
                }
                info.kind = Some(kind.to_string());
                info.question = Some(between_question(d));
                info.turn = 0;
                info.step = "BetweenGames".to_string();
                info.options = options(m.map_or(Vec::new(), |m| d.describe_options(m.pool())));
            }
        }
        info
    }

    /// Text and structured content for a decision.
    fn decision_result(
        game: &Game,
        id: &str,
        prefix: &str,
        events: Option<Vec<String>>,
    ) -> CallToolResult {
        let text = format!("{prefix}{}", game.decision_text());
        let mut info = Self::decision_info(game, id);
        info.events = events;
        let mut r = CallToolResult::success(vec![ContentBlock::text(text)]);
        if let Ok(v) = serde_json::to_value(&info) {
            r.structured_content = Some(v);
        }
        r
    }

    /// After an answer: let the opponent play on, keep the record if that
    /// was the end, and tell what happened and what is asked next.
    fn carry_on(&self, game: &mut Game, id: &str, chosen: &str) -> CallToolResult {
        game.autoplay();
        if game.is_over() {
            self.games.save(id, game);
        }
        let viewer = game.viewer(None);
        let events = game.drain_events(viewer);
        let told = if events.is_empty() {
            "(no visible events)".to_string()
        } else {
            events.join("\n")
        };
        let prefix = format!("You chose: {chosen}.\n{told}\n\n");
        Self::decision_result(game, id, &prefix, Some(events))
    }
}

#[tool_router(router = tool_router)]
impl MtgServer {
    #[tool(
        name = "new_game",
        description = "Start a game of Magic between two decks, or with best_of a match of several games with sideboarding. You play one seat; a built-in agent plays the other unless opponent is \"none\". Returns the game_id, which names the whole match if it is one, and your first decision. Decks: mono-red, mono-green, mono-white, mono-blue, mono-black, copy, triggers, activated, replacement, slice6, random:<seed>, or file:<path> for a deck list with a sideboard."
    )]
    async fn new_game(&self, p: Parameters<NewGameParams>) -> CallToolResult {
        let p = p.0;
        let id = match self.games.start(&p) {
            Ok(id) => id,
            Err(e) => return Self::fail(e),
        };
        self.games
            .with(&id, |g| {
                let viewer = g.viewer(None);
                let events = g.drain_events(viewer);
                let (mine, theirs) = if g.seat.0 == 0 {
                    (&p.deck_a, &p.deck_b)
                } else {
                    (&p.deck_b, &p.deck_a)
                };
                let what = p.best_of.map_or_else(
                    || format!("Game {id} started"),
                    |n| format!("Match started, best of {n}, game_id {id}"),
                );
                let who = if g.opponent.is_none() {
                    "you also play".to_string()
                } else {
                    format!("the opponent ({}) plays", g.opponent_name)
                };
                let board = g
                    .play
                    .board()
                    .map_or(String::new(), |e| e.state().describe(viewer));
                let prefix = format!(
                    "{what}: you are P{} with {mine}, {who} {theirs}.\n{}\n\n{board}",
                    g.seat.0 + 1,
                    events.join("\n"),
                );
                Self::decision_result(g, &id, &prefix, Some(events))
            })
            .unwrap_or_else(Self::fail)
    }

    #[tool(
        name = "get_state",
        description = "The board as text for your seat: life, hands, battlefield with #n labels, graveyards, and the stack. In a match also the games so far and your own main deck and sideboard, as they are now and as registered; between games the board is the last game's. Also returns the view as JSON."
    )]
    async fn get_state(&self, p: Parameters<StateParams>) -> CallToolResult {
        self.games
            .with(&p.0.game_id, |g| {
                let viewer = g.viewer(p.0.player);
                let board = g.play.board().map(Engine::state);
                let mut text = String::new();
                let mut json = board
                    .and_then(|s| serde_json::to_value(s.observe(viewer)).ok())
                    .unwrap_or_else(|| serde_json::json!({}));
                if let Some(m) = g.play.as_match() {
                    let view = m.view(viewer);
                    text = match_text(&view);
                    // The game whose board this is: the last one over,
                    // unless one is under way.
                    let shown = match g.play.open() {
                        Open::Game(..) => m.game_number(),
                        _ => u32::try_from(m.games().len()).unwrap_or(u32::MAX),
                    };
                    if shown > 0 {
                        let _ = writeln!(text, "\nThe board of game {shown}:");
                    }
                    json["match"] = serde_json::to_value(&view).unwrap_or_default();
                    json["match"]["board_game"] = (shown > 0).then_some(shown).into();
                }
                text += &board.map_or(String::new(), |s| s.describe(viewer));
                let mut r = Self::text(text);
                r.structured_content = Some(json);
                r
            })
            .unwrap_or_else(Self::fail)
    }

    #[tool(
        name = "get_decision",
        description = "The current decision: who acts, what kind of choice it is, and the numbered legal options. Every legal option is listed and nothing else is legal. Between the games of a match it is how to sideboard, or whether to play or draw first."
    )]
    async fn get_decision(&self, p: Parameters<GameParams>) -> CallToolResult {
        self.games
            .with(&p.0.game_id, |g| {
                Self::decision_result(g, &p.0.game_id, "", None)
            })
            .unwrap_or_else(Self::fail)
    }

    #[tool(
        name = "act",
        description = "Choose an option of the current decision by number, exact text, or an unambiguous phrase (a #n label or card name, or \"pass\"). The opponent then plays until you must decide again. Returns what happened and your next decision. In a match this goes on from one game to the next until the match is over."
    )]
    async fn act(&self, p: Parameters<ActParams>) -> CallToolResult {
        let id = p.0.game_id.clone();
        self.games
            .with(&id, |g| {
                let choice = match g.resolve(&p.0.option) {
                    Ok(c) => c,
                    Err(e) => return Self::fail(e),
                };
                let chosen = g.option_text(choice);
                if let Err(e) = g.play.step(choice) {
                    return Self::fail(e);
                }
                self.carry_on(g, &id, &chosen)
            })
            .unwrap_or_else(Self::fail)
    }

    #[tool(
        name = "sideboard",
        description = "Between the games of a match, when the decision is to sideboard: change your deck in one call and finish sideboarding. take_out moves cards from your main deck to your sideboard and bring_in from your sideboard to your main deck; give neither to keep your deck. The main deck must end with at least 60 cards and the sideboard with at most 15, so usually take out as many as you bring in. Changes last for the rest of the match. Returns your next decision, as act does."
    )]
    async fn sideboard(&self, p: Parameters<SideboardParams>) -> CallToolResult {
        let p = p.0;
        self.games
            .with(&p.game_id, |g| {
                match g.sideboard(&p.take_out, &p.bring_in) {
                    Ok(chosen) => self.carry_on(g, &p.game_id, &chosen),
                    Err(e) => Self::fail(e),
                }
            })
            .unwrap_or_else(Self::fail)
    }

    #[tool(
        name = "get_log",
        description = "The events since a cursor, as your seat sees them, with the new cursor. A match has one log for all its games."
    )]
    async fn get_log(&self, p: Parameters<LogParams>) -> CallToolResult {
        self.games
            .with(&p.0.game_id, |g| {
                let viewer = g.viewer(None);
                let (lines, cursor) = g.log_since(p.0.since.unwrap_or(0), viewer);
                let mut r = Self::text(format!("{}\n(cursor {cursor})", lines.join("\n")));
                r.structured_content = Some(serde_json::json!({
                    "cursor": cursor,
                    "events": lines,
                }));
                r
            })
            .unwrap_or_else(Self::fail)
    }

    #[tool(
        name = "card_info",
        description = "A card's cost, type line, power and toughness, and Oracle text."
    )]
    async fn card_info(&self, p: Parameters<CardParams>) -> CallToolResult {
        let pool = &self.games.pool;
        let Some(r) = pool.lookup(&p.0.name) else {
            return Self::fail(format!("no card named {:?} in the corpus", p.0.name));
        };
        Self::text(antikythera_core::view::card_text(pool, r))
    }

    #[tool(
        name = "legal_summary",
        description = "A short summary of what you can do now: how many options of each kind, and the notable ones."
    )]
    async fn legal_summary(&self, p: Parameters<GameParams>) -> CallToolResult {
        self.games
            .with(&p.0.game_id, |g| {
                // Each option's kind and text, and how many there are.
                let (mut s, options): (String, Vec<(&str, String)>) = match g.play.open() {
                    Open::Over(_) => return Self::text(g.decision_text()),
                    Open::Between(d) => (
                        format!("P{} to choose: {}", d.player.0 + 1, d.question()),
                        (0u32..)
                            .zip(&d.options)
                            .map(|(i, c)| (kind_between(*c), g.option_text(i)))
                            .collect(),
                    ),
                    Open::Game(engine, d) => (
                        format!(
                            "P{} to act{} ({:?}): {} options.",
                            d.player.0 + 1,
                            for_controlled(engine),
                            d.kind,
                            d.options.len()
                        ),
                        d.options
                            .iter()
                            .enumerate()
                            .take(d.listed())
                            .map(|(i, c)| (kind_of(c), d.describe_option(i, engine.state())))
                            .collect(),
                    ),
                };
                let mut kinds: Vec<(&str, Vec<String>)> = Vec::new();
                for (kind, text) in options {
                    match kinds.iter_mut().find(|(k, _)| *k == kind) {
                        Some((_, v)) => v.push(text),
                        None => kinds.push((kind, vec![text])),
                    }
                }
                for (k, v) in kinds {
                    if v.len() <= 4 {
                        let _ = write!(s, "\n- {k}: {}", v.join("; "));
                    } else {
                        let _ = write!(
                            s,
                            "\n- {k}: {} options, e.g. {}",
                            v.len(),
                            v[..3].join("; ")
                        );
                    }
                }
                Self::text(s)
            })
            .unwrap_or_else(Self::fail)
    }

    #[tool(
        name = "get_record",
        description = "The record of a game or match as JSON (decks, seed, actions so far): enough to replay it elsewhere. A match against a built-in opponent gives its record only when it is over, because the record shows how both players sideboarded."
    )]
    async fn get_record(&self, p: Parameters<GameParams>) -> CallToolResult {
        self.games
            .with(&p.0.game_id, |g| {
                if g.play.as_match().is_some() && g.opponent.is_some() && !g.is_over() {
                    return Self::fail(
                        "the match is not over: its record shows how your opponent sideboarded, \
                         so you can have it once the match is over"
                            .to_string(),
                    );
                }
                match self.games.record(g) {
                    Ok(s) => Self::text(s),
                    Err(e) => Self::fail(e.to_string()),
                }
            })
            .unwrap_or_else(Self::fail)
    }

    #[tool(name = "end_game", description = "Forget a game or match.")]
    async fn end_game(&self, p: Parameters<GameParams>) -> CallToolResult {
        if self.games.remove(&p.0.game_id) {
            Self::text(format!("game {} ended", p.0.game_id))
        } else {
            Self::fail(format!("no game {:?}", p.0.game_id))
        }
    }

    #[tool(
        name = "list_games",
        description = "The ids of the games and matches this server holds."
    )]
    async fn list_games(&self) -> CallToolResult {
        Self::text(self.games.ids().join("\n"))
    }
}

fn kind_between(c: MatchChoice) -> &'static str {
    match c {
        MatchChoice::PlayFirst | MatchChoice::DrawFirst => "play or draw",
        MatchChoice::Done => "done",
        MatchChoice::Out(_) => "take out",
        MatchChoice::In(_) => "bring in",
    }
}

fn kind_of(c: &antikythera_core::decision::Choice) -> &'static str {
    use antikythera_core::decision::Choice;
    match c {
        Choice::Pass => "pass",
        Choice::PlayLand(_) => "play a land",
        Choice::Cast(_) => "cast",
        Choice::Activate { .. } => "activate",
        Choice::Target(_) | Choice::AttackTarget(_) => "target",
        Choice::Attackers(_) | Choice::AddAttacker(_) => "attack",
        Choice::Blocks(_) | Choice::AddBlock { .. } => "block",
        Choice::Done => "done",
        Choice::Keep | Choice::Mulligan => "mulligan",
        _ => "other",
    }
}

const INSTRUCTIONS: &str = "You are playing Magic: The Gathering on a rules engine. Start with new_game, then alternate get_decision (or read the decision returned by act) and act. Every option listed is legal and nothing else is; the opponent's turns are played for you between your decisions. Use get_state for the board, card_info for a card's text, and get_log for what happened. For a match, give new_game best_of: 3 (or 5). One game_id then covers every game: when a game ends you are asked how to sideboard (answer with the sideboard tool, or with act one card at a time) and, if you lost it, whether to play or draw first, and the next game starts by itself. Keep answering until a decision says the match is over.";

/// The notice the Fan Content Policy asks for (README, design §10).
const NOTICE: &str = "A rules engine for Magic: The Gathering. Antikythera is unofficial Fan Content permitted under the Fan Content Policy. Not approved/endorsed by Wizards. Portions of the materials used are property of Wizards of the Coast. ©Wizards of the Coast LLC.";

#[tool_handler(router = self.tool_router)]
impl rmcp::ServerHandler for MtgServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(
                Implementation::new("antikythera", env!("CARGO_PKG_VERSION"))
                    .with_description(NOTICE),
            )
            .with_instructions(INSTRUCTIONS)
    }

    // Not an `async fn`: the macro's version is one without an `.await`,
    // which the pedantic lints flag, and attributes on this impl do not
    // survive the macro.
    fn list_tools(
        &self,
        _request: Option<rmcp::model::PaginatedRequestParams>,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> impl std::future::Future<Output = Result<rmcp::model::ListToolsResult, ErrorData>> + Send
    {
        let cache_hints = context
            .protocol_version()
            .is_some_and(|v| v >= rmcp::model::ProtocolVersion::V_2026_07_28);
        std::future::ready(Ok(rmcp::model::ListToolsResult {
            result_type: Some(rmcp::model::ResultType::COMPLETE),
            tools: self.tool_router.list_all(),
            meta: None,
            next_cursor: None,
            ttl_ms: cache_hints.then_some(0),
            cache_scope: cache_hints.then_some(rmcp::model::CacheScope::Public),
        }))
    }
}
