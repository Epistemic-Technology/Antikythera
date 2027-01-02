//! Game review (design §9.4): a directory of game and match records with a
//! SQLite index over their metadata ([`Store`]), and step snapshots
//! produced by re-simulating a game's record, which is deterministic, so
//! nothing but the record is stored ([`play_back`]).

#![allow(clippy::doc_markdown)] // SQLite, axum

pub mod matches;
pub mod server;
mod store;

pub use store::{GameMeta, Record, Store, Unread};

use std::collections::{BTreeMap, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};

use antikythera_core::ENGINE_VERSION;
use antikythera_core::card::{CardDef, CardPool, CardRef, Supertype, SupertypeSet, TypeSet};
use antikythera_core::decision::StepResult;
use antikythera_core::engine::Engine;
use antikythera_core::ids::PlayerId;
use antikythera_core::mana::ManaPool;
use antikythera_core::record::{DecisionNote, GameRecord};
use antikythera_core::state::{GameResult, GameState, ObjKind, Target, Zone};
use antikythera_core::view::ObjectView;
use anyhow::{Context, Result, bail};
use serde::Serialize;

fn result_text(r: Option<GameResult>) -> String {
    match r {
        Some(GameResult::Win { winner }) => format!("P{}", winner.0 + 1),
        Some(GameResult::Draw) => "draw".to_string(),
        None => "unfinished".to_string(),
    }
}

/// A card definition as the page shows it: what is printed on the card.
#[derive(Clone, Debug, Serialize)]
pub struct CardInfo {
    pub name: String,
    pub cost: String,
    pub type_line: String,
    pub pt: Option<String>,
    pub loyalty: u32,
    pub text: String,
    /// A token or emblem definition, which has no Oracle page.
    pub token: bool,
    /// The card's other faces, as keys of the same table.
    pub faces: Vec<u32>,
}

/// One object at one step: its card (a key of [`Replay::cards`]) and what
/// is true of it now. Other objects are named by their `#n` labels.
#[derive(Clone, Debug, Serialize)]
pub struct Obj {
    pub id: String,
    pub card: u32,
    pub name: String,
    /// `card`, `token`, `emblem`, or `ability`.
    pub kind: &'static str,
    pub controller: u8,
    pub owner: u8,
    /// The current type line, when it differs from the printed one.
    pub type_line: Option<String>,
    /// Current power and toughness, for a creature on the battlefield.
    pub pt: Option<(i32, i32)>,
    pub damage: u32,
    pub tapped: bool,
    pub sick: bool,
    pub counters: Vec<(String, u32)>,
    pub keywords: Vec<String>,
    pub attacking: Option<String>,
    pub blocking: Option<String>,
    pub attached_to: Option<String>,
    pub targets: Vec<String>,
    /// The card under a face-down permanent, when the reviewer may see it.
    pub face_down: Option<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Seat {
    pub life: i32,
    pub library: usize,
    pub hand_count: usize,
    pub hand: Vec<Obj>,
    pub graveyard: Vec<Obj>,
    pub exile: Vec<Obj>,
    /// Mana in the pool, as cost symbols (`{R}{R}{C}`).
    pub mana: String,
    pub lands_played: u32,
    pub lost: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Board {
    pub players: Vec<Seat>,
    pub battlefield: Vec<Obj>,
    /// Top first.
    pub stack: Vec<Obj>,
    /// Emblems.
    pub command: Vec<Obj>,
}

/// What a reviewer sees at one step: the decision taken from this state
/// and the state itself, with both hands: a reviewer sees everything.
#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub index: usize,
    pub turn: u32,
    pub step: String,
    pub active_player: u8,
    pub priority: u8,
    /// The decision at this point, if the game is still running.
    pub decision: Option<SnapshotDecision>,
    /// Events that led to this state (since the previous snapshot).
    pub events: Vec<String>,
    pub board: Board,
    /// The board as text for seat 1 (the §9.2 rendering a model is given).
    pub text: String,
    pub over: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SnapshotDecision {
    pub player: u8,
    pub kind: String,
    /// The decision in words (`Decision::question`).
    pub question: String,
    pub options: Vec<String>,
    /// The option the record took here (none at the last snapshot).
    pub chosen: Option<u32>,
    /// What the model said and spent on this decision, if it was a model's.
    pub note: Option<DecisionNote>,
}

/// Whether a replay is the recorded game, and how far.
#[derive(Clone, Debug, Serialize)]
pub struct Check {
    /// The steps are the recorded game's: the same build made the record
    /// or its trace agrees at every decision, and the replay ends as
    /// recorded.
    pub ok: bool,
    /// The engine version that made the record, and the one replaying it.
    pub recorded_by: String,
    pub engine: String,
    /// What else says another build made the record, `aky replay`'s words.
    pub mismatches: Vec<String>,
    /// Whether the record has a trace to compare each decision with.
    pub traced: bool,
    /// How the replay is not the recorded game, where that is known.
    pub problem: Option<String>,
    /// The last step shown, if the record goes on after it.
    pub stops_at: Option<usize>,
}

/// A game's record played back: one snapshot per step, and every card
/// they name. `kind` says what the steps are, so the page can pick a view
/// for them; a game is the only kind so far.
#[derive(Clone, Debug, Serialize)]
pub struct Replay {
    pub kind: &'static str,
    pub check: Check,
    pub cards: BTreeMap<u32, CardInfo>,
    pub steps: Vec<Snapshot>,
}

fn type_line<'a>(
    supertypes: SupertypeSet,
    types: TypeSet,
    subtypes: impl Iterator<Item = &'a str>,
) -> String {
    let mut words: Vec<String> = [
        Supertype::Basic,
        Supertype::Legendary,
        Supertype::Snow,
        Supertype::World,
    ]
    .into_iter()
    .filter(|st| supertypes.contains(*st))
    .map(|st| format!("{st:?}"))
    .collect();
    words.extend(types.iter().map(|t| format!("{t:?}")));
    let mut line = words.join(" ");
    let subs: Vec<&str> = subtypes.collect();
    if !subs.is_empty() {
        line.push_str(" — ");
        line.push_str(&subs.join(" "));
    }
    line
}

fn printed_type_line(def: &CardDef) -> String {
    type_line(
        def.supertypes,
        def.types,
        def.subtypes.iter().map(String::as_str),
    )
}

fn card_info(def: &CardDef) -> CardInfo {
    CardInfo {
        name: def.name.clone(),
        cost: def.mana_cost.to_string(),
        type_line: printed_type_line(def),
        pt: match (def.power, def.toughness) {
            (Some(p), Some(t)) => Some(format!("{p}/{t}")),
            _ => None,
        },
        loyalty: def.loyalty,
        text: def.oracle_text.clone(),
        token: def.token || def.emblem,
        faces: def.faces.iter().map(|f| f.0).collect(),
    }
}

fn target_label(t: Target) -> String {
    match t {
        Target::Player(p) => format!("P{}", p.0 + 1),
        Target::Object(id) => GameState::label(id),
    }
}

fn mana_text(pool: &ManaPool) -> String {
    let mut s = String::new();
    for (letter, n) in "WUBRG".chars().zip(pool.colored) {
        for _ in 0..n {
            s.push('{');
            s.push(letter);
            s.push('}');
        }
    }
    for _ in 0..pool.colorless {
        s.push_str("{C}");
    }
    s
}

/// One object as the reviewer sees it: what the seat's view shows of it,
/// plus the counters, keywords, and attachment the view leaves out.
fn obj(state: &GameState, v: &ObjectView) -> Obj {
    let mut out = Obj {
        id: GameState::label(v.id),
        card: v.def.0,
        name: v.name.clone(),
        kind: "card",
        controller: v.controller.0,
        owner: v.controller.0,
        type_line: None,
        pt: None,
        damage: v.damage,
        tapped: v.tapped,
        sick: v.summoning_sick,
        counters: Vec::new(),
        keywords: Vec::new(),
        attacking: v.attacking.map(target_label),
        blocking: v.blocking.map(GameState::label),
        attached_to: None,
        targets: v.targets.iter().copied().map(target_label).collect(),
        face_down: v.face_down_card.map(|c| c.0),
    };
    let Some(o) = state.objects.get(v.id) else {
        return out;
    };
    // A card the view hides (exiled face down) keeps only its place.
    if o.def != v.def {
        return out;
    }
    out.kind = match o.kind {
        ObjKind::Card => "card",
        ObjKind::Token => "token",
        ObjKind::Emblem => "emblem",
        ObjKind::Ability => "ability",
    };
    out.owner = o.owner.0;
    if o.zone != Zone::Battlefield {
        return out;
    }
    out.counters = o
        .counters
        .iter()
        .map(|(kind, n)| (kind.name().to_string(), *n))
        .collect();
    out.attached_to = o.attached_to.map(GameState::label);
    if let Some(c) = state.characteristics(v.id) {
        if c.is_creature() {
            out.pt = Some((c.power(), c.toughness()));
        }
        out.keywords = c.keywords.iter().map(|k| k.name().to_string()).collect();
        let now = type_line(
            c.supertypes,
            c.types,
            c.subtypes.iter().map(|s| state.pool.subtype_name(*s)),
        );
        if now != printed_type_line(state.pool.get(v.def)) {
            out.type_line = Some(now);
        }
    }
    out
}

fn board(state: &GameState) -> Board {
    let view = state.observe(PlayerId(0));
    // A view holds its own seat's hand; the other hand is in the other's.
    let other = state.observe(PlayerId(1));
    let objs = |list: &[ObjectView]| list.iter().map(|v| obj(state, v)).collect::<Vec<_>>();
    let players = view
        .players
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let hand = p
                .hand
                .as_ref()
                .or_else(|| other.players.get(i).and_then(|o| o.hand.as_ref()));
            let mut mana = mana_text(&p.mana_pool);
            if p.restricted_mana.total() > 0 {
                mana.push_str(" restricted ");
                mana.push_str(&mana_text(&p.restricted_mana));
            }
            Seat {
                life: p.life,
                library: p.library_count,
                hand_count: p.hand_count,
                hand: hand.map(|h| objs(h)).unwrap_or_default(),
                graveyard: objs(&p.graveyard),
                exile: objs(&p.exile),
                mana,
                lands_played: p.lands_played_this_turn,
                lost: p.lost,
            }
        })
        .collect();
    let command = state
        .emblems
        .iter()
        .filter_map(|id| {
            let o = state.objects.get(*id)?;
            Some(Obj {
                id: GameState::label(*id),
                card: o.def.0,
                name: state.name_of(*id).to_string(),
                kind: "emblem",
                controller: o.controller.0,
                owner: o.owner.0,
                type_line: None,
                pt: None,
                damage: 0,
                tapped: false,
                sick: false,
                counters: Vec::new(),
                keywords: Vec::new(),
                attacking: None,
                blocking: None,
                attached_to: None,
                targets: Vec::new(),
                face_down: None,
            })
        })
        .collect();
    let mut stack = objs(&view.stack);
    stack.reverse();
    Board {
        players,
        battlefield: objs(&view.battlefield),
        stack,
        command,
    }
}

fn snapshot(
    engine: &Engine,
    index: usize,
    chosen: Option<u32>,
    note: Option<&DecisionNote>,
    cursor: &mut usize,
) -> Snapshot {
    let state = engine.state();
    let viewer = PlayerId(0);
    let events: Vec<String> = state.log[*cursor..]
        .iter()
        .filter_map(|e| antikythera_core::event_text::describe(state, e, viewer))
        .collect();
    *cursor = state.log.len();
    let (decision, over) = match engine.current() {
        StepResult::Decision(d) => (
            Some(SnapshotDecision {
                player: d.player.0,
                kind: format!("{:?}", d.kind),
                question: d.question(state),
                options: d.describe_options(state),
                chosen,
                note: note.cloned(),
            }),
            None,
        ),
        StepResult::Over(r) => (None, Some(result_text(Some(*r)))),
    };
    Snapshot {
        index,
        turn: state.turn_number,
        step: format!("{:?}", state.step),
        active_player: state.active_player.0,
        priority: state.priority.0,
        decision,
        events,
        board: board(state),
        text: state.describe(viewer),
        over,
    }
}

/// Every card the snapshots name, and those cards' other faces.
fn card_table(pool: &CardPool, steps: &[Snapshot]) -> BTreeMap<u32, CardInfo> {
    let mut todo: Vec<u32> = Vec::new();
    for s in steps {
        let b = &s.board;
        let seats = b
            .players
            .iter()
            .flat_map(|p| p.hand.iter().chain(&p.graveyard).chain(&p.exile));
        for o in seats
            .chain(&b.battlefield)
            .chain(&b.stack)
            .chain(&b.command)
        {
            todo.push(o.card);
            todo.extend(o.face_down);
        }
    }
    let mut cards = BTreeMap::new();
    while let Some(n) = todo.pop() {
        if cards.contains_key(&n) {
            continue;
        }
        let info = card_info(pool.get(CardRef(n)));
        todo.extend(&info.faces);
        cards.insert(n, info);
    }
    cards
}

/// The engine at a record's first decision. A puzzle of the benchmark
/// starts from a scenario's position, which its record carries as a label.
fn start(pool: &Arc<CardPool>, rec: &GameRecord) -> Result<Engine> {
    if let Some(text) = puzzle_position(rec) {
        let scenarios = antikythera_scenario::parse(text)
            .map_err(|e| anyhow::anyhow!("the puzzle's position can't be read: {e}"))?;
        let first = scenarios
            .first()
            .context("the puzzle's position is missing")?;
        return antikythera_scenario::start_engine(pool, first)
            .map_err(|e| anyhow::anyhow!("the puzzle's position can't be set up: {e:?}"));
    }
    if rec.decks.iter().all(Vec::is_empty) {
        bail!("the record has no decks and no starting position (an old puzzle record)");
    }
    let config = rec
        .config(pool, true)
        .context("the record names a card not in the corpus")?;
    let mut engine = Engine::new(pool.clone(), &config);
    for p in 0..2u8 {
        if rec.by_hand & (1 << p) != 0 {
            engine.set_pay_by_hand(PlayerId(p), true);
        }
    }
    Ok(engine)
}

fn puzzle_position(rec: &GameRecord) -> Option<&str> {
    let (_, text) = rec.meta.iter().find(|(k, _)| k == "position")?;
    Some(text)
}

/// What the record's own check says (`GameRecord::replay_verified`): the
/// problem in words, and the number of steps before it. `None` where that
/// check does not apply: a puzzle, or a replay that panics, which the
/// playback itself finds.
fn verify(pool: &Arc<CardPool>, rec: &GameRecord) -> Option<(Option<String>, usize)> {
    if puzzle_position(rec).is_some() {
        return None;
    }
    let checked = catch_unwind(AssertUnwindSafe(|| rec.replay_verified(pool.clone(), true)));
    let v = checked.ok()?.ok()?;
    if v.reproduced() {
        return Some((None, rec.actions.len()));
    }
    let mut problem = String::new();
    if v.applied < v.actions {
        problem = format!("action {} rejected on replay\n", v.applied);
    }
    if let Some(d) = &v.divergence {
        problem.push_str(&d.to_string());
    } else if v.applied == v.actions {
        problem.push_str("the replay ends differently:");
        for m in &v.end {
            problem.push_str("\n  ");
            problem.push_str(&m.to_string());
        }
    }
    let steps = v.divergence.map_or(v.applied, |d| d.index);
    Some((Some(problem), steps.min(v.applied)))
}

/// Re-simulate a game's record into one snapshot per recorded action plus
/// the final state, and check that it is the recorded game. Where it stops
/// being that game the steps end: the last snapshot is then the state
/// there, with the decision this build asks. The caller decides what to do
/// with a replay whose [`Check`] is not `ok`.
pub fn play_back(pool: &Arc<CardPool>, rec: &GameRecord) -> Result<Replay> {
    let mut engine = start(pool, rec)?;
    let verified = verify(pool, rec);
    let traced = verified.is_some() && rec.trace.is_some();
    let (mut problem, shown) = verified.unwrap_or((None, rec.actions.len()));
    let notes: HashMap<usize, &DecisionNote> = rec.notes.iter().map(|n| (n.action, n)).collect();
    let mut steps = Vec::with_capacity(shown + 1);
    let mut cursor = 0usize;
    let mut done = 0;
    for (i, a) in rec.actions.iter().enumerate().take(shown) {
        let note = notes.get(&i).copied();
        steps.push(snapshot(&engine, i, Some(*a), note, &mut cursor));
        // The record of a game that panicked ends with the action that did.
        match catch_unwind(AssertUnwindSafe(|| engine.step(*a).map(|_| ()))) {
            Ok(Ok(())) => done = i + 1,
            Ok(Err(e)) => {
                problem = Some(format!("action {i} rejected on replay: {e}"));
                break;
            }
            Err(_) => {
                problem = Some(format!("the engine fails (a panic) at action {i}"));
                break;
            }
        }
    }
    if done == shown {
        steps.push(snapshot(&engine, shown, None, None, &mut cursor));
        let state = engine.state();
        if problem.is_none() && (state.result != rec.result || state.turn_number != rec.turns) {
            problem = Some(format!(
                "the replay ends differently: recorded {} on turn {}, now {} on turn {}",
                result_text(rec.result),
                rec.turns,
                result_text(state.result),
                state.turn_number
            ));
        }
    }
    let mismatches: Vec<String> = rec
        .compatibility(pool)
        .iter()
        .map(ToString::to_string)
        .collect();
    Ok(Replay {
        kind: "game",
        check: Check {
            ok: problem.is_none() && (mismatches.is_empty() || traced),
            recorded_by: rec.engine_version.clone(),
            engine: ENGINE_VERSION.to_string(),
            mismatches,
            traced,
            problem,
            stops_at: (done < rec.actions.len()).then(|| steps.len() - 1),
        },
        cards: card_table(pool, &steps),
        steps,
    })
}

/// [`play_back`], with a replay that is not the recorded game as an error.
pub fn replay(pool: &Arc<CardPool>, rec: &GameRecord) -> Result<Replay> {
    let played = play_back(pool, rec)?;
    if !played.check.ok {
        bail!("{}", played.check.why());
    }
    Ok(played)
}

impl Check {
    /// Why the replay is not to be taken for the recorded game.
    pub fn why(&self) -> String {
        let mut lines = Vec::new();
        if !self.mismatches.is_empty() {
            lines.push("another build made the record:".to_string());
            lines.extend(self.mismatches.iter().map(|m| format!("  {m}")));
            if self.problem.is_none() && !self.traced {
                lines.push("nothing in it tells whether this is the same game".to_string());
            }
        }
        lines.extend(self.problem.clone());
        lines.join("\n")
    }
}

/// How many replays a server keeps.
const CACHED: usize = 16;

type Kept = ((String, usize), Arc<Replay>);

/// The replays last asked for, each by a record's id and, for a match, the
/// game's number.
#[derive(Default)]
pub struct ReplayCache {
    /// The last used is last.
    inner: Mutex<Vec<Kept>>,
}

impl ReplayCache {
    pub fn get_or_build(
        &self,
        id: &str,
        build: impl FnOnce() -> Result<Replay>,
    ) -> Result<Arc<Replay>> {
        self.game_or_build(id, 0, build)
    }

    /// Game `game` of the match `id`; 0 for a record that is one game.
    pub fn game_or_build(
        &self,
        id: &str,
        game: usize,
        build: impl FnOnce() -> Result<Replay>,
    ) -> Result<Arc<Replay>> {
        let find = |kept: &mut Vec<Kept>| {
            let at = kept.iter().position(|(k, _)| k.0 == id && k.1 == game)?;
            let entry = kept.remove(at);
            let found = entry.1.clone();
            kept.push(entry);
            Some(found)
        };
        if let Some(v) = find(&mut self.inner.lock().expect("cache")) {
            return Ok(v);
        }
        let v = Arc::new(build()?);
        let mut kept = self.inner.lock().expect("cache");
        kept.retain(|(k, _)| k.0 != id || k.1 != game);
        if kept.len() >= CACHED {
            kept.remove(0);
        }
        kept.push(((id.to_string(), game), v.clone()));
        Ok(v)
    }

    /// Forget a record whose file changed.
    pub fn forget(&self, id: &str) {
        self.inner.lock().expect("cache").retain(|(k, _)| k.0 != id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_indexes_and_snapshots_replay() {
        let pool = Arc::new(antikythera_dsl::builtin_pool());
        let decks = [
            antikythera_sim::decks::by_name(&pool, "mono-red").unwrap(),
            antikythera_sim::decks::by_name(&pool, "mono-green").unwrap(),
        ];
        let config = antikythera_core::engine::GameConfig {
            decks: decks.to_vec(),
            starting_life: 20,
            seed: 3,
            logging: false,
            sideboards: Vec::new(),
            starting_player: None,
        };
        let mut agents: [Box<dyn antikythera_agents::Agent>; 2] = [
            antikythera_agents::by_name("random", 1).unwrap(),
            antikythera_agents::by_name("greedy", 2).unwrap(),
        ];
        let (_, mut rec) = antikythera_sim::play(&pool, &config, &mut agents);
        let dir =
            std::env::temp_dir().join(format!("antikythera-review-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::open(&dir).unwrap();
        rec.meta
            .push(("deck_a".to_string(), "mono-red".to_string()));
        let meta = store.add("g1", &rec).unwrap();
        assert_eq!(meta.deck_a, "mono-red");
        assert_eq!(store.list("", 10).unwrap().len(), 1);
        assert_eq!(store.list("mono-red", 10).unwrap().len(), 1);
        assert_eq!(store.list("nothing", 10).unwrap().len(), 0);
        let (_, again) = store.get("g1").unwrap().unwrap();
        let Record::Game(again) = again else {
            panic!("a game's record")
        };
        assert_eq!(again.actions, rec.actions);
        let played = replay(&pool, &rec).unwrap();
        let snaps = &played.steps;
        assert_eq!(snaps.len(), rec.actions.len() + 1);
        assert!(snaps.last().unwrap().over.is_some());
        assert_eq!(
            snaps[0].decision.as_ref().unwrap().chosen,
            Some(rec.actions[0])
        );
        // Both hands are visible to a reviewer.
        assert_eq!(snaps[0].board.players[1].hand.len(), 7);
        // Every card on the board is in the table, with its printed text.
        let hand = &snaps[0].board.players[0].hand;
        assert!(hand.iter().all(|o| played.cards.contains_key(&o.card)));
        assert!(
            played
                .cards
                .values()
                .any(|c| c.name == "Mountain" && c.type_line == "Basic Land — Mountain")
        );
        assert!(played.cards.values().any(|c| c.cost.contains("{R}")));
        // A file dropped into the store is picked up, and one removed is dropped.
        std::fs::copy(dir.join("g1.json"), dir.join("g2.json")).unwrap();
        assert_eq!(store.refresh().unwrap(), vec!["g2".to_string()]);
        std::fs::remove_file(dir.join("g1.json")).unwrap();
        assert_eq!(store.refresh().unwrap(), vec!["g1".to_string()]);
        assert_eq!(store.list("", 10).unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
