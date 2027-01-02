//! Drives the engine through a parsed scenario (design §7.1). Scripted
//! actions fail loudly when they are not among the legal options; unscripted
//! decisions pass or take the first option.

mod pay;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use antikythera_core::card::CardPool;
use antikythera_core::card::{
    AbilityDef, AbilityId, CardRef, CardType, CounterKind, Keyword, Supertype,
};
use antikythera_core::decision::{
    Choice, ChoiceId, Decision, DecisionKind, GRANTED_PROTOTYPED, StepResult,
};
use antikythera_core::engine::{Engine, PlayerSetup, Setup, SetupPermanent};
use antikythera_core::event::Event;
use antikythera_core::ids::{ObjId, PlayerId};
use antikythera_core::state::{AltCast, GameResult, GameState, ObjKind, Target, Zone};
use antikythera_core::turn::Step;

use crate::ast::{
    Action, Assertion, BY_TEXT, ObjRef, Pick, Position, Queued, RespondTo, Response, RunTarget,
    Scenario, ScriptedAction, Statement, TargetRef, expand_auto, player_name, step_name,
};

/// Safety valve against scenarios that never end.
pub const MAX_DECISIONS: u32 = 20_000;

/// Library given to a player whose scenario does not specify one, so that
/// draws succeed. Forty cards covers any plausible scenario length.
pub const DEFAULT_LIBRARY: (&str, usize) = ("Plains", 40);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// Line of the statement that failed, or of the scenario header.
    pub line: usize,
    pub message: String,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

#[derive(Clone, Debug)]
pub struct Report {
    pub name: String,
    pub line: usize,
    pub skipped: Option<String>,
    pub failure: Option<Failure>,
    /// Event log of the game, for diagnosis.
    pub log: Vec<Event>,
    pub decisions: u32,
}

impl Report {
    pub fn passed(&self) -> bool {
        self.failure.is_none() && self.skipped.is_none()
    }
}

type Res<T> = Result<T, Failure>;

/// Whether every priority decision of every scenario is checked for
/// legality consistency (`Engine::legality_disagreements`); off unless
/// `check_legality` turns it on.
static LEGALITY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Turn the legality check on or off for scenarios run from now on
/// (`aky scenario --legality`). A scenario with a disagreement fails,
/// naming each one; it is several times slower.
pub fn check_legality(on: bool) {
    LEGALITY.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// How `XMage` names a permanent or card that must be a copy.
const ONLY_COPY: &str = "[only copy]";
/// The same for the one that isn't.
const NO_COPY: &str = "[no copy]";

/// An ability's text as `can_activate ability` and `activate ability`
/// compare it: lowercase, its source's name and "this creature" as `~`,
/// without an ability word.
fn plain_ability(text: &str, source: &str) -> String {
    let mut t = text
        .to_lowercase()
        .replace('\u{2212}', "-")
        .replace("&mdash;", "\u{2014}")
        .replace("<i>", "")
        .replace("</i>", "")
        .replace("{this}", "~");
    let source = source.to_lowercase();
    for name in [source.as_str(), source.split(',').next().unwrap_or("")] {
        if !name.is_empty() {
            t = t.replace(name, "~");
        }
    }
    for kind in [
        "creature",
        "artifact",
        "land",
        "enchantment",
        "permanent",
        "equipment",
        "vehicle",
        "aura",
        "planeswalker",
        "token",
        "card",
    ] {
        t = t.replace(&format!("this {kind}"), "~");
    }
    match t.split_once(" \u{2014} ") {
        Some((word, rest)) if !word.contains([':', '{']) => rest.to_string(),
        _ => t,
    }
}

/// `ability N`: the `n`th activated ability `id` has. One it has only at a
/// level, a station level or max speed keeps its printed place, so that
/// "ability 3" is the same ability at every level.
fn nth_activated(st: &GameState, id: ObjId, n: usize) -> Option<AbilityId> {
    activated_places(st, id).get(n - 1).copied().flatten()
}

/// The activated abilities of `id` in the places `nth_activated` counts,
/// `None` for one it hasn't now.
fn activated_places(st: &GameState, id: ObjId) -> Vec<Option<AbilityId>> {
    let activated = |a: &AbilityId| matches!(st.pool.ability(*a), AbilityDef::Activated(_));
    let mut has: Vec<AbilityId> = st.characteristics(id).map_or_else(Vec::new, |now| {
        now.abilities.iter().copied().filter(activated).collect()
    });
    let printed = &st.pool.get(st.objects[id].def).ability_ids;
    let own = |a: &AbilityId| st.pool.ability(*a).self_grant().filter(activated);
    if !printed.iter().any(|a| own(a).is_some()) {
        return has.into_iter().map(Some).collect();
    }
    let mut places: Vec<Option<AbilityId>> = Vec::new();
    for a in printed {
        let Some(a) = own(a).or(Some(*a).filter(activated)) else {
            continue;
        };
        let at = has.iter().position(|x| *x == a);
        places.push(at.map(|i| has.remove(i)));
    }
    places.extend(has.into_iter().map(Some));
    places
}

fn fail<T>(line: usize, message: impl Into<String>) -> Res<T> {
    Err(Failure {
        line,
        message: message.into(),
    })
}

/// Run one scenario against the pool.
pub fn run(pool: &Arc<CardPool>, sc: &Scenario) -> Report {
    if let Some(reason) = &sc.skip {
        return Report {
            name: sc.name.clone(),
            line: sc.line,
            skipped: Some(reason.clone()),
            failure: None,
            log: Vec::new(),
            decisions: 0,
        };
    }
    let mut runner = match Runner::new(pool, sc) {
        Ok(r) => r,
        Err(failure) => {
            return Report {
                name: sc.name.clone(),
                line: sc.line,
                skipped: None,
                failure: Some(failure),
                log: Vec::new(),
                decisions: 0,
            };
        }
    };
    let outcome = catch_unwind(AssertUnwindSafe(|| runner.execute(sc)));
    let failure = match outcome {
        Ok(Ok(())) => None,
        Ok(Err(f)) => Some(f),
        Err(payload) => {
            let message = payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_string()))
                .unwrap_or_else(|| "non-string panic".to_string());
            Some(Failure {
                line: sc.line,
                message: format!("engine panicked: {message}"),
            })
        }
    };
    let failure = failure.or_else(|| {
        (!runner.disagreements.is_empty()).then(|| Failure {
            line: sc.line,
            message: format!("legality: {}", runner.disagreements.join("; ")),
        })
    });
    Report {
        name: sc.name.clone(),
        line: sc.line,
        skipped: None,
        failure,
        log: runner.engine.state().log.clone(),
        decisions: runner.decisions,
    }
}

/// What a fired `scry`/`surveil` line says of the order of its piles
/// (`in order`, `top "X", "Y"`).
#[derive(Clone)]
struct ScryScript {
    line: usize,
    /// The cards going to the bottom in their order; empty, as they are.
    bottom: Vec<String>,
    /// The cards kept, from the top down; those not named after them.
    top: Vec<String>,
    /// More cards than one decision lists: the kept ones are ordered a
    /// card at a time (`ChooseCard`).
    each: bool,
}

/// Whether `want` names a card called `name`: its name or, for a double-
/// faced one, its front face's, the only name it has in most zones (CR
/// 712.8a). A later half of a split card isn't enough: it is what a cast of
/// the card is asked next.
fn is_card_name(name: &str, want: &str) -> bool {
    name.eq_ignore_ascii_case(want)
        || name
            .split_once(" // ")
            .is_some_and(|(front, _)| front.eq_ignore_ascii_case(want))
}

/// The option whose label is `want` (`Decision::labels`): a card the
/// resolution itself moved is an object the state shown doesn't have yet,
/// and only its label names it.
fn label_named(d: &Decision, want: &str) -> Option<usize> {
    let exact = d.labels.iter().position(|l| l.eq_ignore_ascii_case(want));
    exact.or_else(|| d.labels.iter().position(|l| is_card_name(l, want)))
}

/// The alternative cost a `cast` line scripts, in the words the option that
/// casts the spell so ends with (`Choice::describe`).
fn way_words(a: &Action) -> Option<&'static str> {
    let Action::Cast {
        face_down,
        evoked,
        dashed,
        warped,
        sneaked,
        webslung,
        impending,
        alternative,
        bestowed,
        mutated,
        overloaded,
        awakened,
        ..
    } = a
    else {
        return None;
    };
    [
        (*face_down, "face down"),
        (*evoked, "for its evoke cost"),
        (*dashed, "for its dash cost"),
        (*warped, "for its warp cost"),
        (*sneaked, "for its sneak cost"),
        (*webslung, "for its web-slinging cost"),
        (*impending, "for its impending cost"),
        (*alternative, "for its alternative cost"),
        (*bestowed, "for its bestow cost"),
        (*mutated, "for its mutate cost"),
        (*overloaded, "for its overload cost"),
        (*awakened, "for its awaken cost"),
    ]
    .into_iter()
    .find_map(|(is, words)| is.then_some(words))
}

/// Whether a scripted target names a player or an object.
fn is_named(t: &TargetRef) -> bool {
    !matches!(t, TargetRef::Auto | TargetRef::None)
}

/// What an `illegal` cast or activation line scripts besides its targets.
#[derive(Clone, Copy, Default)]
struct ScriptedChoices<'a> {
    /// `mode N` (1-based).
    mode: Option<usize>,
    x: Option<u32>,
    /// `kicked`, or the gift promised.
    promised: bool,
    /// `kicked`: the optional cost must be asked for, or the line is
    /// refused.
    kicked: bool,
    other_cost: bool,
    /// The names after `sacrificing` and `discarding`.
    sacrifice: Option<&'a str>,
    discard: Option<&'a str>,
}

#[allow(clippy::struct_excessive_bools)] // one flag per scripted cost choice
struct Runner {
    engine: Engine,
    /// With the legality check on: what it found, each once.
    disagreements: Vec<String>,
    actions: Vec<ScriptedAction>,
    fired: Vec<bool>,
    /// The special actions (`unmorph`) passed over for a line above them.
    held: std::collections::HashSet<usize>,
    /// A scry or surveil of more cards than one decision lists asks a card
    /// at a time: the scripted line answering it and how many of its cards
    /// have gone down.
    down_progress: Option<(usize, usize)>,
    /// The orders the `scry`/`surveil` line last answered gives its
    /// piles, for the ordering decisions that follow it.
    scry_script: Option<ScryScript>,
    decisions: u32,
    /// Targets still to be chosen for the spell being cast.
    pending_targets: Option<Vec<TargetRef>>,
    /// Of `pending_targets` from a `cast` or `activate` line: that line,
    /// and the place of the first target not asked for yet
    /// (`check_target_asked`).
    targets_asked: Option<(usize, usize)>,
    /// Targets of further spells an effect will cast as it finishes,
    /// accepted while an earlier one's are still pending ("You may cast
    /// the copies", Infinite Diversity): each taken in turn once
    /// `pending_targets` is used up.
    queued_targets: std::collections::VecDeque<Vec<TargetRef>>,
    /// The `trigger` line supplying `pending_targets` is `illegal`: its
    /// target must be refused.
    pending_illegal: bool,
    /// With `pending_illegal`, a later legal `trigger` line of the same
    /// source at the same point: once the refusal is checked, it supplies
    /// the ability's targets (`illegal trigger "X" targeting "Y"` then
    /// `trigger "X" targeting "Z"`).
    legal_after_illegal: Option<usize>,
    /// The scripted mode of the modal spell being cast (1-based).
    pending_mode: Option<usize>,
    /// The scripted X, sacrifice, and discard of the spell being cast.
    pending_x: Option<u32>,
    /// The place the last `loop N at K` line of an opponent names.
    loop_place: usize,
    /// `x N multikicked M`: the multikicker count, asked apart from X.
    pending_kicks: Option<u32>,
    pending_sacrifice: Option<String>,
    pending_discard: Option<String>,
    /// Whether the spell being cast is scripted `kicked`.
    pending_kicked: bool,
    /// The `cast` lines taken since the last priority decision, and
    /// whether for a spell an effect casts (`check_modifiers`).
    cast_lines: Vec<(usize, bool)>,
    /// `paying_life N` on the cast being made (CR 601.2b).
    pending_life: Option<u32>,
    /// While `pending_life` waits to be asked for: who pays it, and their
    /// life total before the cast or activation.
    life_before: Option<(PlayerId, i32)>,
    /// `conspired` on the cast being made (CR 702.78a).
    pending_conspired: bool,
    /// `other_cost` on the cast being made.
    pending_other_cost: bool,
    /// The alternative cost scripted for the spell an effect is about to
    /// cast (`way_words`), and its line: the way asked for next.
    pending_way: Option<(usize, &'static str)>,
    /// Cards still to splice onto the spell being cast (`splicing`).
    pending_splice: Vec<String>,
    /// `splicing` cards scripted `illegal`: they must not be offered.
    refused_splice: Vec<String>,
    /// The ability whose scripted targets have all been chosen.
    targets_done: Option<ObjId>,
    /// The scripted division (`dividing 2, 1`) of the spell being cast
    /// (CR 601.2d).
    pending_division: Vec<u32>,
    /// The `pay with` line being carried out.
    paying: Option<pay::Paying>,
    /// Attackers still to be added in an incremental declaration.
    attack_queue: Option<Vec<ObjId>>,
    /// Scripted `at` targets for attackers (CR 508.1a).
    attack_targets: Vec<(ObjId, TargetRef, bool)>,
    /// Under `lenient combat`, the attackers scripted with no `at`.
    plain_attackers: Vec<ObjId>,
    /// Blocks still to be added in an incremental declaration.
    block_queue: Option<Vec<(ObjId, ObjId)>>,
    /// Each player's queued answers (`answer A: ...`), with their lines.
    answers: [std::collections::VecDeque<(usize, Queued)>; 2],
    /// Each player's queued targets (`target A: ...`), with their lines.
    queued: [std::collections::VecDeque<(usize, TargetRef)>; 2],
    /// Decisions each player met that the front of a non-empty queue could
    /// not answer, for the message when the queue is left over.
    passed_over: [Vec<String>; 2],
    /// For each player's answer and target queue: its length when its
    /// front entry came to the front, and the event log's length then.
    front_since: [((usize, usize), (usize, usize)); 2],
    /// The event log's length at the last decision.
    log_at_decision: usize,
    /// For each `wait one` under way, the stack's size when it began.
    wait_from: std::collections::HashMap<usize, usize>,
    /// `lenient combat`.
    lenient_combat: bool,
    /// Where the scenario began.
    began: Position,
    /// `lenient targets`.
    lenient_targets: bool,
    /// `lenient targets own`.
    lenient_own: bool,
    /// The spell or ability the last target was asked for.
    targeting: Option<ObjId>,
    /// The last decision of each player was a pick a queued name made: once
    /// the names run out, "any number" stops there.
    picking: [bool; 2],
}

/// The card a definition set up by one face's name belongs to: a double-
/// faced card's front for its back (CR 712.8a), a Room for one of its doors
/// (CR 709.5), a flip card for its flipped half (CR 710.4). Any other
/// definition is its own card.
fn whole_card(pool: &CardPool, def: CardRef) -> CardRef {
    use antikythera_core::card::Layout;
    let d = pool.get(def);
    match d.layout {
        Layout::Transform | Layout::ModalDfc | Layout::Flip => d
            .faces
            .first()
            .copied()
            .filter(|f| pool.lookup(&format!("{} // {}", pool.get(*f).name, d.name)) == Some(*f))
            .unwrap_or(def),
        Layout::Normal if d.subtypes.iter().any(|s| s == "Room") => (0..pool.len())
            .filter_map(|i| u32::try_from(i).ok())
            .map(CardRef)
            .find(|r| {
                let card = pool.get(*r);
                card.layout == Layout::Split && card.faces.contains(&def)
            })
            .unwrap_or(def),
        _ => def,
    }
}

/// An engine at the scenario's starting position, its scripted actions
/// not taken (the benchmark's puzzle track plays them itself).
pub fn start_engine(pool: &Arc<CardPool>, sc: &Scenario) -> Result<Engine, Failure> {
    Runner::new(pool, sc).map(|r| r.engine)
}

impl Runner {
    #[allow(clippy::too_many_lines)] // one block per setup line
    fn new(pool: &Arc<CardPool>, sc: &Scenario) -> Res<Runner> {
        let (turn_number, active_player, step) =
            sc.setup.start.unwrap_or((1, PlayerId(0), Step::Untap));
        let mut players = vec![PlayerSetup::default(), PlayerSetup::default()];
        let mut library_given = [false; 2];
        for (i, p) in players.iter_mut().enumerate() {
            p.life = sc.setup.life[i].unwrap_or(20);
            p.poison = sc.setup.poison[i];
            p.rad = sc.setup.rad[i];
            p.energy = sc.setup.energy[i];
            p.speed = sc.setup.speed[i];
        }
        for z in &sc.setup.zones {
            let ps = &mut players[z.player.index()];
            for card in &z.cards {
                let Some(def) = pool.lookup(&card.name) else {
                    return fail(z.line, format!("\"{}\" is not in the card pool", card.name));
                };
                // Only a permanent or a spell is one face of a card.
                let def = if z.zone == Zone::Battlefield {
                    def
                } else {
                    whole_card(pool, def)
                };
                for _ in 0..card.count {
                    match z.zone {
                        Zone::Battlefield => {
                            let mut counters = Vec::new();
                            for (kind, n) in &card.counters {
                                let Some(k) = CounterKind::by_name(&kind.replace('_', " ")) else {
                                    return fail(z.line, format!("unknown counter kind `{kind}`"));
                                };
                                counters.push((k, *n));
                            }
                            ps.battlefield.push(SetupPermanent {
                                def,
                                tapped: card.tapped,
                                attached_to: card.attached_to.clone(),
                                counters,
                            });
                        }
                        Zone::Hand => ps.hand.push(def),
                        Zone::Graveyard => ps.graveyard.push(def),
                        Zone::Exile => ps.exile.push(def),
                        Zone::Library => ps.library.push(def),
                        Zone::Stack | Zone::Command | Zone::PhasedOut => {
                            return fail(z.line, "cannot set up the stack or command zone");
                        }
                    }
                }
            }
            if z.zone == Zone::Library {
                library_given[z.player.index()] = true;
            }
        }
        for z in &sc.setup.sideboards {
            for card in &z.cards {
                let Some(def) = pool.lookup(&card.name) else {
                    return fail(z.line, format!("\"{}\" is not in the card pool", card.name));
                };
                for _ in 0..card.count {
                    players[z.player.index()].sideboard.push(def);
                }
            }
        }
        for (i, p) in players.iter_mut().enumerate() {
            if library_given[i] {
                // Scenario files list the top card first; the engine wants
                // the top card last.
                p.library.reverse();
            } else {
                let def = pool
                    .lookup(DEFAULT_LIBRARY.0)
                    .expect("default library card is in the pool");
                p.library = vec![def; DEFAULT_LIBRARY.1];
            }
        }
        let setup = Setup {
            players,
            turn_number,
            active_player,
            step,
            seed: sc.setup.seed.unwrap_or(0),
            logging: true,
            opening_hand: sc.setup.opening_hand,
        };
        let actions: Vec<ScriptedAction> = sc
            .statements
            .iter()
            .filter_map(|s| match s {
                Statement::Action(a) => Some(a.clone()),
                _ => None,
            })
            .collect();
        let mut answers = [
            std::collections::VecDeque::new(),
            std::collections::VecDeque::new(),
        ];
        let mut queued = [
            std::collections::VecDeque::new(),
            std::collections::VecDeque::new(),
        ];
        for s in &sc.statements {
            if let Statement::Queue { line, player, item } = s {
                match item {
                    Queued::Target(t) => queued[player.index()].push_back((*line, t.clone())),
                    other => answers[player.index()].push_back((*line, other.clone())),
                }
            }
        }
        let mut engine = Engine::from_setup(pool.clone(), &setup);
        for (i, asks) in pay::by_hand(pool, &actions).into_iter().enumerate() {
            if asks || sc.setup.pay_by_hand[i] {
                engine.set_pay_by_hand(PlayerId(u8::try_from(i).unwrap_or(0)), true);
            }
        }
        Ok(Runner {
            disagreements: Vec::new(),
            answers,
            queued,
            passed_over: [Vec::new(), Vec::new()],
            front_since: [((usize::MAX, 0), (usize::MAX, 0)); 2],
            log_at_decision: 0,
            wait_from: std::collections::HashMap::new(),
            lenient_combat: sc.setup.lenient_combat,
            lenient_targets: sc.setup.lenient_targets,
            lenient_own: sc.setup.lenient_own,
            targeting: None,
            picking: [false; 2],
            began: Position {
                turn: setup.turn_number,
                step: setup.step,
            },
            engine,
            fired: vec![false; actions.len()],
            held: std::collections::HashSet::new(),
            down_progress: None,
            scry_script: None,
            actions,
            decisions: 0,
            pending_targets: None,
            targets_asked: None,
            queued_targets: std::collections::VecDeque::new(),
            pending_illegal: false,
            legal_after_illegal: None,
            pending_mode: None,
            pending_x: None,
            loop_place: 1,
            pending_kicks: None,
            pending_division: Vec::new(),
            targets_done: None,
            pending_sacrifice: None,
            pending_discard: None,
            pending_kicked: false,
            cast_lines: Vec::new(),
            pending_life: None,
            life_before: None,
            pending_conspired: false,
            pending_other_cost: false,
            pending_way: None,
            pending_splice: Vec::new(),
            refused_splice: Vec::new(),
            paying: None,
            attack_queue: None,
            attack_targets: Vec::new(),
            plain_attackers: Vec::new(),
            block_queue: None,
        })
    }

    fn state(&self) -> &GameState {
        self.engine.state()
    }

    fn execute(&mut self, sc: &Scenario) -> Res<()> {
        for st in &sc.statements {
            match st {
                Statement::Action(_) | Statement::Queue { .. } => {}
                Statement::RunTo { line, target } => self.run_until(*line, *target)?,
                Statement::Assert { line, assertion } => {
                    self.check(*line, assertion).map_err(|mut f| {
                        f.message.push_str(&self.unused_before(*line));
                        f
                    })?;
                }
            }
        }
        if let Some(i) = self.fired.iter().enumerate().position(|(i, f)| {
            !*f && !matches!(self.actions[i].action, Action::Wait | Action::WaitOne)
        }) {
            let a = &self.actions[i];
            return fail(
                a.line,
                format!(
                    "scripted {} at turn {} was never reached (add a run_to past it, or the player never got that decision)",
                    a.action.kind_name(),
                    a.turn
                ),
            );
        }
        // A queued entry no decision took is a script that did not go as
        // written (XMage's `assertAllCommandsUsed`).
        for p in 0..2 {
            self.mark_fronts(p);
            while let Some((_, Queued::Text(name))) = self.answers[p].front().cloned()
                && self.picked_unasked(&name, self.front_since[p].0.1)
            {
                self.answers[p].pop_front();
            }
            while let Some((_, TargetRef::Object(r))) = self.queued[p].front().cloned()
                && self.picked_unasked(&r.name, self.front_since[p].1.1)
            {
                self.queued[p].pop_front();
            }
            let seen = if self.passed_over[p].is_empty() {
                String::new()
            } else {
                format!(
                    "; decisions it could not answer: {}",
                    self.passed_over[p].join(" | ")
                )
            };
            // Lenient: XMage asks whether a copy's targets change even
            // when there is no other to take; the engine doesn't.
            if self.lenient_targets
                && self.answers[p].len() == 1
                && matches!(self.answers[p].front(), Some((_, Queued::YesNo(false))))
                && self
                    .state()
                    .log
                    .iter()
                    .any(|e| matches!(e, Event::SpellCopied { .. }))
            {
                self.answers[p].pop_front();
            }
            if let Some((line, item)) = self.answers[p].front() {
                return fail(
                    *line,
                    format!("queued answer {item:?} was never used{seen}"),
                );
            }
            if let Some((line, t)) = self.queued[p].front() {
                return fail(*line, format!("queued target {t:?} was never used{seen}"));
            }
        }
        Ok(())
    }

    /// The scripted lines above `line` that nothing has taken yet, for the
    /// message of an assertion that failed: a line that answered no
    /// decision (a `decline` naming the wrong card) is often why.
    fn unused_before(&self, line: usize) -> String {
        let turn = self.position().turn;
        let unused: Vec<String> = self
            .actions
            .iter()
            .zip(&self.fired)
            .filter(|(a, fired)| {
                !**fired
                    && a.line < line
                    && a.turn <= turn
                    && !matches!(a.action, Action::Wait | Action::WaitOne)
            })
            .map(|(a, _)| format!("{} (line {})", a.action.kind_name(), a.line))
            .collect();
        if unused.is_empty() {
            String::new()
        } else {
            format!("; not used so far: {}", unused.join(", "))
        }
    }

    /// The option the front of the deciding player's queues gives for this
    /// decision, if it can answer it. A target decision takes the front of
    /// the target queue, which must be legal; any other choice takes the
    /// front answer (or, for a card or permanent picked without targeting,
    /// the front target) when it names one of the options, and otherwise
    /// leaves the queue alone.
    #[allow(clippy::too_many_lines)] // one arm per kind of queue entry
    /// Note, for each of a player's queues, where the event log stood when
    /// its front entry came to the front.
    fn mark_fronts(&mut self, p: usize) {
        let at = self.log_at_decision;
        let (a, t) = &mut self.front_since[p];
        if a.0 != self.answers[p].len() {
            *a = (self.answers[p].len(), at);
        }
        if t.0 != self.queued[p].len() {
            *t = (self.queued[p].len(), at);
        }
    }

    /// Whether the engine has done something with an object of that name
    /// since event `since`. With one candidate the engine picks without
    /// asking (a crew member, a craft material, the creature to enlist),
    /// where `XMage` asks; the queued entry that names it has no decision to
    /// answer.
    fn picked_unasked(&self, name: &str, since: usize) -> bool {
        // An opponent chosen where there is only one.
        if name == "PlayerA" || name == "PlayerB" {
            return true;
        }
        let name = name
            .strip_suffix(ONLY_COPY)
            .or_else(|| name.strip_suffix(NO_COPY))
            .unwrap_or(name);
        let st = self.state();
        let slots: Vec<String> = st
            .objects
            .iter()
            .filter(|(id, _)| st.name_of_or_lki(*id) == name)
            .map(|(id, _)| {
                let text = format!("{id:?}");
                format!("{}v", text.split('v').next().unwrap_or(&text))
            })
            .collect();
        !slots.is_empty()
            && st.log.iter().skip(since).any(|e| {
                let text = format!("{e:?}");
                slots.iter().any(|s| text.contains(s.as_str()))
            })
    }

    /// Several modes queued one number at a time, as `XMage` asks for them
    /// ("1", "3" for the first and third): the one option that is those
    /// modes together. A combined mode's text is its parts' joined by
    /// " + ". One number alone is read so too where modes combine.
    fn queued_modes(&mut self, d: &Decision, spell: ObjId, p: usize) -> Option<ChoiceId> {
        let nums: Vec<usize> = self.answers[p]
            .iter()
            .map_while(|(_, q)| match q {
                Queued::Text(t) => t.parse().ok().filter(|n| *n >= 1),
                _ => None,
            })
            .collect();
        if nums.is_empty() {
            return None;
        }
        let texts: Vec<Vec<String>> = self
            .state()
            .modes_of(spell)?
            .iter()
            .map(|m| m.text.split(" + ").map(str::to_string).collect())
            .collect();
        // One number is the option of that number, unless the options
        // count sets of modes (a spree spell's third mode is its fourth
        // option).
        let least = if texts.iter().any(|t| t.len() > 1) {
            1
        } else {
            2
        };
        if nums.len() < least {
            return None;
        }
        let mut base: Vec<String> = texts
            .iter()
            .filter(|t| t.len() == 1)
            .map(|t| t[0].clone())
            .collect();
        if base.is_empty() {
            for part in texts.iter().flatten() {
                if !base.contains(part) {
                    base.push(part.clone());
                }
            }
        }
        for k in (least..=nums.len()).rev() {
            let Some(mut want) = nums[..k]
                .iter()
                .map(|n| base.get(n - 1).cloned())
                .collect::<Option<Vec<String>>>()
            else {
                continue;
            };
            want.sort();
            let found = d.options.iter().position(|c| match c {
                Choice::Mode(i) => texts.get(*i).is_some_and(|t| {
                    let mut t = t.clone();
                    t.sort();
                    t == want
                }),
                _ => false,
            });
            if let Some(i) = found {
                self.answers[p].drain(..k);
                return Some(idx_u32(i));
            }
        }
        None
    }

    /// The cards queued as targets that a scry or surveil puts down, as
    /// `XMage` picks them one at a time: the longest run of queued names
    /// that is one of the options.
    fn queued_down(&mut self, d: &Decision, p: usize) -> Option<ChoiceId> {
        let (DecisionKind::Scry { .. } | DecisionKind::Surveil { .. }) = d.kind else {
            return None;
        };
        let names: Vec<String> = self.queued[p]
            .iter()
            .map_while(|(_, t)| match t {
                TargetRef::Object(r) => Some(r.name.clone()),
                _ => None,
            })
            .collect();
        for k in (1..=names.len()).rev() {
            let mut want = names[..k].to_vec();
            want.sort();
            let found = d.options.iter().position(|c| match c {
                Choice::ScryBottom(ids) | Choice::SurveilGraveyard(ids) => {
                    let mut have: Vec<&str> =
                        ids.iter().map(|id| self.state().name_of(*id)).collect();
                    have.sort_unstable();
                    have == want
                }
                _ => false,
            });
            if let Some(i) = found {
                self.queued[p].drain(..k);
                return Some(idx_u32(i));
            }
        }
        None
    }

    /// The order of a scry's pile, as `XMage` asks for it: a card at a time
    /// until one is left. The last put on top is the topmost, and the last
    /// put on the bottom the lowest; the engine's orders are listed from the
    /// top of the pile.
    fn queued_order(&mut self, d: &Decision, p: usize) -> Option<ChoiceId> {
        let DecisionKind::ScryOrder { bottom } = d.kind else {
            return None;
        };
        let Some(Choice::Order(all)) = d.options.first() else {
            return None;
        };
        let picks = all.len().checked_sub(1)?;
        let names: Vec<String> = self.answers[p]
            .iter()
            .take(picks)
            .map_while(|(_, q)| match q {
                Queued::Text(t) => Some(t.clone()),
                _ => None,
            })
            .collect();
        if names.len() < picks {
            return None;
        }
        let i = d.options.iter().position(|c| {
            let Choice::Order(ids) = c else { return false };
            let mut order: Vec<&str> = ids.iter().map(|id| self.state().name_of(*id)).collect();
            if !bottom {
                order.reverse();
            }
            order.iter().zip(&names).all(|(a, b)| a == b)
        })?;
        self.answers[p].drain(..picks);
        Some(idx_u32(i))
    }

    /// The first legal target of that name, as `XMage` takes it, or with
    /// `oldest` or `newest` the one of them that is. "X[only copy]" is the
    /// first that is a copy, "X[no copy]" the first that isn't.
    fn object_target(&self, d: &Decision, r: &ObjRef) -> Option<ChoiceId> {
        let st = self.state();
        for (suffix, copy) in [(ONLY_COPY, true), (NO_COPY, false)] {
            if let Some(name) = r.name.strip_suffix(suffix) {
                return d
                    .options
                    .iter()
                    .position(|c| {
                        matches!(c, Choice::Target(Target::Object(id))
                            if st.name_of(*id) == name
                                && st.objects[*id].is_copy() == copy
                                && r.player.is_none_or(|q| st.objects[*id].controller == q))
                    })
                    .map(idx_u32);
            }
        }
        let mut legal = d.options.iter().enumerate().filter_map(|(i, c)| match c {
            Choice::Target(Target::Object(id))
                if st.name_of(*id) == r.name
                    && r.player.is_none_or(|q| st.objects[*id].controller == q) =>
            {
                Some((i, st.objects[*id].timestamp))
            }
            _ => None,
        });
        let found = match r.pick {
            Some(Pick::Oldest) => legal.min_by_key(|(_, t)| *t),
            Some(Pick::Newest) => legal.max_by_key(|(_, t)| *t),
            Some(Pick::Any | Pick::All) | None => legal.next(),
        };
        found
            .map(|(i, _)| i)
            // Lenient: a face-down one by the name of its card, as XMage's
            // tests write it.
            .or_else(|| {
                self.lenient_targets
                    .then(|| {
                        d.options.iter().position(|c| {
                            let st = self.state();
                            matches!(c, Choice::Target(Target::Object(id))
                                if st.name_of(*id) == "face-down creature"
                                    && st.pool.get(st.objects[*id].card).name == r.name)
                        })
                    })
                    .flatten()
            })
            .map(idx_u32)
    }

    #[allow(clippy::too_many_lines)]
    fn queued_choice(&mut self, d: &Decision) -> Res<Option<ChoiceId>> {
        let p = d.player.index();
        self.mark_fronts(p);
        self.log_at_decision = self.state().log.len();
        match d.kind {
            DecisionKind::Mulligan
            | DecisionKind::PriorityAction
            | DecisionKind::DeclareAttackers
            | DecisionKind::DeclareBlockers => return Ok(None),
            // The cast or activation line's own `x N`, `replicated N` or
            // `multikicked N` comes first: what is queued is for a later
            // question.
            DecisionKind::ChooseX { .. } if self.pending_x.is_some() => return Ok(None),
            DecisionKind::Replicate { spell, .. } | DecisionKind::Multikicker { spell, .. }
                if self.pending_kicks.is_some()
                    || self.pending_x.is_some() && {
                        let st = self.state();
                        st.obj(spell)
                            .is_some_and(|o| !st.pool.get(o.def).mana_cost.has_x())
                    } =>
            {
                return Ok(None);
            }
            // What the `attack` line says the creature attacks: a queued
            // name is for a later choice (a token entering attacking).
            // (Nor does XMage ask what a creature declared with no
            // target attacks: it attacks the player.)
            DecisionKind::ChooseAttackTarget { attacker }
                if self.attack_targets.iter().any(|(a, ..)| *a == attacker)
                    || self.plain_attackers.contains(&attacker) =>
            {
                return Ok(None);
            }
            DecisionKind::AssignCombatDamage { attacker } => {
                // XMage's "skip" at a division takes its default division,
                // as an unscripted one does under `lenient combat`.
                if self.lenient_combat && matches!(self.answers[p].front(), Some((_, Queued::Done)))
                {
                    self.answers[p].pop_front();
                }
                // XMage asks an amount for each blocker in turn (`X=2`,
                // `X=3`): the division that gives them those.
                if self.lenient_combat && matches!(self.answers[p].front(), Some((_, Queued::X(_))))
                {
                    let blockers: Vec<ObjId> = self
                        .state()
                        .combat
                        .as_ref()
                        .and_then(|c| c.attacker(attacker))
                        .map(|at| at.blockers.to_vec())
                        .unwrap_or_default();
                    let mut amounts = Vec::new();
                    let mut taken = Vec::new();
                    while amounts.len() < blockers.len()
                        && let Some((line, Queued::X(n))) = self.answers[p].front().cloned()
                    {
                        self.answers[p].pop_front();
                        amounts.push(n);
                        taken.push((line, Queued::X(n)));
                    }
                    // Asked a recipient at a time, they answer each of
                    // those questions in turn.
                    let want: Vec<(Target, u32)> = blockers
                        .iter()
                        .map(|b| Target::Object(*b))
                        .zip(amounts.iter().copied())
                        .collect();
                    if let Some((idx, false)) = next_division(d, &want) {
                        for x in taken.into_iter().rev() {
                            self.answers[p].push_front(x);
                        }
                        return Ok(Some(idx_u32(idx)));
                    }
                    let found = d.options.iter().position(|c| match c {
                        Choice::Division(parts) => blockers.iter().zip(&amounts).all(|(b, n)| {
                            parts
                                .iter()
                                .find(|(t, _)| *t == Target::Object(*b))
                                .map_or(0, |(_, k)| *k)
                                == *n
                        }),
                        _ => false,
                    });
                    return Ok(found.map(idx_u32));
                }
                return Ok(None);
            }
            DecisionKind::ChooseTarget { index, .. } => {
                // A target scripted on the cast itself comes first; one
                // written `any "X"` is found among the legal targets here.
                let own = self
                    .pending_targets
                    .as_ref()
                    .and_then(|t| t.get(index))
                    .filter(|t| !matches!(t, TargetRef::Auto))
                    .cloned();
                let from_queue = own.is_none();
                // A target slot with nothing legal isn't asked about: the
                // `none` queued for it answers nothing.
                if let DecisionKind::ChooseTarget { spell, .. } = d.kind {
                    if from_queue && self.targeting != Some(spell) {
                        for _ in 0..index {
                            if !matches!(self.queued[p].front(), Some((_, TargetRef::None))) {
                                break;
                            }
                            self.queued[p].pop_front();
                        }
                    }
                    self.targeting = Some(spell);
                }
                // Lenient: a `none` for an earlier question the engine
                // didn't ask, having nothing legal to offer.
                while from_queue
                    && self.lenient_targets
                    && self.queued[p].len() > 1
                    && matches!(self.queued[p].front(), Some((_, TargetRef::None)))
                    && index_of(d, &Choice::Done).is_none()
                {
                    self.queued[p].pop_front();
                }
                // A front entry the engine already acted on without asking.
                while from_queue
                    && let Some((_, TargetRef::Object(r))) = self.queued[p].front().cloned()
                    && self.object_target(d, &r).is_none()
                    && self.picked_unasked(&r.name, self.front_since[p].1.1)
                {
                    self.queued[p].pop_front();
                }
                let (line, tr) = match own {
                    Some(TargetRef::Object(r)) if r.pick == Some(Pick::Any) => {
                        (self.current_cast_line(), TargetRef::Object(r))
                    }
                    Some(_) => return Ok(None),
                    // Lenient: a `none` where a target must be chosen is
                    // for a later question (XMage's sweep asks for the
                    // lands as targets); it waits.
                    None => match self.queued[p].front().cloned().filter(|(_, t)| {
                        !(self.lenient_targets
                            && matches!(t, TargetRef::None)
                            && index_of(d, &Choice::Done).is_none())
                    }) {
                        Some(front) => front,
                        None if self.lenient_targets => {
                            let who = if self.lenient_own {
                                d.player
                            } else {
                                PlayerId(1 - d.player.0)
                            };
                            // What its source destroys, exiles or damages
                            // is the opponent's, where a permanent of
                            // theirs is legal.
                            let theirs = || {
                                let them = PlayerId(1 - d.player.0);
                                if self.lenient_own {
                                    return None;
                                }
                                let st = self.state();
                                let DecisionKind::ChooseTarget { spell, .. } = d.kind else {
                                    return None;
                                };
                                let text =
                                    st.pool.get(st.obj(spell)?.def).oracle_text.to_lowercase();
                                if !["destroy target", "exile target", "damage to target"]
                                    .iter()
                                    .any(|w| text.contains(w))
                                {
                                    return None;
                                }
                                d.options.iter().position(|c| {
                                    matches!(c, Choice::Target(Target::Object(id))
                                    if st.obj(*id).is_some_and(|o| {
                                        o.zone == Zone::Battlefield && o.controller == them
                                    }))
                                })
                            };
                            let i = index_of(d, &Choice::Target(Target::Player(who)))
                                .or_else(|| index_of(d, &Choice::Done))
                                .or_else(|| theirs().map(idx_u32))
                                .unwrap_or(0);
                            if self
                                .pending_targets
                                .as_ref()
                                .is_some_and(|t| index + 1 >= t.len())
                            {
                                self.pending_targets = None;
                            }
                            return Ok(Some(i));
                        }
                        None => return Ok(None),
                    },
                };
                let find = |this: &Self, tr: &TargetRef| match tr {
                    TargetRef::None => index_of(d, &Choice::Done),
                    TargetRef::Player(q) => index_of(d, &Choice::Target(Target::Player(*q))),
                    TargetRef::Object(r) => this.object_target(d, r),
                    TargetRef::Auto => None,
                };
                let mut found = find(self, &tr);
                // Lenient: targets named in the order the test chose the
                // modes, asked for here in the order they are printed (CR
                // 601.2c): the first queued that is legal.
                if found.is_none() && from_queue && self.lenient_targets {
                    let later = self.queued[p].iter().enumerate().find_map(|(k, (_, t))| {
                        (!matches!(t, TargetRef::None))
                            .then(|| find(self, t))
                            .flatten()
                            .map(|i| (k, i))
                    });
                    if let Some((k, i)) = later {
                        // The front takes its place, and is dropped below.
                        self.queued[p].swap(0, k);
                        found = Some(i);
                    }
                }
                // Lenient: XMage takes the only legal target without
                // asking; the queued ones are for later questions.
                if found.is_none() && from_queue && self.lenient_targets && d.options.len() == 1 {
                    if self
                        .pending_targets
                        .as_ref()
                        .is_some_and(|t| index + 1 >= t.len())
                    {
                        self.pending_targets = None;
                    }
                    return Ok(Some(0));
                }
                let Some(i) = found else {
                    return fail(
                        line,
                        format!(
                            "{tr:?} is not a legal target; legal targets: {}",
                            self.describe_options(d)
                        ),
                    );
                };
                if from_queue {
                    self.queued[p].pop_front();
                }
                if self
                    .pending_targets
                    .as_ref()
                    .is_some_and(|t| index + 1 >= t.len())
                {
                    self.pending_targets = None;
                }
                return Ok(Some(i));
            }
            _ => {}
        }
        // Lenient: XMage asks about each zone of "search your library,
        // hand, and/or graveyard" in turn, the engine once for them all: a
        // `no` with another answer after it was for one zone.
        if self.lenient_targets && {
            let st = self.state();
            st.stack
                .last()
                .and_then(|id| st.objects.get(*id))
                .is_some_and(|o| {
                    let text = st.pool.get(o.def).oracle_text.to_lowercase();
                    text.contains("search")
                        && text.contains("library")
                        && text.contains("graveyard")
                })
        } {
            while matches!(self.answers[p].front(), Some((_, Queued::YesNo(false))))
                && matches!(self.answers[p].get(1), Some((_, Queued::YesNo(_))))
            {
                self.answers[p].pop_front();
            }
            // The `yes` to a zone, where the engine asks only for the card.
            if matches!(
                d.kind,
                DecisionKind::SearchLibrary | DecisionKind::ChooseCard
            ) && matches!(self.answers[p].front(), Some((_, Queued::YesNo(true))))
            {
                self.answers[p].pop_front();
            }
        }
        // Mana "in any combination of colors": XMage asks how much of each
        // color in WUBRG order, the engine a color for each mana. The run
        // of amounts at the front is spent a mana at a time.
        if matches!(d.kind, DecisionKind::ChooseColor)
            && matches!(self.answers[p].front(), Some((_, Queued::X(_))))
        {
            use antikythera_core::mana::Color;
            const ORDER: [Color; 5] = [
                Color::White,
                Color::Blue,
                Color::Black,
                Color::Red,
                Color::Green,
            ];
            let run = self.answers[p]
                .iter()
                .take(ORDER.len())
                .take_while(|(_, q)| matches!(q, Queued::X(_)))
                .count();
            let pick = (0..run).find_map(|k| match &mut self.answers[p][k].1 {
                Queued::X(n) if *n > 0 => {
                    *n -= 1;
                    index_of(d, &Choice::Color(ORDER[k]))
                }
                _ => None,
            });
            if (0..run).all(|k| matches!(self.answers[p][k].1, Queued::X(0))) {
                self.answers[p].drain(..run);
                if matches!(self.answers[p].front(), Some((_, Queued::Done))) {
                    self.answers[p].pop_front();
                }
            }
            if pick.is_some() {
                return Ok(pick);
            }
        }
        let picking = std::mem::take(&mut self.picking[p]);
        // Whether an option is the one a queued name means: its own name
        // ("Grizzly Bears" for `sacrifice "Grizzly Bears"`, `copy B
        // "Grizzly Bears"`, a card found by a search).
        let named = |this: &Self, c: &Choice, want: &str| {
            let text = this.describe_choice(c);
            text.eq_ignore_ascii_case(want)
                || this.choice_name(c).is_some_and(|n| is_card_name(&n, want))
                || text.ends_with(&format!("\"{want}\""))
        };
        // XMage asks for the card a search finds, or the one taken from
        // those looked at, as a target, and what is then done with the
        // cards as a choice: the front of the target queue comes first
        // here when it names an option.
        if matches!(d.kind, DecisionKind::SearchLibrary)
            && let Some((_, TargetRef::Object(r))) = self.queued[p].front().cloned()
            && let Some(i) = d.options.iter().position(|c| named(self, c, &r.name))
        {
            self.queued[p].pop_front();
            // The `yes` to "you may" before it only says a pick follows.
            if matches!(self.answers[p].front(), Some((_, Queued::YesNo(true)))) {
                self.answers[p].pop_front();
            }
            self.picking[p] = true;
            return Ok(Some(idx_u32(i)));
        }
        // XMage asks whether a copy's targets change before asking for
        // them: `no` keeps them (the first option), `yes` says a target
        // follows.
        if matches!(d.kind, DecisionKind::CopyTarget { .. })
            && let Some((_, Queued::YesNo(yes))) = self.answers[p].front().cloned()
        {
            self.answers[p].pop_front();
            if !yes {
                return Ok(Some(0));
            }
        }
        // A queued `none` at a scry or surveil: nothing goes down.
        if matches!(
            d.kind,
            DecisionKind::Scry { .. } | DecisionKind::Surveil { .. }
        ) && matches!(self.queued[p].front(), Some((_, TargetRef::None)))
        {
            self.queued[p].pop_front();
            return Ok(Some(0));
        }
        if let Some(i) = self.queued_down(d, p).or_else(|| self.queued_order(d, p)) {
            return Ok(Some(i));
        }
        if let Some((_, TargetRef::Player(q))) = self.queued[p].front().cloned()
            && let Some(i) = index_of(d, &Choice::Target(Target::Player(q)))
        {
            self.queued[p].pop_front();
            return Ok(Some(i));
        }
        if let DecisionKind::ChooseMode { spell } = d.kind
            && let Some(i) = self.queued_modes(d, spell, p)
        {
            return Ok(Some(i));
        }
        // Lenient: "you may sacrifice a creature" with one to sacrifice
        // is a yes-or-no question here, and a pick to XMage: the queued
        // name of a permanent the player controls says yes.
        if self.lenient_targets
            && matches!(d.kind, DecisionKind::YouMay { .. })
            && let Some((_, Queued::Text(want))) = self.answers[p].front().cloned()
            && let Some(accept) = index_of(d, &Choice::Accept)
            && self
                .state()
                .permanents_of(d.player)
                .any(|id| self.state().name_of(id) == want)
        {
            self.answers[p].pop_front();
            return Ok(Some(accept));
        }
        // "You may cast up to three of the copies": XMage has the card
        // picked, then confirmed; here each card is asked about in turn.
        // A queued name with a `yes` after it takes its own card and
        // declines one before it, while another exiled card has the name.
        if let DecisionKind::CastFromExile { card } = d.kind
            && let Some((_, Queued::Text(want))) = self.answers[p].front().cloned()
            && matches!(self.answers[p].get(1), Some((_, Queued::YesNo(true))))
            && let Some(accept) = index_of(d, &Choice::Accept)
            && let Some(decline) = index_of(d, &Choice::Decline)
        {
            if self.state().name_of(card) == want {
                self.answers[p].pop_front();
                self.answers[p].pop_front();
                return Ok(Some(accept));
            }
            let st = self.state();
            if st
                .objects
                .iter()
                .any(|(id, o)| id != card && o.zone == Zone::Exile && st.name_of(id) == want)
            {
                return Ok(Some(decline));
            }
        }
        // XMage asks about the kicker before the modes it allows ("If this
        // spell was kicked, choose any number instead"), the engine after:
        // the `yes` waits for that question.
        if let DecisionKind::ChooseMode { spell } = d.kind
            && matches!(self.answers[p].front(), Some((_, Queued::YesNo(true))))
            && self
                .state()
                .obj(spell)
                .is_some_and(|o| self.state().pool.get(o.def).kicker.is_some())
        {
            let yes = self.answers[p].pop_front();
            let found = self.queued_modes(d, spell, p);
            if let Some(yes) = yes {
                self.answers[p].push_front(yes);
            }
            if found.is_some() {
                return Ok(found);
            }
        }
        // Entries skipped as picked unasked, put back if nothing after them
        // answers this decision.
        let mut skipped = Vec::new();
        while let Some((_, item)) = self.answers[p].front().cloned() {
            let found = match &item {
                Queued::YesNo(yes) if index_of(d, &Choice::Accept).is_some() => {
                    // "You may choose not to untap" in the untap step:
                    // XMage asks whether to untap it, the engine whether
                    // to keep it tapped.
                    let keep_tapped = self.state().step == Step::Untap
                        && matches!(d.kind, DecisionKind::YouMay { .. })
                        && d.options.first() == Some(&Choice::Decline);
                    let want = if *yes == keep_tapped {
                        Choice::Decline
                    } else {
                        Choice::Accept
                    };
                    // A kicker the chosen modes already require is asked
                    // about with `Accept` alone.
                    let forced = want == Choice::Accept
                        && matches!(d.kind, DecisionKind::Kicker { .. })
                        && d.options.len() == 1;
                    index_of(d, &Choice::Decline)
                        .or(forced.then_some(0))
                        .and(index_of(d, &want))
                }
                // "You may sacrifice a creature", "you may have it enter as
                // a copy": the options are the things to pick and a
                // refusal. `no` refuses; `yes` only says a pick follows.
                Queued::YesNo(yes) => {
                    // How a cost is paid is no yes or no.
                    if matches!(d.kind, DecisionKind::PayMana { .. }) {
                        break;
                    }
                    // "How many times" (multikicker, replicate, Phyrexian
                    // mana paid with life): XMage asks once for each, so
                    // the answer is the run of `yes` before a `no`.
                    // A number itself (the value of X, how many counters)
                    // is no such question: the answer waits for a later one.
                    if d.options.iter().all(|c| matches!(c, Choice::X(_))) {
                        if !matches!(
                            d.kind,
                            DecisionKind::Multikicker { .. }
                                | DecisionKind::Replicate { .. }
                                | DecisionKind::PhyrexianLife { .. }
                        ) {
                            break;
                        }
                        // Two kickers (CR 702.33f) are one question here,
                        // of which were paid: XMage asks about each.
                        if let DecisionKind::Multikicker { spell } = d.kind
                            && let Some(o) = self.state().obj(spell)
                            && self.state().pool.get(o.def).kicker2.is_some()
                        {
                            let mut paid = 0;
                            for bit in [1, 2] {
                                let Some((_, Queued::YesNo(y))) = self.answers[p].front().cloned()
                                else {
                                    break;
                                };
                                self.answers[p].pop_front();
                                if y {
                                    paid |= bit;
                                }
                            }
                            return Ok(index_of(d, &Choice::X(paid)));
                        }
                        // Any amount of mana (Chorus of the Conclave):
                        // XMage asks whether, then how much.
                        if *yes
                            && matches!(d.kind, DecisionKind::Replicate { .. })
                            && let Some((_, Queued::X(n))) = self.answers[p].get(1).cloned()
                        {
                            self.answers[p].drain(..2);
                            return Ok(index_of(d, &Choice::X(n)));
                        }
                        // Lenient: K'rrik asks again about each symbol
                        // not paid with life as Phyrexian mana, so a
                        // `yes` after a `no` counts too.
                        let mut n = 0;
                        while let Some((_, Queued::YesNo(y))) = self.answers[p].front().cloned() {
                            if index_of(d, &Choice::X(n + 1)).is_none() && y {
                                break;
                            }
                            self.answers[p].pop_front();
                            if y {
                                n += 1;
                            } else if !self.lenient_targets {
                                break;
                            }
                        }
                        return Ok(index_of(d, &Choice::X(n)));
                    }
                    // "Reveal a card from your hand or the top card of
                    // your library": XMage asks "from your hand?" first.
                    // `no` is the top card, the last option; after `yes`
                    // the card's name follows.
                    if matches!(d.kind, DecisionKind::RevealHandOrTop) {
                        self.answers[p].pop_front();
                        if *yes {
                            continue;
                        }
                        return Ok(d.options.len().checked_sub(1).map(idx_u32));
                    }
                    let Some(refuse) = index_of(d, &Choice::Decline)
                        .or(index_of(d, &Choice::NoCopy))
                        .or(index_of(d, &Choice::Done))
                    else {
                        // "... unless that player sacrifices a creature or
                        // discards a card": the ways out, then (as the
                        // third) to let it happen. `no` lets it; `yes`
                        // takes the first way, and a second `yes` says so
                        // again where there are two.
                        if matches!(d.kind, DecisionKind::ChooseOption { .. })
                            && matches!(
                                d.options.as_slice(),
                                [Choice::Mode(0 | 1), Choice::Mode(2)]
                                    | [Choice::Mode(0), Choice::Mode(1), Choice::Mode(2)]
                            )
                            && d.describe_option(0, self.state()).contains(" option in ")
                        {
                            self.answers[p].pop_front();
                            if d.options.len() == 2 {
                                return Ok(Some(u32::from(!yes)));
                            }
                            // With two ways out XMage asks "avoid it?"
                            // and then "by the first way?" (Tergrid's
                            // Lantern): a `no` lets it happen, and the
                            // answer after a `yes` picks the way.
                            if !yes {
                                return Ok(Some(2));
                            }
                            let first =
                                !matches!(self.answers[p].front(), Some((_, Queued::YesNo(false))));
                            if matches!(self.answers[p].front(), Some((_, Queued::YesNo(_)))) {
                                self.answers[p].pop_front();
                            }
                            return Ok(Some(u32::from(!first)));
                        }
                        // "You may cast the copy" as two options, to do it
                        // and not to (Garth One-Eye).
                        if matches!(d.kind, DecisionKind::ChooseOption { .. })
                            && d.options.len() == 2
                            && d.describe_option(1, self.state()).starts_with("don't ")
                        {
                            self.answers[p].pop_front();
                            return Ok(Some(u32::from(!yes)));
                        }
                        // Entwine: `yes` is all the modes, `no` leaves one
                        // to choose.
                        if matches!(d.kind, DecisionKind::ChooseMode { .. })
                            && let Some(all) = (0..d.options.len())
                                .filter(|i| d.describe_option(*i, self.state()).contains(" + "))
                                .last()
                        {
                            self.answers[p].pop_front();
                            // XMage confirms a free cast first, which the
                            // pick of the card was here: the next answer
                            // is entwine's.
                            if matches!(self.answers[p].front(), Some((_, Queued::YesNo(_)))) {
                                continue;
                            }
                            if *yes {
                                return Ok(Some(idx_u32(all)));
                            }
                            continue;
                        }
                        // "Bargain?", "offer a creature?": `yes`, then
                        // the pick itself.
                        if *yes
                            && matches!(
                                d.kind,
                                DecisionKind::Bargain { .. } | DecisionKind::ChooseSacrifice { .. }
                            )
                        {
                            self.answers[p].pop_front();
                            continue;
                        }
                        break;
                    };
                    // A search whose finds are queued as targets: the `no`
                    // answers a later question (whether a land found
                    // enters untapped), not this one.
                    if !*yes
                        && matches!(d.kind, DecisionKind::SearchLibrary)
                        && let Some((_, TargetRef::Object(r))) = self.queued[p].front()
                        && d.options.iter().any(|c| named(self, c, &r.name))
                    {
                        break;
                    }
                    self.answers[p].pop_front();
                    if *yes {
                        // One thing to take: `yes` takes it.
                        if d.options.len() == 2 {
                            let pick = 1 - refuse;
                            // XMage then asks which; the name that
                            // follows is this one.
                            if let Some((_, Queued::Text(n))) = self.answers[p].front().cloned()
                                && named(self, &d.options[pick as usize], &n)
                            {
                                self.answers[p].pop_front();
                            }
                            return Ok(Some(pick));
                        }
                        // Lenient: with nothing named, XMage's player
                        // copies the best creature: the greatest mana
                        // value here.
                        if self.lenient_targets
                            && matches!(d.kind, DecisionKind::ChooseCopy)
                            && !matches!(self.answers[p].front(), Some((_, Queued::Text(_))))
                            && self.queued[p].is_empty()
                        {
                            let st = self.state();
                            let best = d
                                .options
                                .iter()
                                .enumerate()
                                .filter_map(|(i, c)| match c {
                                    Choice::CopyOf { obj, .. } => {
                                        st.obj(*obj).map(|o| (st.mana_value(o), i))
                                    }
                                    _ => None,
                                })
                                .max_by_key(|(mv, i)| (*mv, std::cmp::Reverse(*i)));
                            if let Some((_, i)) = best {
                                return Ok(Some(idx_u32(i)));
                            }
                        }
                        continue;
                    }
                    return Ok(Some(refuse));
                }
                // XMage's "skip" at a pick that is a "you may" here.
                // ("You may reveal a Dragon card": the second way to pay is
                // not to.)
                Queued::Done if matches!(d.kind, DecisionKind::ChooseAdditionalCost { .. }) => {
                    index_of(d, &Choice::Mode(1))
                }
                Queued::Done => index_of(d, &Choice::Done).or(index_of(d, &Choice::Decline)),
                // Read ahead's chapter is a number to XMage, an option here.
                Queued::X(n) => index_of(d, &Choice::X(*n)).or_else(|| {
                    let chapter = format!("start at chapter {n}");
                    (0..d.options.len())
                        .find(|i| d.describe_option(*i, self.state()) == chapter)
                        .map(idx_u32)
                }),
                // "Grizzly Bears[only copy]": the one that is a copy.
                Queued::Text(want) if want.ends_with(ONLY_COPY) => {
                    let name = want.trim_end_matches(ONLY_COPY);
                    let st = self.state();
                    d.options
                        .iter()
                        .position(|c| {
                            let (Choice::CopyOf { obj: id, .. }
                            | Choice::KeepLegend { obj: id, .. }
                            | Choice::Sacrifice(id)) = c
                            else {
                                return false;
                            };
                            // The legend rule may ask before the state
                            // shown has the permanent that just entered:
                            // that one is the copy.
                            match (c, st.obj(*id)) {
                                (Choice::KeepLegend { def, .. }, None) => {
                                    st.pool.get(*def).name == name
                                }
                                (_, Some(o)) => st.name_of(*id) == name && o.is_copy(),
                                _ => false,
                            }
                        })
                        .map(idx_u32)
                }
                // Triggers of sources of one name: XMage's test names one
                // by its rules text, and either order is the same here.
                Queued::Text(_)
                    if matches!(d.kind, DecisionKind::OrderTriggers)
                        && d.options.iter().all(|c| {
                            self.describe_choice(c) == self.describe_choice(&d.options[0])
                        }) =>
                {
                    Some(0)
                }
                // A trigger named by its rules text: the first whose
                // source has a line reading that way.
                Queued::Text(want) if matches!(d.kind, DecisionKind::OrderTriggers) => {
                    let st = self.state();
                    let pieces: Vec<String> = want
                        .to_lowercase()
                        .split("{this}")
                        .map(|s| s.trim().to_string())
                        .collect();
                    let reads = |c: &Choice| {
                        let Choice::Trigger(t) = c else { return false };
                        let Some(def) = st.pending_triggers.get(*t).and_then(|p| {
                            let id = p.ability.source;
                            st.objects
                                .get(id)
                                .or_else(|| st.lki.get(&id).map(|l| &l.object))
                                .map(|o| o.def)
                        }) else {
                            return false;
                        };
                        st.pool
                            .get(def)
                            .oracle_text
                            .to_lowercase()
                            .lines()
                            .any(|l| {
                                let mut at = 0;
                                pieces.iter().all(|piece| {
                                    l[at..].find(piece.as_str()).is_some_and(|i| {
                                        at += i + piece.len();
                                        true
                                    })
                                })
                            })
                    };
                    d.options
                        .iter()
                        .position(reads)
                        .or_else(|| d.options.iter().position(|c| named(self, c, want)))
                        .map(idx_u32)
                }
                Queued::Text(want) => d
                    .options
                    .iter()
                    .position(|c| named(self, c, want))
                    .or_else(|| label_named(d, want))
                    .or_else(|| {
                        // A mode named by its words ("deathtouch"): the
                        // one option that reads so.
                        if !matches!(
                            d.kind,
                            DecisionKind::ChooseOption { .. } | DecisionKind::ChooseMode { .. }
                        ) {
                            return None;
                        }
                        let want = want.to_lowercase();
                        let mut hits = (0..d.options.len()).filter(|i| {
                            d.describe_option(*i, self.state())
                                .to_lowercase()
                                .contains(&want)
                        });
                        let first = hits.next()?;
                        hits.next().is_none().then_some(first)
                    })
                    // "a 3/3 artifact creature" where the option reads
                    // "choose 3/3" (Primal Clay).
                    .or_else(|| {
                        (0..d.options.len()).find(|i| {
                            d.describe_option(*i, self.state())
                                .strip_prefix("choose ")
                                .and_then(|t| t.split(' ').next())
                                .is_some_and(|pt| {
                                    pt.contains('/') && want.split(' ').any(|w| w == pt)
                                })
                        })
                    })
                    .map(idx_u32),
                Queued::Target(_) => None,
            };
            if let Some(i) = found {
                self.answers[p].pop_front();
                self.picking[p] =
                    matches!(d.kind, DecisionKind::ChooseCard) && matches!(item, Queued::Text(_));
                return Ok(Some(i));
            }
            if let Queued::Text(name) = &item
                && self.picked_unasked(name, self.front_since[p].0.1)
            {
                skipped.extend(self.answers[p].pop_front());
                continue;
            }
            break;
        }
        for e in skipped.into_iter().rev() {
            self.answers[p].push_front(e);
        }
        // A copy's new target: one of several triggers of one source is
        // told by its age.
        if matches!(d.kind, DecisionKind::CopyTarget { .. })
            && let Some((_, TargetRef::Object(r))) = self.queued[p].front().cloned()
            && matches!(r.pick, Some(Pick::Oldest | Pick::Newest))
            && let Some(i) = self.object_target(d, &r)
        {
            self.queued[p].pop_front();
            return Ok(Some(i));
        }
        if let Some((_, TargetRef::Object(r))) = self.queued[p].front().cloned()
            && let Some(i) = d.options.iter().position(|c| named(self, c, &r.name))
        {
            self.queued[p].pop_front();
            self.picking[p] = matches!(
                d.kind,
                DecisionKind::ChooseCard | DecisionKind::SearchLibrary
            );
            return Ok(Some(idx_u32(i)));
        }
        if matches!(d.kind, DecisionKind::SearchLibrary)
            && let Some(decline) = index_of(d, &Choice::Decline)
        {
            match self.queued[p].front() {
                // A queued `none` at a library search: nothing (more) is
                // found.
                Some((_, TargetRef::None)) => {
                    self.queued[p].pop_front();
                    return Ok(Some(decline));
                }
                // Lenient: "a card named X and/or a card named Y" is one
                // pick to XMage and a question for each card here. A
                // queued card that isn't this question's but is in the
                // library is a later question's, and this one finds
                // nothing.
                Some((_, TargetRef::Object(r)))
                    if self.lenient_targets
                        && self
                            .state()
                            .player(d.player)
                            .library
                            .iter()
                            .any(|id| self.state().name_of(*id) == r.name) =>
                {
                    // XMage's "no more" after that pick is this question
                    // declined.
                    if matches!(self.queued[p].get(1), Some((_, TargetRef::None))) {
                        self.queued[p].remove(1);
                    }
                    return Ok(Some(decline));
                }
                _ => {}
            }
        }
        // Lenient: a queued `none` at a pick of any number picks none.
        if self.lenient_targets
            && matches!(self.queued[p].front(), Some((_, TargetRef::None)))
            && let Some(done) = index_of(d, &Choice::Done)
        {
            self.queued[p].pop_front();
            return Ok(Some(done));
        }
        // "Any number" stops after the queued names (of cards looked at
        // in a library too, where stopping is to decline the rest).
        if picking
            && matches!(d.kind, DecisionKind::ChooseCard)
            && let Some(done) = index_of(d, &Choice::Done)
        {
            return Ok(Some(done));
        }
        if picking
            && matches!(d.kind, DecisionKind::SearchLibrary)
            && let Some(done) = index_of(d, &Choice::Done).or(index_of(d, &Choice::Decline))
        {
            // Lenient: a queued `none` says the same.
            if self.lenient_targets && matches!(self.queued[p].front(), Some((_, TargetRef::None)))
            {
                self.queued[p].pop_front();
            }
            return Ok(Some(done));
        }
        if (!self.answers[p].is_empty() || !self.queued[p].is_empty())
            && self.passed_over[p].len() < 4
        {
            let note = format!("{:?} [{}]", d.kind, self.describe_options(d));
            self.passed_over[p].push(note.chars().take(160).collect());
        }
        Ok(None)
    }

    fn position(&self) -> Position {
        // After a restart (CR 727), the new game's turns come after the
        // old one's (`game N` in a script).
        Position {
            turn: self.state().restarts * crate::ast::GAME_TURNS + self.state().turn_number,
            step: self.state().step,
        }
    }

    fn run_until(&mut self, line: usize, target: RunTarget) -> Res<()> {
        loop {
            let decision = match self.engine.current() {
                StepResult::Over(_) => return Ok(()),
                StepResult::Decision(d) => d.clone(),
            };
            let pos = self.position();
            if let RunTarget::Position(t) = target
                && pos >= t
            {
                // An `illegal` line for a step just passed is settled now:
                // no later decision may come to do it.
                self.check_overdue(pos)?;
                return Ok(());
            }
            if let RunTarget::Through(t) = target
                && pos > t
            {
                self.check_overdue(pos)?;
                return Ok(());
            }
            self.check_overdue(pos)?;
            if self.decisions >= MAX_DECISIONS {
                return fail(
                    line,
                    format!("game did not reach the target within {MAX_DECISIONS} decisions"),
                );
            }
            if LEGALITY.load(std::sync::atomic::Ordering::Relaxed) {
                for d in self.engine.legality_disagreements() {
                    let text = format!("{:?}: {}", d.kind, d.text);
                    if !self.disagreements.contains(&text) {
                        self.disagreements.push(text);
                    }
                }
            }
            let choice = self.decide(&decision, pos)?;
            // The pass that would end the step: the other player's, with
            // the stack empty and nothing scripted left to do there.
            if let RunTarget::Through(t) = target
                && pos == t
                && matches!(decision.kind, DecisionKind::PriorityAction)
                && decision.player != self.state().active_player
                && self.state().stack.is_empty()
                && decision.options.get(choice as usize) == Some(&Choice::Pass)
            {
                return Ok(());
            }
            self.engine.step(choice).map_err(|e| Failure {
                line,
                message: format!("engine rejected choice: {e}"),
            })?;
            self.decisions += 1;
        }
    }

    /// A scripted action whose point has passed without firing is an
    /// authoring error or a legality bug; either way, stop. An `illegal`
    /// action whose decision was never offered at all (for example a block
    /// when the player has no untapped creature) counts as satisfied.
    fn check_overdue(&mut self, pos: Position) -> Res<()> {
        // An `illegal` line for the upkeep, which was over as the scenario
        // began, when an additional upkeep step has begun after all: it
        // would pass without being judged there.
        if pos.step == Step::Upkeep
            && self.began.turn == pos.turn
            && self.began.step > Step::Upkeep
            && let Some(a) = self.actions.iter().find(|a| {
                a.illegal
                    && a.turn == pos.turn
                    && a.step == Some(Step::Upkeep)
                    && a.upkeep.is_none()
            })
        {
            return fail(
                a.line,
                format!(
                    "illegal {} is for an upkeep step that was over when the scenario began; for an additional one give its number (`upkeep 2`)",
                    a.action.kind_name()
                ),
            );
        }
        for i in 0..self.actions.len() {
            if self.fired[i] {
                continue;
            }
            let a = &self.actions[i];
            let mut overdue = match a.step {
                Some(step) => Position { turn: a.turn, step } < pos,
                None => a.turn < pos.turn,
            };
            // `combat N`: not before that combat phase, and past it once a
            // later one has begun or the turn's ending phase has.
            if let Some(n) = a.combat
                && a.turn == pos.turn
            {
                let combats = self.state().combats_this_turn;
                overdue = combats > n
                    || (combats == n && overdue)
                    || pos.step >= antikythera_core::turn::Step::End;
            }
            // `upkeep N`: the same, for an upkeep step that may come after
            // the main phases.
            if let Some(n) = a.upkeep
                && a.turn == pos.turn
            {
                let upkeeps = self.state().upkeeps_this_turn;
                overdue = upkeeps > n
                    || (upkeeps == n && overdue)
                    || pos.step >= antikythera_core::turn::Step::End;
            }
            // Lenient: an attack or block there was no legal way to make is
            // not made, as in XMage.
            let unable =
                self.lenient_combat && matches!(a.action, Action::Attack(_) | Action::Block { .. });
            // One never judged proves nothing: a line above it was still
            // to come whenever its player had priority.
            if overdue && a.illegal && self.held.contains(&i) {
                return fail(
                    a.line,
                    format!(
                        "illegal {} was never judged: a line above it was still to come whenever {} had priority there; put it in a later step",
                        a.action.kind_name(),
                        player_name(a.player)
                    ),
                );
            }
            if overdue && (a.illegal || unable) {
                self.fired[i] = true;
                continue;
            }
            if overdue {
                return fail(
                    a.line,
                    format!(
                        "scripted {} for {} at turn {}{} was never offered a decision there (now at turn {} {})",
                        a.action.kind_name(),
                        player_name(a.player),
                        a.turn,
                        a.step
                            .map_or(String::new(), |s| format!(" {}", step_name(s))),
                        pos.turn,
                        step_name(pos.step)
                    ),
                );
            }
        }
        Ok(())
    }

    /// Indices of unfired actions for `player` at `pos` whose action matches `pred`.
    fn matching(
        &self,
        player: PlayerId,
        pos: Position,
        any_step: bool,
        pred: impl Fn(&Action) -> bool,
    ) -> Vec<usize> {
        self.actions
            .iter()
            .enumerate()
            .filter(|(i, a)| {
                !self.fired[*i]
                    && a.player == player
                    && a.turn == pos.turn
                    && a.combat.is_none_or(|n| self.state().combats_this_turn == n)
                    && a.upkeep.is_none_or(|n| self.state().upkeeps_this_turn == n)
                    && (if any_step {
                        a.step.is_none() || a.step == Some(pos.step)
                    } else {
                        a.step == Some(pos.step)
                    })
                    && pred(&a.action)
            })
            .map(|(i, _)| i)
            .collect()
    }

    #[allow(clippy::too_many_lines)] // one arm per decision kind
    fn decide(&mut self, d: &Decision, pos: Position) -> Res<ChoiceId> {
        if let DecisionKind::LoopCount
        | DecisionKind::LoopResponse { .. }
        | DecisionKind::LoopPlace { .. } = d.kind
        {
            return self.choose_loop(d, pos);
        }
        if let Some((line, way)) = self.pending_way.take() {
            return match d.labels.iter().position(|l| l.ends_with(way)) {
                Some(i) => Ok(idx_u32(i)),
                None => fail(line, format!("the effect doesn't offer the cast \"{way}\"")),
            };
        }
        self.take_chosen_line(d, pos);
        if let DecisionKind::ChooseTarget { index, .. } = d.kind {
            self.check_target_asked(Some(index))?;
        }
        if let Some(c) = self.queued_choice(d)? {
            // `answer A: yes` to the kicker the line scripts too.
            if matches!(d.kind, DecisionKind::Kicker { .. })
                && d.options.get(c as usize) == Some(&Choice::Accept)
            {
                self.pending_kicked = false;
            }
            return Ok(c);
        }
        // A scry's order is asked straight after its cards.
        if !matches!(
            d.kind,
            DecisionKind::Scry { .. }
                | DecisionKind::Surveil { .. }
                | DecisionKind::ScryOrder { .. }
                | DecisionKind::ChooseCard
        ) {
            self.scry_script = None;
        }
        match d.kind {
            DecisionKind::Mulligan => Ok(index_of(d, &Choice::Keep).unwrap_or(0)),
            // Bottom nothing; keep everything on top; put nothing in the
            // graveyard; pay a counter's ransom.
            DecisionKind::Scry { .. } | DecisionKind::Surveil { .. } => self.choose_down(d, pos),
            // The order of a scry's piles: as its line gives (`in order`,
            // `top ...`); unscripted, as they are.
            DecisionKind::ScryOrder { bottom } => self.choose_scry_order(d, pos, bottom),
            DecisionKind::ChooseCard
                if self
                    .scry_script
                    .as_ref()
                    .is_some_and(|s| s.each && !s.top.is_empty()) =>
            {
                self.choose_top_each(d)
            }
            DecisionKind::Bottom => Ok(0),
            // What to sacrifice or return for an effect ("return another
            // permanent you control to its owner's hand", "sacrifice a
            // creature"), and the card a library search finds: `choose
            // "Hill Giant"`; unscripted, the first option.
            // "You may put a creature card from your hand onto the
            // battlefield": `choose "Hill Giant"`, `choose done`.
            // "Reveal a card from your hand or the top card of your
            // library": `choose "Hill Giant"`.
            DecisionKind::Edict
            | DecisionKind::SearchLibrary
            | DecisionKind::PutFromHand
            | DecisionKind::RevealHandOrTop => {
                self.choose_offered(d, pos)
            }
            // `decline "Owlin Shieldmage"`: don't pay its ward cost. The
            // decision names the spell being countered; so may the line.
            DecisionKind::PayOrCounter { def } => {
                let def = self
                    .resolving_def()
                    .filter(|r| self.has_you_may(d.player, pos, *r))
                    .unwrap_or(def);
                self.you_may(d, pos, def)
            }
            DecisionKind::CastFromExile { card } => Ok(self.cast_from_exile(d, pos, card)),
            DecisionKind::PriorityAction => {
                self.check_payment_done()?;
                self.priority_action(d, pos)
            }
            DecisionKind::PayMana { .. } => self.choose_payment(d, pos),
            DecisionKind::ChooseTarget { spell, index } => {
                // The next spell an effect casts as it finishes.
                if index == 0
                    && self.pending_targets.is_none()
                    && let Some(next) = self.queued_targets.pop_front()
                {
                    self.pending_targets = Some(next);
                }
                // Optional targets ("up to two") past the scripted ones are
                // declined.
                if let Some(done) = index_of(d, &Choice::Done)
                    && self.state().objects[spell].kind != ObjKind::Ability
                    && self
                        .pending_targets
                        .as_ref()
                        .is_none_or(|t| index >= t.len() || matches!(t[index], TargetRef::None))
                {
                    // `none`: declined; the rest stay scripted.
                    if self
                        .pending_targets
                        .as_ref()
                        .is_some_and(|t| index + 1 < t.len())
                    {
                        return Ok(done);
                    }
                    self.pending_targets = None;
                    return Ok(done);
                }
                // A variable group of a triggered ability past its scripted
                // targets (CR 601.2c): no more.
                if let Some(done) = index_of(d, &Choice::Done)
                    && self.targets_done == Some(spell)
                {
                    return Ok(done);
                }
                if self.state().objects[spell].kind == ObjKind::Ability {
                    self.choose_ability_target(d, spell, index, pos)
                } else {
                    // A spell an effect chose to cast ("you may cast an
                    // artifact, instant, or sorcery spell from your
                    // graveyard": `choose "Shock"`): a `cast "Shock"
                    // targeting ...` line at this point gives its targets.
                    if index == 0 && self.pending_targets.is_none() {
                        let name = self.state().name_of(spell).to_string();
                        self.cast_chosen(d, pos, &name);
                    }
                    self.choose_target(d, index)
                }
            }
            DecisionKind::DeclareAttackers => self.declare_attackers(d, pos),
            DecisionKind::DeclareBlockers => self.declare_blockers(d, pos),
            DecisionKind::AssignCombatDamage { attacker } => self.assign_damage(d, pos, attacker),
            DecisionKind::Discard => self.discard(d, pos),
            DecisionKind::OrderTriggers => Ok(self.order_triggers(d, pos)),
            DecisionKind::ChooseReplacement => Ok(self.choose_replacement(d, pos)),
            DecisionKind::LegendRule => Ok(self.keep_legend(d, pos)),
            DecisionKind::ChooseMode { .. } => self.choose_mode(d, pos),
            // X chosen as an effect resolves ("you may pay {X}"):
            // `choose "3"`.
            DecisionKind::ChooseX { .. }
                if self.pending_x.is_none()
                    && !self
                        .matching(d.player, pos, true, |a| matches!(a, Action::Choose(_)))
                        .is_empty() =>
            {
                self.choose_named(d, pos)
            }
            // The second of two replicate costs (CR 702.56b).
            DecisionKind::Replicate { .. } if self.pending_x.is_none() => {
                self.pending_x = self.pending_kicks.take();
                self.choose_x(d)
            }
            DecisionKind::Multikicker { .. } if self.pending_kicks.is_some() => {
                let x = self.pending_x.replace(self.pending_kicks.take().unwrap_or(0));
                let r = self.choose_x(d);
                self.pending_x = x;
                r
            }
            DecisionKind::ChooseX { .. }
            | DecisionKind::Replicate { .. }
            | DecisionKind::Multikicker { .. } => self.choose_x(d),
            DecisionKind::Divide { .. } => self.choose_division(d),
            DecisionKind::LoopCount
            | DecisionKind::LoopResponse { .. }
            | DecisionKind::LoopPlace { .. } => self.choose_loop(d, pos),
            DecisionKind::PhyrexianLife { .. } => self.choose_life(d),
            DecisionKind::ChooseSacrifice { .. } => self.choose_cost(d, "sacrifice"),
            DecisionKind::ChooseDiscardCost { .. } => self.choose_cost(d, "discard"),
            DecisionKind::ChooseAttackTarget { attacker } => self.choose_attack_target(d, attacker),
            // "On their choice of the top or bottom": `accept` is the top.
            DecisionKind::YouMay { def } | DecisionKind::TopOrBottom { def } => {
                self.you_may(d, pos, def)
            }
            DecisionKind::ChooseCopy => self.choose_copy(d, pos),
            // "Ward—Sacrifice a creature.", "... unless they sacrifice a
            // nonland permanent": `accept "Vein Ripper"` sacrifices (the
            // permanent is then `choose "X"`), `decline` takes the
            // penalty; unscripted, the first option.
            DecisionKind::ChooseOption { def }
                if d.options.first() == Some(&Choice::Mode(0))
                    && d.options.last() == Some(&Choice::Mode(2))
                    && self.has_you_may(d.player, pos, def) =>
            {
                let accept = self.you_may_answer(d.player, pos, def);
                let want = if accept { Choice::Mode(0) } else { Choice::Mode(2) };
                Ok(index_of(d, &want).unwrap_or(0))
            }
            DecisionKind::ChooseColor
            | DecisionKind::ChooseType
            | DecisionKind::ChooseCard
            | DecisionKind::ChooseOption { .. }
            // A copy's new targets (CR 707.10c): `choose "Hill Giant"`;
            // unscripted, it keeps the copied ones.
            | DecisionKind::CopyTarget { .. }
            // An attacker joins the band being formed (CR 702.22c):
            // `choose "Grizzly Bears"`; unscripted, no band.
            | DecisionKind::FormBand { .. } => self.choose_named(d, pos),
            // "Buyback—Sacrifice a land.": `kicked sacrificing "Forest"`.
            DecisionKind::Buyback { .. }
                if self.pending_kicked
                    && d.options.iter().any(|c| matches!(c, Choice::Sacrifice(_))) =>
            {
                self.pending_kicked = false;
                self.choose_cost(d, "sacrifice")
            }
            // `kicked` also pays buyback (an optional additional cost).
            DecisionKind::Kicker { .. }
            | DecisionKind::Buyback { .. }
            | DecisionKind::Offspring { .. }
            // ... and an optional additional cost ("you may collect
            // evidence 6").
            | DecisionKind::OptionalCost { .. } => Ok(self.choose_kicker(d)),
            DecisionKind::ChooseAdditionalCost { .. } => {
                let want = Choice::Mode(usize::from(std::mem::take(&mut self.pending_other_cost)));
                Ok(index_of(d, &want).unwrap_or(0))
            }
            DecisionKind::Bargain { .. } | DecisionKind::Casualty { .. } => self.choose_bargain(d),
            DecisionKind::Splice { .. } => self.choose_splice(d),
            DecisionKind::Conspire { .. }
            | DecisionKind::Teamwork { .. }
            | DecisionKind::Gift { .. } => {
                let want = if std::mem::take(&mut self.pending_conspired) {
                    Choice::Accept
                } else {
                    Choice::Decline
                };
                Ok(index_of(d, &want).unwrap_or(0))
            }
        }
    }

    /// A question about a loop (CR 732): as the player's next `loop` line
    /// says; unscripted, the loop isn't repeated, and an opponent accepts.
    fn choose_loop(&mut self, d: &Decision, pos: Position) -> Res<ChoiceId> {
        if let DecisionKind::LoopPlace { .. } = d.kind {
            let at = std::mem::replace(&mut self.loop_place, 1);
            return index_of(d, &Choice::Mode(at - 1))
                .ok_or_else(|| self.unexpected(d, &format!("no place {at} to stop the loop at")));
        }
        let idxs = self.matching(d.player, pos, true, |a| matches!(a, Action::Loop { .. }));
        let Some(&i) = idxs.first() else {
            return Ok(0);
        };
        let line = self.actions[i].line;
        if self.actions[i].illegal {
            return fail(line, "the loop can be repeated here");
        }
        self.fired[i] = true;
        let Action::Loop { times, at } = self.actions[i].action else {
            unreachable!()
        };
        self.loop_place = at;
        index_of(d, &Choice::X(times)).ok_or_else(|| Failure {
            line,
            message: format!(
                "{times} is not a number offered for the loop (there are {})",
                d.options.len() - 1
            ),
        })
    }

    /// Whether to kick the spell being cast: yes if scripted `kicked`
    /// (set by the cast line, or by `take_costs` for a spell an effect
    /// casts), otherwise no.
    fn choose_kicker(&mut self, d: &Decision) -> ChoiceId {
        let kicked = std::mem::take(&mut self.pending_kicked);
        let want = if kicked {
            Choice::Accept
        } else {
            Choice::Decline
        };
        index_of(d, &want).unwrap_or(0)
    }

    /// What an attacker attacks: the scripted `at` target, else the player
    /// (the engine's first option).
    fn choose_attack_target(&mut self, d: &Decision, attacker: ObjId) -> Res<ChoiceId> {
        let Some(i) = self
            .attack_targets
            .iter()
            .position(|(a, ..)| *a == attacker)
        else {
            // Lenient: XMage's attackers attack the player unless told
            // otherwise.
            let player = d.options.iter().position(|c| {
                self.lenient_combat && matches!(c, Choice::AttackTarget(Target::Player(_)))
            });
            return Ok(player.map_or(0, idx_u32));
        };
        let (_, tr, illegal) = self.attack_targets.remove(i);
        let line = self.line_of_kind(self.position(), d.player, "attack");
        let t = self.resolve_target(line, &tr)?;
        // `illegal attack "X" at "Y"`: X attacks, but not Y.
        if illegal {
            if index_of(d, &Choice::AttackTarget(t)).is_some() {
                return fail(
                    line,
                    format!(
                        "{} attacking {} was legal but the scenario says it must not be",
                        self.state().name_of(attacker),
                        self.describe_target(t)
                    ),
                );
            }
            return Ok(0);
        }
        index_of(d, &Choice::AttackTarget(t)).ok_or_else(|| Failure {
            line,
            message: format!(
                "{} cannot attack {}; options: {}",
                self.state().name_of(attacker),
                self.describe_target(t),
                self.describe_options(d)
            ),
        })
    }

    /// The division of the spell being cast (CR 601.2d): the scripted
    /// `dividing N, M`, else the engine's first.
    fn choose_division(&mut self, d: &Decision) -> Res<ChoiceId> {
        let parts = std::mem::take(&mut self.pending_division);
        if parts.is_empty() {
            return Ok(0);
        }
        let line = self.current_cast_line();
        index_of(d, &Choice::Divide(parts.clone())).ok_or_else(|| Failure {
            line,
            message: format!(
                "dividing {parts:?} is not legal; options: {}",
                self.describe_options(d)
            ),
        })
    }

    /// How many Phyrexian symbols of the spell being cast are paid with
    /// life: the scripted `paying_life N`, else the fewest.
    fn choose_life(&mut self, d: &Decision) -> Res<ChoiceId> {
        // Lenient: with life for every symbol, as XMage's test player.
        if self.lenient_targets && self.pending_life.is_none() {
            return Ok(idx_u32(d.options.len().saturating_sub(1)));
        }
        let Some(n) = self.pending_life.take() else {
            return Ok(0);
        };
        let line = self.current_cast_line();
        index_of(d, &Choice::X(n)).ok_or_else(|| Failure {
            line,
            message: format!(
                "{n} Phyrexian symbol(s) cannot be paid with life; available: {}",
                self.describe_options(d)
            ),
        })
    }

    /// Remember the life total a scripted `paying_life N` comes off.
    fn note_life_before(&mut self, p: PlayerId) {
        self.life_before = self.pending_life.map(|_| (p, self.state().player(p).life));
    }

    /// `paying_life N` that the engine never asked about: nothing to say
    /// when paying N symbols with life was the only way to pay (the life
    /// is gone), else the cast went ahead without it.
    fn check_life_paid(&mut self) -> Res<()> {
        let (Some((p, before)), Some(n)) = (self.life_before.take(), self.pending_life) else {
            return Ok(());
        };
        self.pending_life = None;
        let paid = before - self.state().player(p).life;
        if n == 0 || i64::from(paid) >= 2 * i64::from(n) {
            return Ok(());
        }
        fail(
            self.current_cast_line().max(self.current_ability_line()),
            format!(
                "`paying_life {n}` was never asked for: {} life was paid",
                paid.max(0)
            ),
        )
    }

    /// The `cast` line of a spell an effect casts: a modifier that nothing
    /// asked for by the next priority decision was not applied (a kicker
    /// that couldn't be paid, a mode asked before the line was reached), so
    /// the line fails rather than the spell being cast without it. (On a
    /// spell cast at priority, `kicked` is also how a scenario checks that
    /// an optional cost can't be paid.)
    fn check_modifiers(&mut self) -> Res<()> {
        for (i, by_effect) in std::mem::take(&mut self.cast_lines) {
            if !by_effect {
                continue;
            }
            let a = &self.actions[i];
            let Action::Cast {
                name,
                kicked,
                mode,
                x,
                kicks,
                other_cost,
                conspired,
                splice,
                life,
                ..
            } = &a.action
            else {
                continue;
            };
            let left = [
                // (`gift` sets it too, asked as `conspired` is.)
                ("kicked", *kicked && !*conspired && self.pending_kicked),
                ("mode", mode.is_some() && self.pending_mode.is_some()),
                ("x", x.is_some() && self.pending_x.is_some()),
                (
                    "multikicked",
                    kicks.is_some() && self.pending_kicks.is_some(),
                ),
                ("other_cost", *other_cost && self.pending_other_cost),
                (
                    "conspired`, `teamwork` or `gift",
                    *conspired && self.pending_conspired,
                ),
                ("splicing", !splice.is_empty()),
                ("paying_life", life.is_some()),
            ];
            if let Some((what, _)) = left.iter().find(|(_, l)| *l) {
                return fail(
                    a.line,
                    format!("\"{name}\" was cast without `{what}`: it was never asked for"),
                );
            }
        }
        Ok(())
    }

    /// X for the spell being cast: the scripted `x N`, else 0.
    fn choose_x(&mut self, d: &Decision) -> Res<ChoiceId> {
        let Some(x) = self.pending_x.take() else {
            // Lenient: the greatest there is, as XMage's test player.
            if self.lenient_targets && matches!(d.kind, DecisionKind::ChooseX { .. }) {
                return Ok(idx_u32(d.options.len().saturating_sub(1)));
            }
            return Ok(0);
        };
        let line = self.current_cast_line();
        index_of(d, &Choice::X(x)).ok_or_else(|| Failure {
            line,
            message: format!(
                "X = {x} cannot be paid for; available: {}",
                self.describe_options(d)
            ),
        })
    }

    /// The permanent to sacrifice or the card to discard as an additional
    /// cost of the spell being cast: the scripted one, else the engine's
    /// first option.
    fn choose_cost(&mut self, d: &Decision, what: &str) -> Res<ChoiceId> {
        let pending = if what == "sacrifice" {
            self.pending_sacrifice.take()
        } else {
            self.pending_discard.take()
        };
        let Some(name) = pending else {
            return Ok(0);
        };
        let line = self.current_cast_line();
        let found = d.options.iter().position(|c| match c {
            Choice::Sacrifice(id) => self.state().name_of(*id) == name,
            Choice::Discard { def, .. } => self.state().pool.get(*def).name == name,
            _ => false,
        });
        found.map(idx_u32).ok_or_else(|| Failure {
            line,
            message: format!(
                "cannot {what} \"{name}\"; available: {}",
                self.describe_options(d)
            ),
        })
    }

    /// The next scripted `splicing` card, else no (more) splicing.
    fn choose_splice(&mut self, d: &Decision) -> Res<ChoiceId> {
        if !self.refused_splice.is_empty() {
            let names = std::mem::take(&mut self.refused_splice);
            let st = self.state();
            for name in names {
                if d.options.iter().any(
                    |c| matches!(c, Choice::Discard { def, .. } if st.pool.get(*def).name == name),
                ) {
                    return fail(
                        self.current_cast_line(),
                        format!("\"{name}\" could be spliced but the scenario says it must not be"),
                    );
                }
            }
            return Ok(index_of(d, &Choice::Done).unwrap_or(0));
        }
        if self.pending_splice.is_empty() {
            return Ok(index_of(d, &Choice::Done).unwrap_or(0));
        }
        let name = self.pending_splice.remove(0);
        let st = self.state();
        d.options
            .iter()
            .position(
                |c| matches!(c, Choice::Discard { def, .. } if st.pool.get(*def).name == name),
            )
            .map(|i| ChoiceId::try_from(i).unwrap_or(0))
            .ok_or_else(|| Failure {
                line: self.current_cast_line(),
                message: format!(
                    "\"{name}\" cannot be spliced; options: {}",
                    self.describe_options(d)
                ),
            })
    }

    /// Whether to bargain the spell being cast (CR 702.166a): with the
    /// scripted `sacrificing` permanent; unscripted, not.
    fn choose_bargain(&mut self, d: &Decision) -> Res<ChoiceId> {
        if self.pending_sacrifice.is_some() {
            return self.choose_cost(d, "sacrifice");
        }
        Ok(index_of(d, &Choice::Decline).unwrap_or(0))
    }

    /// Whether the special action `i` waits for a line above it at the same
    /// point: a play, cast, activation, `wait` or `check` not made yet. A
    /// legal one waits for its own player's lines, an `illegal` one for the
    /// other player's too. A `wait` is over once the stack is empty.
    fn held_back(&self, i: usize, pos: Position) -> bool {
        let a = &self.actions[i];
        self.actions[..i].iter().zip(&self.fired).any(|(b, fired)| {
            !*fired
                && b.turn == a.turn
                && b.combat == a.combat
                && b.upkeep == a.upkeep
                && (b.player == a.player || a.illegal)
                && b.step.is_some_and(|s| {
                    a.step.is_none_or(|t| s == t)
                        && Position {
                            turn: b.turn,
                            step: s,
                        } >= pos
                })
                && match b.action {
                    Action::Play(_)
                    | Action::Cast { .. }
                    | Action::Activate { .. }
                    | Action::Check(_) => true,
                    Action::Loop { .. } => !b.illegal,
                    Action::Wait | Action::WaitOne => !self.state().stack.is_empty(),
                    _ => false,
                }
        })
    }

    /// The mode of the modal spell being cast: the one scripted with
    /// `mode N`, else the engine's first option.
    fn choose_mode(&mut self, d: &Decision, pos: Position) -> Res<ChoiceId> {
        if self.pending_mode.is_none()
            && let DecisionKind::ChooseMode { spell } = d.kind
        {
            self.pending_mode = self.trigger_mode(d, spell, pos);
        }
        let Some(m) = self.pending_mode.take() else {
            return Ok(0);
        };
        let line = self.current_cast_line();
        index_of(d, &Choice::Mode(m - 1)).ok_or_else(|| Failure {
            line,
            message: format!(
                "mode {m} is not available (it may lack a target); available: {}",
                self.describe_options(d)
            ),
        })
    }

    /// The mode scripted for a modal triggered ability put on the stack
    /// without an ordering decision: its `trigger "Source" mode N` line's
    /// (fired now if it scripts no targets; otherwise as its targets are
    /// chosen).
    fn trigger_mode(&mut self, d: &Decision, ability: ObjId, pos: Position) -> Option<usize> {
        let st = self.state();
        let o = st.objects.get(ability)?;
        if o.kind != ObjKind::Ability {
            return None;
        }
        let source = o
            .ability
            .map(|a| st.name_of_or_lki(a.source).to_string())
            .unwrap_or_default();
        let idxs = self.matching(
            d.player,
            pos,
            true,
            |a| matches!(a, Action::Trigger { source: s, .. } if *s == source),
        );
        let i = *idxs.first()?;
        let Action::Trigger { mode, targets, .. } = &self.actions[i].action else {
            unreachable!()
        };
        let mode = *mode;
        if targets.is_empty() {
            self.fired[i] = true;
        }
        mode
    }

    /// A "you may" of `def`: the first unfired scripted `accept`/`decline`
    /// naming the card decides; otherwise yes.
    fn you_may(
        &mut self,
        d: &Decision,
        pos: Position,
        def: antikythera_core::card::CardRef,
    ) -> Res<ChoiceId> {
        let card = self.state().pool.get(def).name.clone();
        let idxs = self.matching(
            d.player,
            pos,
            true,
            |a| matches!(a, Action::YouMay { name, .. } if *name == card),
        );
        if let Some(&i) = idxs.first() {
            self.fired[i] = true;
            let Action::YouMay { accept, .. } = &self.actions[i].action else {
                unreachable!()
            };
            let want = if *accept {
                Choice::Accept
            } else {
                Choice::Decline
            };
            return index_of(d, &want).ok_or_else(|| Failure {
                line: self.actions[i].line,
                message: format!(
                    "\"{card}\" offers no such answer here; options: {}",
                    self.describe_options(d)
                ),
            });
        }
        Ok(0)
    }

    /// The card whose spell or ability is resolving: a decision made on the
    /// way is asked with it still on top of the stack.
    fn resolving_def(&self) -> Option<CardRef> {
        let st = self.state();
        let top = st.objects.get(*st.stack.last()?)?;
        let Some(ability) = top.ability else {
            return Some(top.def);
        };
        st.objects
            .get(ability.source)
            .map(|o| o.def)
            .or_else(|| st.lki.get(&ability.source).map(|l| l.object.def))
    }

    /// Whether an unfired `accept`/`decline` of that card is scripted here.
    fn has_you_may(
        &self,
        player: PlayerId,
        pos: Position,
        def: antikythera_core::card::CardRef,
    ) -> bool {
        let card = self.state().pool.get(def).name.clone();
        !self
            .matching(
                player,
                pos,
                true,
                |a| matches!(a, Action::YouMay { name, .. } if *name == card),
            )
            .is_empty()
    }

    /// Fires the first such `accept`/`decline` and returns whether it
    /// accepts.
    fn you_may_answer(
        &mut self,
        player: PlayerId,
        pos: Position,
        def: antikythera_core::card::CardRef,
    ) -> bool {
        let card = self.state().pool.get(def).name.clone();
        let idxs = self.matching(
            player,
            pos,
            true,
            |a| matches!(a, Action::YouMay { name, .. } if *name == card),
        );
        let Some(&i) = idxs.first() else {
            return true;
        };
        self.fired[i] = true;
        matches!(self.actions[i].action, Action::YouMay { accept: true, .. })
    }

    /// A color or type: the first unfired scripted `choose` decides;
    /// otherwise the engine's first option.
    fn choose_named(&mut self, d: &Decision, pos: Position) -> Res<ChoiceId> {
        let idxs = self.matching(d.player, pos, true, |a| matches!(a, Action::Choose(_)));
        let Some(&i) = idxs.first() else {
            return Ok(0);
        };
        self.fired[i] = true;
        let a = self.actions[i].clone();
        let Action::Choose(want) = &a.action else {
            unreachable!()
        };
        let found = d
            .options
            .iter()
            .position(|c| {
                self.describe_choice(c).eq_ignore_ascii_case(want)
                    || self.choice_name(c).is_some_and(|n| n == want.as_str())
            })
            // A labeled option by its label: `choose "land"` (Storage
            // Matrix's artifact, creature, or land).
            .or_else(|| label_named(d, want));
        // `illegal ... choose X`: X must not be offered; the engine's first
        // option is taken instead.
        if a.illegal {
            return match found {
                None => Ok(0),
                Some(_) => Err(Failure {
                    line: a.line,
                    message: format!("\"{want}\" can be chosen here"),
                }),
            };
        }
        found.map(idx_u32).ok_or_else(|| Failure {
            line: a.line,
            message: format!(
                "\"{want}\" cannot be chosen here; options: {}",
                self.describe_options(d)
            ),
        })
    }

    /// `choose "X"` where the engine would otherwise take its first option:
    /// the first unfired scripted `choose` naming one of the options
    /// fires; one naming none of them is left for a later decision. With
    /// none, the first option. At a library search, an `illegal ...
    /// choose X` checks that X is not among the cards offered.
    fn choose_offered(&mut self, d: &Decision, pos: Position) -> Res<ChoiceId> {
        let idxs = self.matching(d.player, pos, true, |a| matches!(a, Action::Choose(_)));
        for i in idxs {
            let Action::Choose(want) = &self.actions[i].action else {
                unreachable!()
            };
            // `choose done` at a library search for "up to N" cards stops
            // finding more (the decision's "decline" option), as it ends
            // other choices that can be ended.
            let search = matches!(d.kind, DecisionKind::SearchLibrary);
            let found = d.options.iter().position(|c| {
                self.describe_choice(c).eq_ignore_ascii_case(want)
                    || self.choice_name(c).is_some_and(|n| n == want.as_str())
                    || (search && matches!(c, Choice::Decline) && want.eq_ignore_ascii_case("done"))
            });
            if self.actions[i].illegal && matches!(d.kind, DecisionKind::SearchLibrary) {
                self.fired[i] = true;
                if found.is_some() {
                    return Err(Failure {
                        line: self.actions[i].line,
                        message: format!("\"{want}\" can be chosen here"),
                    });
                }
                continue;
            }
            if let Some(k) = found {
                self.fired[i] = true;
                return Ok(idx_u32(k));
            }
        }
        Ok(0)
    }

    /// Scry or surveil (CR 701.18a, 701.42a): the first unfired scripted
    /// `scry`/`surveil` line of that kind names the cards that go down,
    /// in any order; unscripted, all stay on top.
    fn choose_down(&mut self, d: &Decision, pos: Position) -> Res<ChoiceId> {
        let surveil = matches!(d.kind, DecisionKind::Surveil { .. });
        if let DecisionKind::Scry { count } | DecisionKind::Surveil { count } = d.kind
            && count > antikythera_core::decision::SCRY_SUBSETS_MAX
        {
            return self.choose_down_each(d, pos, surveil);
        }
        self.scry_script = None;
        let scripted = self.matching(
            d.player,
            pos,
            true,
            |a| matches!(a, Action::Down { surveil: s, .. } if *s == surveil),
        );
        let Some(&i) = scripted.first() else {
            return Ok(0);
        };
        self.fired[i] = true;
        let a = self.actions[i].clone();
        let Action::Down {
            cards,
            in_order,
            top,
            ..
        } = &a.action
        else {
            unreachable!()
        };
        self.scry_script = Some(ScryScript {
            line: a.line,
            bottom: if *in_order { cards.clone() } else { Vec::new() },
            top: top.clone(),
            each: false,
        });
        let mut want: Vec<String> = cards.clone();
        want.sort();
        let found = d.options.iter().position(|c| match c {
            Choice::ScryBottom(ids) | Choice::SurveilGraveyard(ids) => {
                let mut names: Vec<String> = ids
                    .iter()
                    .map(|id| self.state().name_of(*id).to_string())
                    .collect();
                names.sort();
                names == want
            }
            _ => false,
        });
        let k = found.ok_or_else(|| Failure {
            line: a.line,
            message: format!(
                "{} {cards:?} is not possible here; options: {}",
                a.action.kind_name(),
                self.describe_options(d)
            ),
        })?;
        // `top` names only cards kept: those looked at (the last option
        // puts every one down) but not put down.
        if !top.is_empty() {
            let ids = |c: Option<&Choice>| match c {
                Some(Choice::ScryBottom(ids) | Choice::SurveilGraveyard(ids)) => ids.clone(),
                _ => Vec::new(),
            };
            let down = ids(d.options.get(k));
            let mut kept: Vec<&str> = ids(d.options.last())
                .into_iter()
                .filter(|id| !down.contains(id))
                .map(|id| self.state().name_of(id))
                .collect();
            for name in top {
                let Some(at) = kept.iter().position(|n| *n == name.as_str()) else {
                    return Err(Failure {
                        line: a.line,
                        message: format!("top {name:?} is not a card kept on top"),
                    });
                };
                kept.remove(at);
            }
        }
        Ok(idx_u32(k))
    }

    /// A scry or surveil asked a card at a time: the scripted line's
    /// cards in its order (the order a scry puts them on the bottom), then
    /// none for the rest, as unscripted.
    fn choose_down_each(&mut self, d: &Decision, pos: Position, surveil: bool) -> Res<ChoiceId> {
        let i = match self.down_progress {
            Some((i, _)) if !self.fired[i] => i,
            _ => {
                let scripted = self.matching(
                    d.player,
                    pos,
                    true,
                    |a| matches!(a, Action::Down { surveil: s, .. } if *s == surveil),
                );
                let Some(&i) = scripted.first() else {
                    return Ok(0);
                };
                self.scry_script = None;
                self.down_progress = Some((i, 0));
                i
            }
        };
        let done = self.down_progress.map_or(0, |(_, n)| n);
        let a = self.actions[i].clone();
        let Action::Down { cards, top, .. } = &a.action else {
            unreachable!()
        };
        // The kept cards are then ordered from the line's `top`.
        let script = ScryScript {
            line: a.line,
            bottom: Vec::new(),
            top: top.clone(),
            each: true,
        };
        let Some(want) = cards.get(done) else {
            self.fired[i] = true;
            self.down_progress = None;
            self.scry_script = Some(script);
            return Ok(0);
        };
        let found = d.options.iter().position(|c| match c {
            Choice::ScryBottom(ids) | Choice::SurveilGraveyard(ids) => {
                ids.len() == 1 && self.state().name_of(ids[0]) == want.as_str()
            }
            _ => false,
        });
        match found {
            Some(k) => {
                // The last of its cards: the rest stay, unscripted.
                if done + 1 == cards.len() {
                    self.fired[i] = true;
                    self.down_progress = None;
                    self.scry_script = Some(script);
                } else {
                    self.down_progress = Some((i, done + 1));
                }
                Ok(idx_u32(k))
            }
            None => Err(Failure {
                line: a.line,
                message: format!(
                    "{} {want:?} is not possible here; options: {}",
                    a.action.kind_name(),
                    self.describe_options(d)
                ),
            }),
        }
    }

    /// The order of a scry's pile of up to four cards
    /// (`DecisionKind::ScryOrder`): the first order whose cards begin with
    /// those its line names for that pile; none named, as they are.
    fn choose_scry_order(&mut self, d: &Decision, pos: Position, bottom: bool) -> Res<ChoiceId> {
        // "Look at the top three cards of your library, then put them back
        // in any order" (Ponder) asks only the order: `scry none top ...`.
        if self.scry_script.is_none()
            && !bottom
            && let Some(&i) = self
                .matching(d.player, pos, true, |a| {
                    matches!(a, Action::Down { surveil: false, cards, top, .. }
                        if cards.is_empty() && !top.is_empty())
                })
                .first()
            && let Action::Down { top, .. } = &self.actions[i].action
        {
            self.scry_script = Some(ScryScript {
                line: self.actions[i].line,
                bottom: Vec::new(),
                top: top.clone(),
                each: false,
            });
            self.fired[i] = true;
        }
        let Some(script) = self.scry_script.clone() else {
            return Ok(0);
        };
        // The bottom is asked first, then the top.
        let want = if bottom {
            script.bottom
        } else {
            self.scry_script = None;
            script.top
        };
        if want.is_empty() {
            return Ok(0);
        }
        let found = d.options.iter().position(|c| match c {
            Choice::Order(ids) => {
                ids.len() >= want.len()
                    && ids
                        .iter()
                        .zip(&want)
                        .all(|(id, w)| self.state().name_of(*id) == w.as_str())
            }
            _ => false,
        });
        found.map(idx_u32).ok_or_else(|| Failure {
            line: script.line,
            message: format!(
                "the {} order {want:?} is not possible here; options: {}",
                if bottom { "bottom" } else { "top" },
                self.describe_options(d)
            ),
        })
    }

    /// The next card, from the top down, of the kept cards of a scry of
    /// more than four, from its line's `top`.
    fn choose_top_each(&mut self, d: &Decision) -> Res<ChoiceId> {
        let Some(script) = self.scry_script.as_mut() else {
            return Ok(0);
        };
        let want = script.top.remove(0);
        let line = script.line;
        if script.top.is_empty() {
            self.scry_script = None;
        }
        let found = d.options.iter().position(|c| {
            matches!(c, Choice::Target(Target::Object(id)) if self.state().name_of(*id) == want.as_str())
        });
        found.map(idx_u32).ok_or_else(|| Failure {
            line,
            message: format!(
                "top {want:?} is not possible here; options: {}",
                self.describe_options(d)
            ),
        })
    }

    /// What `choose` may name besides the option's description: the card
    /// an effect acts on ("Grizzly Bears"), or an alternative's number
    /// ("2" for `Mode(1)`).
    fn choice_name(&self, c: &Choice) -> Option<String> {
        let st = self.state();
        match c {
            // A permanent chosen as an effect resolves (bolster, populate).
            Choice::Sacrifice(id)
            | Choice::AddAttacker(id)
            | Choice::Target(antikythera_core::state::Target::Object(id)) => {
                Some(st.name_of(*id).to_string())
            }
            Choice::Discard { def, .. } => Some(st.pool.get(*def).name.clone()),
            Choice::Mode(i) => Some((i + 1).to_string()),
            Choice::X(n) => Some(n.to_string()),
            _ => None,
        }
    }

    /// What to enter as a copy of: the first unfired scripted `copy`
    /// decides; otherwise the engine's first option.
    fn choose_copy(&mut self, d: &Decision, pos: Position) -> Res<ChoiceId> {
        let idxs = self.matching(d.player, pos, true, |a| matches!(a, Action::Copy(_)));
        let Some(&i) = idxs.first() else {
            return Ok(0);
        };
        self.fired[i] = true;
        let a = self.actions[i].clone();
        let Action::Copy(what) = &a.action else {
            unreachable!()
        };
        let Some(r) = what else {
            return index_of(d, &Choice::NoCopy)
                .ok_or_else(|| self.unexpected(d, "no NoCopy option"));
        };
        let st = self.state();
        let fits = d.options.iter().enumerate().filter(|(_, c)| match c {
            Choice::CopyOf { obj, def } => {
                (st.pool.get(*def).name == r.name || st.name_of(*obj) == r.name)
                    && r.player
                        .is_none_or(|p| st.obj(*obj).is_some_and(|o| o.controller == p))
            }
            _ => false,
        });
        // The state shown is the one before the action: what isn't in it
        // yet is newer than what is.
        let age = |c: &Choice| match c {
            Choice::CopyOf { obj, .. } => st
                .obj(*obj)
                .map_or((true, None), |o| (false, Some(o.timestamp))),
            _ => (true, None),
        };
        let found = match r.pick {
            Some(Pick::Newest) => fits.max_by_key(|(_, c)| age(c)),
            Some(Pick::Oldest) => fits.min_by_key(|(_, c)| age(c)),
            Some(Pick::Any | Pick::All) | None => fits.into_iter().next(),
        }
        .map(|(i, _)| i);
        found.map(idx_u32).ok_or_else(|| Failure {
            line: a.line,
            message: format!(
                "\"{}\" cannot be copied here; options: {}",
                r.name,
                self.describe_options(d)
            ),
        })
    }

    /// The legend rule asks which permanent to keep: the first unfired
    /// scripted `keep` naming them decides; otherwise the oldest (the
    /// engine's first option).
    fn keep_legend(&mut self, d: &Decision, pos: Position) -> ChoiceId {
        let idxs = self.matching(d.player, pos, true, |a| matches!(a, Action::Keep { .. }));
        for i in idxs {
            let Action::Keep { name, newest } = &self.actions[i].action else {
                unreachable!()
            };
            // The state shown is the one before the action (the question is
            // asked mid-event), so judge by the card, and by the order the
            // engine lists them in (oldest first).
            let st = self.state();
            let mut found: Vec<usize> = d
                .options
                .iter()
                .enumerate()
                .filter(|(_, c)| {
                    matches!(c, Choice::KeepLegend { def, .. } if st.pool.get(*def).name == *name)
                })
                .map(|(k, _)| k)
                .collect();
            // Those asked about all have one name: a copy's own where it
            // keeps it (Sakashima the Impostor), which one of them that is
            // in the state shown tells.
            if found.is_empty()
                && d.options.iter().any(
                    |c| matches!(c, Choice::KeepLegend { obj, .. } if st.name_of(*obj) == *name),
                )
            {
                found = (0..d.options.len()).collect();
            }
            if found.is_empty() {
                continue;
            }
            self.fired[i] = true;
            let pick = if *newest {
                found[found.len() - 1]
            } else {
                found[0]
            };
            return idx_u32(pick);
        }
        0
    }

    /// Several replacement effects apply to one event: the first unfired
    /// scripted `apply` naming one of their sources goes first; otherwise
    /// the engine's first option.
    fn choose_replacement(&mut self, d: &Decision, pos: Position) -> ChoiceId {
        let idxs = self.matching(d.player, pos, true, |a| matches!(a, Action::Apply(_)));
        for i in idxs {
            let Action::Apply(source) = &self.actions[i].action else {
                unreachable!()
            };
            // "rebound": one of a spell's own ways to leave the stack. The
            // labels first: they tell those ways from a replacement ability
            // of the spell's own, which has only its name (Nexus of Fate).
            let found = d.labels.iter().position(|l| l == source).or_else(|| {
                d.options.iter().position(|c| match c {
                    Choice::Replacement { def, .. } => self.state().pool.get(*def).name == *source,
                    _ => false,
                })
            });
            if let Some(idx) = found {
                self.fired[i] = true;
                return idx_u32(idx);
            }
        }
        0
    }

    /// The `trigger` line `i` for `source` is supplying the targets: whether
    /// it is `illegal`, and then which of `idxs` gives the legal ones.
    fn note_illegal(&mut self, i: usize, idxs: &[usize], source: &str) {
        self.pending_illegal = self.actions[i].illegal;
        self.legal_after_illegal = self
            .pending_illegal
            .then(|| {
                idxs.iter().copied().find(|&j| {
                    j != i
                        && !self.actions[j].illegal
                        && matches!(&self.actions[j].action,
                            Action::Trigger { source: s, .. } if s == source)
                })
            })
            .flatten();
    }

    /// Several of the player's triggers wait to go on the stack: the first
    /// unfired scripted `trigger` naming the card one of them is from, or its
    /// source, goes next; otherwise the engine's first option.
    fn order_triggers(&mut self, d: &Decision, pos: Position) -> ChoiceId {
        let idxs = self.matching(d.player, pos, true, |a| matches!(a, Action::Trigger { .. }));
        for &i in &idxs {
            let a = self.actions[i].clone();
            let Action::Trigger {
                source,
                targets,
                mode,
                divide,
            } = &a.action
            else {
                unreachable!()
            };
            // The card whose ability it is, before the name its source has
            // now: Superior Spider-Man's own "When you do, exile that card"
            // and the enters trigger of the card he copied have one source,
            // named for the copied card.
            let st = self.state();
            let named = |by_card: bool| {
                d.options.iter().position(|c| match c {
                    Choice::Trigger(t) => st.pending_triggers.get(*t).is_some_and(|p| {
                        let name = if by_card {
                            st.pool.get(p.ability.def).name.as_str()
                        } else {
                            st.name_of_or_lki(p.ability.source)
                        };
                        name == source
                    }),
                    _ => false,
                })
            };
            let found = named(true).or_else(|| named(false));
            if let Some(idx) = found {
                self.fired[i] = true;
                self.pending_targets = (!targets.is_empty()).then(|| targets.clone());
                if !targets.is_empty() {
                    self.note_illegal(i, &idxs, source);
                }
                self.pending_division.clone_from(divide);
                if mode.is_some() {
                    self.pending_mode = *mode;
                }
                return idx_u32(idx);
            }
        }
        0
    }

    /// Targets for a triggered ability on the stack: those scripted with its
    /// `trigger` line (fired now if the engine put the ability on the stack
    /// without an ordering decision), else the first legal option.
    #[allow(clippy::too_many_lines)] // the scripted, illegal, and default paths
    fn choose_ability_target(
        &mut self,
        d: &Decision,
        ability: ObjId,
        index: usize,
        pos: Position,
    ) -> Res<ChoiceId> {
        if self.pending_targets.is_none() {
            let st = self.state();
            let sa = st.objects[ability].ability;
            let lines = |name: &str| {
                self.matching(
                    d.player,
                    pos,
                    true,
                    |a| matches!(a, Action::Trigger { source: s, .. } if s == name),
                )
            };
            // As `order_triggers`: the card it is from, then its source.
            let mut source = sa.map_or(String::new(), |a| st.pool.get(a.def).name.clone());
            let mut idxs = lines(&source);
            if idxs.is_empty() {
                source = sa.map_or(String::new(), |a| st.name_of_or_lki(a.source).to_string());
                idxs = lines(&source);
            }
            if let Some(&i) = idxs.first() {
                self.fired[i] = true;
                let Action::Trigger {
                    targets, divide, ..
                } = &self.actions[i].action
                else {
                    unreachable!()
                };
                self.pending_division.clone_from(divide);
                let specs = self.state().targets_of(ability);
                let (needed, optional, more) =
                    (specs.len(), optional_count(specs), unbounded(specs));
                let targets = expand_auto(targets, needed);
                if (targets.len() > needed && !more) || targets.len() + optional < needed {
                    return fail(
                        self.actions[i].line,
                        format!(
                            "\"{source}\"'s trigger takes {needed} target(s) but {} were scripted",
                            targets.len()
                        ),
                    );
                }
                self.pending_targets = Some(targets.clone());
                self.note_illegal(i, &idxs, &source);
            } else {
                return Ok(0);
            }
        }
        let line = self.current_ability_line();
        let targets = self.pending_targets.clone().unwrap_or_default();
        if index + 1 >= targets.len() {
            // Last target of this ability: the next ability starts afresh.
            self.pending_targets = None;
            self.targets_done = Some(ability);
        }
        let Some(tr) = targets.get(index) else {
            return fail(
                line,
                format!(
                    "trigger needs target #{} but only {} scripted",
                    index + 1,
                    targets.len()
                ),
            );
        };
        if matches!(tr, TargetRef::Auto) {
            if index + 1 == targets.len() {
                self.pending_targets = None;
            }
            return Ok(0);
        }
        if matches!(tr, TargetRef::None) {
            return index_of(d, &Choice::Done).ok_or_else(|| Failure {
                line,
                message: format!("target #{} can't be declined", index + 1),
            });
        }
        let t = self.target_for(d, line, tr)?;
        if index + 1 == targets.len() {
            // All chosen: a trigger that fires while the costs are paid
            // (a sacrifice, CR 601.2h) must not inherit them.
            self.pending_targets = None;
        }
        // `illegal trigger ... targeting X`: X must be refused; the first
        // legal target is taken instead. With several (`targeting X, Y`),
        // one of them must be: a legal one is taken and the next checked.
        if self.pending_illegal {
            if let Some(i) = index_of(d, &Choice::Target(t))
                && index + 1 < targets.len()
            {
                return Ok(i);
            }
            self.pending_illegal = false;
            if index_of(d, &Choice::Target(t)).is_some() {
                return fail(
                    line,
                    format!(
                        "{} was a legal target but the scenario says it must not be",
                        self.describe_target(t)
                    ),
                );
            }
            // Refused as required: a later legal line of the same source
            // gives the targets instead of the engine's first.
            let Some(j) = self.legal_after_illegal.take() else {
                return Ok(0);
            };
            self.fired[j] = true;
            let Action::Trigger {
                targets, divide, ..
            } = &self.actions[j].action
            else {
                unreachable!()
            };
            let targets = targets.clone();
            self.pending_division.clone_from(divide);
            let line = self.actions[j].line;
            // The ability is done with its targets when this line's are,
            // not the refused line's.
            let more = index + 1 < targets.len();
            self.pending_targets = more.then(|| targets.clone());
            self.targets_done = (!more).then_some(ability);
            let Some(tr) = targets.get(index) else {
                return fail(line, format!("trigger needs target #{}", index + 1));
            };
            let t = self.target_for(d, line, tr)?;
            return index_of(d, &Choice::Target(t)).ok_or_else(|| Failure {
                line,
                message: format!(
                    "{} is not a legal target; legal targets: {}",
                    self.describe_target(t),
                    self.describe_options(d)
                ),
            });
        }
        index_of(d, &Choice::Target(t)).ok_or_else(|| Failure {
            line,
            message: format!(
                "{} is not a legal target; legal targets: {}",
                self.describe_target(t),
                self.describe_options(d)
            ),
        })
    }

    /// Line of the most recently fired `trigger`, for target errors.
    fn current_ability_line(&self) -> usize {
        self.actions
            .iter()
            .zip(&self.fired)
            .filter(|(a, f)| {
                **f && matches!(a.action, Action::Trigger { .. } | Action::Activate { .. })
            })
            .map(|(a, _)| a.line)
            .next_back()
            .unwrap_or(0)
    }

    /// The special action (`unmorph`, `suspend`, `unlock` and the rest)
    /// scripted for this priority whose turn has come (`held_back`), taken;
    /// the `illegal` ones among them are judged on the way.
    fn special_action(&mut self, d: &Decision, pos: Position) -> Res<Option<ChoiceId>> {
        let special = self.matching(d.player, pos, true, |a| {
            matches!(
                a,
                Action::TurnFaceUp(..)
                    | Action::Suspend(..)
                    | Action::Foretell(_)
                    | Action::Plot(_)
                    | Action::Unlock(_)
                    | Action::IgnoreSearchBan(_)
            )
        });
        for i in special {
            // Judged where it stands in the script: not while a line above
            // it for this point is still to come.
            if self.held_back(i, pos) {
                self.held.insert(i);
                continue;
            }
            self.held.remove(&i);
            let (Action::TurnFaceUp(name, _)
            | Action::Suspend(name, _)
            | Action::Foretell(name)
            | Action::Plot(name)
            | Action::Unlock(name)
            | Action::IgnoreSearchBan(name)) = &self.actions[i].action
            else {
                unreachable!()
            };
            let action = &self.actions[i].action;
            let found = d.options.iter().position(|c| match (c, action) {
                // By the card it is, or what it would be face up.
                (Choice::TurnFaceUp(id), Action::TurnFaceUp(..)) => {
                    let st = self.state();
                    [st.objects[*id].card, st.face_up_def(*id)]
                        .iter()
                        .any(|c| st.pool.get(*c).name == *name)
                }
                (Choice::Suspend(id), Action::Suspend(..))
                | (Choice::Foretell(id), Action::Foretell(_))
                | (Choice::Plot(id), Action::Plot(_))
                | (Choice::IgnoreSearchBan(id), Action::IgnoreSearchBan(_)) => {
                    self.state().pool.get(self.state().objects[*id].card).name == *name
                }
                (Choice::Unlock { obj, door }, Action::Unlock(_)) => {
                    let st = self.state();
                    st.pool
                        .get(st.objects[*obj].def)
                        .doors
                        .as_deref()
                        .is_some_and(|d| st.pool.get(d.half(*door)).name == *name)
                }
                _ => false,
            });
            // `illegal unmorph "X"`: not offered here, as required.
            if self.actions[i].illegal {
                if found.is_some() {
                    return fail(
                        self.actions[i].line,
                        format!(
                            "{} \"{name}\" was legal for {} but the scenario says it must not be",
                            self.actions[i].action.kind_name(),
                            player_name(d.player)
                        ),
                    );
                }
                self.fired[i] = true;
                continue;
            }
            if let Some(k) = found {
                self.fired[i] = true;
                // `unmorph "X" x 3`: the X asked next (`choose_x`).
                if let Action::TurnFaceUp(_, x) | Action::Suspend(_, x) = &self.actions[i].action {
                    self.pending_x = *x;
                }
                return Ok(Some(idx_u32(k)));
            }
        }
        Ok(None)
    }

    #[allow(clippy::too_many_lines)] // one block per outcome of a scripted action
    fn priority_action(&mut self, d: &Decision, pos: Position) -> Res<ChoiceId> {
        self.check_life_paid()?;
        self.check_modifiers()?;
        self.check_target_asked(None)?;
        self.pending_targets = None;
        // CR 723.5: a controlled player's cards are cast by the player
        // controlling them, whose line this is.
        let whose = self.engine.controlled_player().unwrap_or(d.player);
        let stack_names: Vec<String> = self
            .state()
            .stack
            .iter()
            .map(|id| self.state().name_of(*id).to_string())
            .collect();
        if let Some(k) = self.special_action(d, pos)? {
            return Ok(k);
        }
        let responds = |to: &Option<Response>| to.as_ref().is_none_or(|r| self.responds(r));
        let candidates = self.matching(d.player, pos, false, |a| match a {
            Action::Activate {
                respond_to,
                of,
                source,
                ..
            } => responds(respond_to) && !self.someone_elses(of.unwrap_or(whose), source, true),
            Action::Play(_)
            | Action::Wait
            | Action::WaitOne
            | Action::Check(_)
            | Action::Tap { .. } => true,
            // A card waiting in exile (suspend, rebound) is cast by its
            // trigger, not at priority.
            Action::Cast {
                respond_to,
                name,
                from_graveyard,
                from_exile,
                harmonized,
                disturbed,
                alternative,
                targets,
                ..
            } => {
                // A graveyard cast of its own (flashback, harmonize,
                // disturb, an alternative cost) is made at priority.
                // So is one from exile offered now, another of that name
                // in the graveyard or not.
                let own = *from_graveyard
                    || *harmonized
                    || *disturbed
                    || *alternative
                    || (*from_exile && self.offered_in_exile(d, name).is_some());
                // (Another of that name in the hand is cast from there.)
                responds(respond_to)
                    && (respond_to.as_ref().is_none_or(|r| !r.not)
                        || self.targets_there(whose, name, targets))
                    && (!self.waiting_in_exile(whose, name) || self.in_hand(0, whose, name).is_ok())
                    && (own || !self.waiting_in_graveyard(d, name))
                    && !self.someone_elses(whose, name, false)
            }
            _ => false,
        });
        for i in candidates {
            // What is written after a `loop` line waits for the loop.
            if self
                .matching(d.player, pos, false, |a| matches!(a, Action::Loop { .. }))
                .iter()
                .any(|l| *l < i && !self.actions[*l].illegal)
            {
                break;
            }
            // One the lines above this one were holding back comes first.
            if !self.held.is_empty()
                && let Some(k) = self.special_action(d, pos)?
            {
                return Ok(k);
            }
            let a = self.actions[i].clone();
            if let Action::Tap { source, mana } = &a.action {
                let found = self.tap_option(d, source, *mana);
                self.fired[i] = true;
                match found {
                    None if a.illegal => continue,
                    Some(k) if !a.illegal => return Ok(k),
                    _ => {
                        return fail(
                            a.line,
                            format!(
                                "tapping \"{source}\" for mana {} for {}; legal options: {}",
                                if a.illegal {
                                    "was legal, but the scenario says it must not be,"
                                } else {
                                    "is not legal"
                                },
                                player_name(d.player),
                                self.describe_options(d)
                            ),
                        );
                    }
                }
            }
            // An `unlock` written before a check is made first: it waits for
            // an empty stack, as a sorcery-speed cast does below.
            if matches!(a.action, Action::Check(_))
                && !self.state().stack.is_empty()
                && self
                    .matching(d.player, pos, false, |a| matches!(a, Action::Unlock(_)))
                    .first()
                    .is_some_and(|u| *u < i && !self.actions[*u].illegal)
            {
                break;
            }
            if let Action::Check(assertion) = &a.action {
                if let Some(found) = self.check_offered(d, a.line, assertion) {
                    found?;
                    self.fired[i] = true;
                    continue;
                }
                match &**assertion {
                    Assertion::CanCast(name, want)
                    | Assertion::CanPlay(name, want)
                    | Assertion::CanActivate(name, want, _) => {
                        let nth = match **assertion {
                            Assertion::CanActivate(_, _, n) => n,
                            _ => None,
                        };
                        let verbs: &[&str] = if matches!(**assertion, Assertion::CanCast(..)) {
                            &["cast", "play"]
                        } else if matches!(**assertion, Assertion::CanPlay(..)) {
                            &["play"]
                        } else {
                            &["activate"]
                        };
                        let cast = verbs[0] == "cast";
                        if let Some(n) = nth {
                            self.check_ability_number(a.line, name, n)?;
                        }
                        let can = d.options.iter().any(|c| {
                            // A face by its own name (a split half, an
                            // adventure, a prepare spell).
                            // `can_play`: a land face only.
                            if verbs[0] != "activate"
                                && let Choice::CastFace { card, face }
                                | Choice::CastFaceAlt { card, face }
                                | Choice::CastFaceFree { card, face } = c
                            {
                                let st = self.state();
                                let def = st.pool.get(st.objects[*card].def);
                                if def.faces.get(usize::from(*face)).is_some_and(|f| {
                                    let f = st.pool.get(*f);
                                    f.name == *name && (cast || f.is_land())
                                }) {
                                    return true;
                                }
                            }
                            // An aftermath half, by its own name: the cast
                            // offered is of the card (CR 702.127a).
                            if cast
                                && let Choice::Cast(id) = c
                                && self.aftermath_in_graveyard(*id, name)
                            {
                                return true;
                            }
                            // `ability N`: the Nth activated ability the
                            // permanent has.
                            if let Some(n) = nth {
                                let st = self.state();
                                return matches!(c, Choice::Activate { source, ability, .. }
                                if st.name_of(*source) == *name
                                    && nth_activated(st, *source, n) == Some(*ability));
                            }
                            let text = self.describe_choice(c);
                            verbs
                                .iter()
                                .any(|v| text.starts_with(&format!("{v} \"{name}\"")))
                        });
                        if can != *want {
                            return fail(
                                a.line,
                                format!(
                                    "{} \"{name}\" is {} for {}; legal options: {}",
                                    verbs[0],
                                    if can { "legal" } else { "not legal" },
                                    player_name(d.player),
                                    self.describe_options(d)
                                ),
                            );
                        }
                    }
                    other => self.check(a.line, other)?,
                }
                self.fired[i] = true;
                continue;
            }
            if matches!(a.action, Action::WaitOne) {
                // How many objects had left the stack (resolved, fizzled
                // or countered) when the wait began; done once one more
                // has, whatever it put there in its place.
                let stack = self.state().stack.len();
                let now = self
                    .state()
                    .log
                    .iter()
                    .filter(|e| {
                        matches!(
                            e,
                            antikythera_core::event::Event::Resolve { .. }
                                | antikythera_core::event::Event::Fizzle { .. }
                                | antikythera_core::event::Event::Countered { .. }
                        )
                    })
                    .count();
                // `A: wait one` and `B: wait one` written together are one
                // wait (XMage's `waitStackResolved`): the second counts
                // from where the first began. The next pair is a new wait.
                let paired = (self.wait_ones_before(i) % 2 == 1)
                    .then(|| self.wait_from.get(&(i - 1)).copied())
                    .flatten();
                let began = *self.wait_from.entry(i).or_insert(paired.unwrap_or(now));
                if stack == 0 || now > began {
                    self.fired[i] = true;
                    continue;
                }
                return index_of(d, &Choice::Pass).ok_or_else(|| self.unexpected(d, "no pass"));
            }
            if matches!(a.action, Action::Wait) {
                if stack_names.is_empty() {
                    self.fired[i] = true;
                    continue;
                }
                return index_of(d, &Choice::Pass).ok_or_else(|| self.unexpected(d, "no pass"));
            }
            if let Action::Activate {
                of,
                source,
                ability,
                mode,
                x,
                life,
                sacrifice,
                discard,
                targets,
                divide,
                ..
            } = &a.action
            {
                match self.activation(
                    d,
                    &a,
                    (*of, source),
                    (*ability, *mode, *x),
                    sacrifice.as_deref(),
                    discard.as_deref(),
                    targets,
                )? {
                    Some(idx) => {
                        self.pending_life = *life;
                        self.pending_division.clone_from(divide);
                        self.note_life_before(d.player);
                        return Ok(idx);
                    }
                    None => continue,
                }
            }
            let (name, option, targets, mode, costs) = match &a.action {
                Action::Play(name) => {
                    // `play "Murkwater Pathway"`: a modal double-faced
                    // card's back face (CR 712.12).
                    // Also one a permission offers from elsewhere: the
                    // graveyard (Crucible of Worlds), another player's
                    // exiled card (Valgavoth, Terror Eater).
                    let choice = if let Some(c) = self
                        .face_in_hand(whose, name)
                        .or_else(|| self.offered_face(d, name))
                    {
                        c
                    } else {
                        Choice::PlayLand(
                            match self
                                .playable_in_exile(whose, name, true)
                                .or_else(|| self.top_of_library(whose, name))
                                .or_else(|| self.in_graveyard(a.line, whose, name).ok())
                                .or_else(|| self.outside_card(whose, name))
                            {
                                Some(id) if self.in_hand(a.line, whose, name).is_err() => id,
                                _ => self.in_hand(a.line, whose, name)?,
                            },
                        )
                    };
                    (name, choice, None, None, (None, None, None, false))
                }
                Action::Cast {
                    name,
                    from_graveyard,
                    from_exile,
                    kicked,
                    targets,
                    mode,
                    x,
                    sacrifice,
                    discard,
                    face_down,
                    evoked,
                    dashed,
                    warped,
                    permitted,
                    escaped,
                    free,
                    sneaked,
                    webslung,
                    impending,
                    alternative,
                    bestowed,
                    mutated,
                    overloaded,
                    awakened,
                    disturbed,
                    harmonized,
                    tapping,
                    any_cost,
                    granted,
                    ..
                } => {
                    let elsewhere = any_cost
                        .then(|| self.offered_elsewhere(d, whose, name, *from_graveyard))
                        .flatten();
                    let choice = if let Some(c) = elsewhere {
                        c
                    } else if *face_down && *from_graveyard {
                        // CR 702.37c: from any zone it may be cast from.
                        Choice::CastFaceDown(self.in_graveyard(a.line, whose, name)?)
                    } else if *face_down
                        && let Some(id) = self
                            .playable_in_exile(whose, name, true)
                            .filter(|_| *from_exile || self.in_hand(a.line, whose, name).is_err())
                    {
                        Choice::CastFaceDown(id)
                    } else if *face_down {
                        // Or the top card of the library, by a
                        // permission to cast it from there.
                        match self.top_of_library(whose, name) {
                            Some(id) if self.in_hand(a.line, whose, name).is_err() => {
                                Choice::CastFaceDown(id)
                            }
                            // Or a card in the sideboard, likewise.
                            _ => Choice::CastFaceDown(
                                self.in_hand(a.line, whose, name)
                                    .or_else(|e| self.outside_card(whose, name).ok_or(e))?,
                            ),
                        }
                    } else if *evoked {
                        Choice::CastEvoke(self.own_way_card(
                            a.line,
                            whose,
                            name,
                            *from_graveyard,
                        )?)
                    } else if *dashed {
                        Choice::CastDash(self.own_way_card(a.line, whose, name, *from_graveyard)?)
                    } else if *warped && *from_graveyard {
                        // "You may cast this card from your graveyard using
                        // its warp ability." (Timeline Culler).
                        Choice::CastWarp(self.in_graveyard(a.line, whose, name)?)
                    } else if *warped {
                        Choice::CastWarp(self.in_hand(a.line, whose, name)?)
                    } else if *escaped {
                        // Escape given to it beside another way, or the
                        // card's plain cast from there.
                        let id = self.in_graveyard(a.line, whose, name)?;
                        if d.options.contains(&Choice::CastEscaped(id)) {
                            Choice::CastEscaped(id)
                        } else {
                            Choice::Cast(id)
                        }
                    } else if *permitted {
                        // By a permission, or for a flashback cost given to
                        // a card with its own (`CastFlashback`).
                        let id = self.in_graveyard(a.line, whose, name)?;
                        if d.options.contains(&Choice::CastFlashback(id)) {
                            Choice::CastFlashback(id)
                        } else {
                            Choice::CastPermitted(id)
                        }
                    } else if *free
                        && !*alternative
                        && let Some(c) = self.offered_free_elsewhere(d, name)
                    {
                        // From exile, a graveyard or the library, by a
                        // permission that names no zone (Fires of
                        // Invention).
                        c
                    } else if *free
                        && !*alternative
                        && let Some(Choice::CastFace { card, face }) = self
                            .face_in_hand(whose, name)
                            .or_else(|| self.outside_face(whose, name))
                    {
                        // A half, both fused, or an Adventure, by its own
                        // name.
                        Choice::CastFaceFree { card, face }
                    } else if *free {
                        // "... from your hand or the top of your library"
                        // (One with the Multiverse); or an exiled card
                        // (Nahiri, Forged in Fury).
                        let id = match self.in_hand(a.line, whose, name) {
                            Err(e) => self
                                .top_of_library(whose, name)
                                .or_else(|| {
                                    let any = a.illegal || *alternative;
                                    self.playable_in_exile(whose, name, any)
                                })
                                .or_else(|| self.outside_card(whose, name))
                                .ok_or(e)?,
                            Ok(id) => id,
                        };
                        if *alternative && self.has_offering(id) {
                            Choice::CastOffered {
                                card: id,
                                how: AltCast::Free,
                            }
                        } else if *alternative {
                            Choice::CastFreePrototyped(id)
                        } else {
                            Choice::CastFree(id)
                        }
                    } else if *sneaked && *from_graveyard {
                        // "You may cast creature spells from your graveyard
                        // using their sneak abilities." (Ninja Teen).
                        Choice::CastSneak(self.in_graveyard(a.line, whose, name)?)
                    } else if *sneaked {
                        Choice::CastSneak(self.in_hand_or_playable(a.line, whose, name)?)
                    } else if *impending {
                        Choice::CastImpending(self.own_way_card(
                            a.line,
                            whose,
                            name,
                            *from_graveyard,
                        )?)
                    } else if *webslung {
                        Choice::CastWebSlinging(self.own_way_card(
                            a.line,
                            whose,
                            name,
                            *from_graveyard,
                        )?)
                    } else if *bestowed && *from_graveyard {
                        Choice::CastBestow(self.in_graveyard(a.line, whose, name)?)
                    } else if *bestowed {
                        Choice::CastBestow(self.in_hand_or_playable(a.line, whose, name)?)
                    } else if *mutated && *from_graveyard {
                        // Lenient: a card the test set up in the graveyard
                        // may have been returned to the hand since.
                        match self.in_graveyard(a.line, whose, name) {
                            Err(_)
                                if self.lenient_targets
                                    && self.in_hand(a.line, whose, name).is_ok() =>
                            {
                                Choice::CastMutate(self.in_hand_or_playable(a.line, whose, name)?)
                            }
                            r => Choice::CastMutate(r?),
                        }
                    } else if *mutated {
                        Choice::CastMutate(self.in_hand_or_playable(a.line, whose, name)?)
                    } else if *overloaded {
                        Choice::CastOverload(self.own_way_card(
                            a.line,
                            whose,
                            name,
                            *from_graveyard,
                        )?)
                    } else if *awakened {
                        Choice::CastAwaken(self.own_way_card(
                            a.line,
                            whose,
                            name,
                            *from_graveyard,
                        )?)
                    } else if *harmonized {
                        let tap = match tapping {
                            Some(t) => Some(self.creature_of(a.line, whose, t, &[])?),
                            None => None,
                        };
                        // A half or a back face, by its own name; for the
                        // card's own harmonize cost before one given to it.
                        if let Some(c) = self.harmonized_face(d, name, tap) {
                            c
                        } else {
                            let card = self.in_graveyard(a.line, whose, name)?;
                            let of = |given| Choice::CastHarmonize {
                                card,
                                tap,
                                face: None,
                                given,
                            };
                            let own = of(false);
                            if !d.options.contains(&own) && d.options.contains(&of(true)) {
                                of(true)
                            } else {
                                own
                            }
                        }
                    } else if *disturbed {
                        // By either face's name.
                        let st = self.state();
                        let back = d.options.iter().find_map(|c| match c {
                            Choice::CastDisturb(id)
                                if st.def_of(*id).is_some_and(|def| {
                                    def.faces.iter().any(|f| st.pool.get(*f).name == *name)
                                }) =>
                            {
                                Some(*id)
                            }
                            _ => None,
                        });
                        Choice::CastDisturb(match back {
                            Some(id) => id,
                            None => self.in_graveyard(a.line, whose, name)?,
                        })
                    } else if *alternative && *from_graveyard {
                        // "You may cast this card from your graveyard using
                        // its blitz ability." (`from graveyard blitzed`).
                        Choice::CastAlt(self.in_graveyard(a.line, whose, name)?)
                    } else if *alternative
                        && *from_exile
                        && let Some(id) = self.on_adventure(whose, name).or_else(|| {
                            let any = a.illegal || granted.is_some();
                            self.playable_in_exile(whose, name, any)
                        })
                    {
                        // A foretold card, or any in exile for an `illegal`
                        // line or one `granted` its cost (airbent).
                        Choice::CastAlt(id)
                    } else if *alternative {
                        // A card exiled with a permission to play it, cast
                        // for an alternative cost a permanent gives it
                        // ("... for a spell you cast from exile").
                        // The top card of the library, cast by a permission
                        // paying life (Bolas's Citadel) beside one for its
                        // mana cost.
                        match (
                            self.in_hand_or_playable(a.line, whose, name),
                            self.face_in_hand(whose, name)
                                .or_else(|| self.outside_face(whose, name)),
                        ) {
                            // A half or an Adventure, by its own name.
                            (Err(_), Some(Choice::CastFace { card, face })) => {
                                Choice::CastFaceAlt { card, face }
                            }
                            (r, _) => Choice::CastAlt(r?),
                        }
                    } else if *from_graveyard {
                        // An Adventure half named from the graveyard ("you
                        // may cast it from your graveyard as an Adventure").
                        if let Some(c) = self
                            .offered_graveyard_face(d, name)
                            .or_else(|| self.face_in_graveyard(whose, name))
                        {
                            c
                        } else {
                            // Its only cast from there may be by a
                            // permission (`permitted`, CR 601.3).
                            let id = self.in_graveyard(a.line, whose, name)?;
                            if !d.options.contains(&Choice::Cast(id))
                                && d.options.contains(&Choice::CastPermitted(id))
                            {
                                Choice::CastPermitted(id)
                            } else if !d.options.contains(&Choice::Cast(id))
                                && d.options.contains(&Choice::CastFlashback(id))
                            {
                                Choice::CastFlashback(id)
                            } else if !d.options.contains(&Choice::Cast(id))
                                && d.options.contains(&Choice::CastEscaped(id))
                            {
                                Choice::CastEscaped(id)
                            } else if !d.options.contains(&Choice::Cast(id))
                                && d.options.contains(&Choice::CastFree(id))
                            {
                                // "without paying its mana cost" (Sins of
                                // the Past).
                                Choice::CastFree(id)
                            } else if self.lenient_targets
                                && !d.options.contains(&Choice::Cast(id))
                                && let Some(other) = self.only_graveyard_cast(d)
                            {
                                // Lenient: XMage's tests name "Flashback",
                                // whichever card has it to use (one Past in
                                // Flames gave it).
                                other
                            } else {
                                Choice::Cast(id)
                            }
                        }
                    } else if let Some(c) = self.face_in_hand(whose, name) {
                        // Not offered, with a prepared permanent's copy of
                        // the same spell that is: that one.
                        let prepared = || {
                            self.prepared_face(whose, name)
                                .filter(|c| d.options.contains(c))
                        };
                        if d.options.contains(&c) {
                            c
                        } else {
                            prepared().unwrap_or(c)
                        }
                    } else if !*from_exile
                        && let Ok(id) = self.in_hand(a.line, whose, name)
                        && d.options.contains(&Choice::Cast(id))
                    {
                        // Before a copy in exile (`from exile`).
                        Choice::Cast(id)
                    } else if (*from_exile || self.in_hand(a.line, whose, name).is_err())
                        && !self
                            .on_adventure(whose, name)
                            .is_some_and(|id| a.illegal || d.options.contains(&Choice::Cast(id)))
                        && let Some(id) = self.offered_in_exile(d, name)
                    {
                        // The one offered of several in exile, some of them
                        // the other player's to cast (Shared Fate).
                        Choice::Cast(id)
                    } else if let Some(id) = self.on_adventure(whose, name) {
                        Choice::Cast(id)
                    } else {
                        match self.in_hand(a.line, whose, name) {
                            Ok(id) => Choice::Cast(id),
                            Err(e) => match self
                                .offered_graveyard_face(d, name)
                                .or_else(|| self.prepared_face(whose, name))
                                // A half or an Adventure of another
                                // player's card in exile or a graveyard,
                                // by a permission (Valgavoth, Terror
                                // Eater; Reno and Rude).
                                .or_else(|| self.offered_face(d, name))
                                .or_else(|| self.outside_face(whose, name))
                            {
                                Some(c) => c,
                                None => Choice::Cast(
                                    self.playable_in_exile(whose, name, true)
                                        .or_else(|| self.top_of_library(whose, name))
                                        .or_else(|| self.outside_card(whose, name))
                                        .ok_or(e)?,
                                ),
                            },
                        }
                    };
                    (
                        name,
                        choice,
                        Some(targets.clone()),
                        *mode,
                        (*x, sacrifice.clone(), discard.clone(), *kicked),
                    )
                }
                _ => unreachable!("filtered to play/cast"),
            };
            // Offering (CR 702.48a): written `alternative`, with the
            // sacrifice unless that is the only alternative there is.
            let option = match option {
                Choice::CastAlt(id)
                    if self.has_offering(id)
                        && (costs.1.is_some() || !d.options.contains(&option)) =>
                {
                    let of = |how| Choice::CastOffered { card: id, how };
                    if !d.options.contains(&of(AltCast::None))
                        && d.options.contains(&of(AltCast::Granted))
                    {
                        of(AltCast::Granted)
                    } else {
                        of(AltCast::None)
                    }
                }
                o => o,
            };
            let (Choice::PlayLand(id)
            | Choice::Cast(id)
            | Choice::CastFace { card: id, .. }
            | Choice::CastFaceAlt { card: id, .. }
            | Choice::CastFaceFree { card: id, .. }
            | Choice::CastFaceDown(id)
            | Choice::CastEvoke(id)
            | Choice::CastDash(id)
            | Choice::CastWarp(id)
            | Choice::CastFree(id)
            | Choice::CastFreePrototyped(id)
            | Choice::CastPermitted(id)
            | Choice::CastFlashback(id)
            | Choice::CastEscaped(id)
            | Choice::CastOffered { card: id, .. }
            | Choice::CastSneak(id)
            | Choice::CastWebSlinging(id)
            | Choice::CastImpending(id)
            | Choice::CastAlt(id)
            | Choice::CastBestow(id)
            | Choice::CastMutate(id)
            | Choice::CastOverload(id)
            | Choice::CastAwaken(id)
            | Choice::CastDisturb(id)
            | Choice::CastHarmonize { card: id, .. }) = option
            else {
                unreachable!()
            };
            // `alternative granted`: not the card's own alternative cost.
            let option = match (&a.action, option) {
                (
                    Action::Cast {
                        granted: Some(face),
                        ..
                    },
                    Choice::CastAlt(card),
                ) => Choice::CastFaceAlt { card, face: *face },
                (_, option) => option,
            };
            // `any_cost`: not castable the way written, so whichever way
            // the card is offered.
            let any_cost = matches!(&a.action, Action::Cast { any_cost: true, .. });
            // That face for an alternative cost, ahead of the card's others.
            let face_alt = match option {
                Choice::CastFace { card, face } if any_cost => {
                    index_of(d, &Choice::CastFaceAlt { card, face })
                        .or_else(|| index_of(d, &Choice::CastFaceFree { card, face }))
                }
                _ => None,
            };
            let found = index_of(d, &option).or(face_alt).or_else(|| {
                any_cost
                    .then(|| {
                        d.options.iter().position(|c| {
                            matches!(
                                c,
                                Choice::Cast(x)
                                    | Choice::CastEvoke(x)
                                    | Choice::CastDash(x)
                                    | Choice::CastWarp(x)
                                    | Choice::CastFree(x)
                                    | Choice::CastFreePrototyped(x)
                                    | Choice::CastPermitted(x)
                                    | Choice::CastFlashback(x)
                                    | Choice::CastEscaped(x)
                                    | Choice::CastOffered { card: x, .. }
                                    | Choice::CastImpending(x)
                                    | Choice::CastAlt(x)
                                    | Choice::CastFaceAlt {
                                        card: x,
                                        face: GRANTED_PROTOTYPED..,
                                    }
                                    | Choice::CastFace { card: x, .. } if *x == id
                            )
                        })
                    })
                    .flatten()
                    .map(idx_u32)
                    // Only by mutating (Brokkos, Apex of Forever, from the
                    // graveyard).
                    .or_else(|| {
                        any_cost
                            .then(|| index_of(d, &Choice::CastMutate(id)))
                            .flatten()
                    })
                    // An evoke cost that isn't mana (Solitude) is offered
                    // as the card's alternative cost.
                    .or_else(|| {
                        matches!(option, Choice::CastEvoke(_))
                            .then(|| index_of(d, &Choice::CastAlt(id)))
                            .flatten()
                    })
            });
            // Offering (CR 702.48) beside the plain cast: XMage asks
            // whether to offer, and a queued `yes` says so.
            let found = match found {
                Some(_)
                    if any_cost
                        && matches!(option, Choice::Cast(_))
                        && self.has_offering(id)
                        && matches!(
                            self.answers[d.player.index()].front(),
                            Some((_, Queued::YesNo(true)))
                        ) =>
                {
                    let offered = Choice::CastOffered {
                        card: id,
                        how: AltCast::None,
                    };
                    index_of(d, &offered).or(found)
                }
                other => other,
            };
            // "illegal cast ... splicing X": the cast is made, and X must
            // not be offered for splicing onto it.
            let splice_refusal =
                a.illegal && matches!(&a.action, Action::Cast { splice, .. } if !splice.is_empty());
            let illegal = a.illegal && !splice_refusal;
            // `mode N` must be one of the card's, and take as many targets
            // as are scripted, offered or not: an authoring error must not
            // pass as a refusal.
            if illegal
                && mode.is_some()
                && let Some(ts) = &targets
            {
                let ((needed, _, variable), _) =
                    self.cast_needs(a.line, id, name, mode, costs.3)?;
                if ts.len() > needed && !variable {
                    return fail(
                        a.line,
                        format!(
                            "\"{name}\" takes {needed} target(s) but {} were scripted",
                            ts.len()
                        ),
                    );
                }
            }
            let refused = match (illegal, found, &targets) {
                (true, Some(idx), Some(ts))
                    if !ts.is_empty()
                        || costs.3
                        || costs.0.is_some()
                        || costs.1.is_some()
                        || costs.2.is_some()
                        || mode.is_some() =>
                {
                    // A scripted `paying_life N` not offered counts as
                    // refused (CR 601.2b).
                    self.pending_life = match &a.action {
                        Action::Cast { life, .. } => *life,
                        _ => None,
                    };
                    // A scripted `kicked` or `gift` is taken on the copy too.
                    let promised = costs.3
                        || matches!(
                            &a.action,
                            Action::Cast {
                                conspired: true,
                                ..
                            }
                        );
                    let scripted = ScriptedChoices {
                        mode,
                        x: costs.0,
                        promised,
                        kicked: costs.3,
                        other_cost: matches!(
                            &a.action,
                            Action::Cast {
                                other_cost: true,
                                ..
                            }
                        ),
                        sacrifice: costs.1.as_deref(),
                        discard: costs.2.as_deref(),
                    };
                    self.scripted_target_refused(idx, ts, scripted, a.line)?
                }
                // Lenient: XMage's player, outside its strict mode, leaves
                // out a spell it can't aim at the player scripted.
                (false, Some(idx), Some(ts))
                    if self.lenient_targets
                        && !ts.is_empty()
                        && ts.iter().all(|t| matches!(t, TargetRef::Player(_))) =>
                {
                    let scripted = ScriptedChoices {
                        mode,
                        x: costs.0,
                        ..ScriptedChoices::default()
                    };
                    self.scripted_target_refused(idx, ts, scripted, a.line)?
                }
                _ => false,
            };
            match (illegal, found) {
                // "illegal cast ... targeting X": castable, but not at X.
                (_, Some(_)) if refused => {
                    self.fired[i] = true;
                }
                (true, Some(_)) => {
                    return fail(
                        a.line,
                        format!(
                            "{} \"{name}\" was legal for {} but the scenario says it must not be",
                            a.action.kind_name(),
                            player_name(d.player)
                        ),
                    );
                }
                (true, None) => {
                    self.fired[i] = true;
                }
                (false, None) => {
                    // Sorcery-speed actions wait for an empty stack; they are
                    // retried at the player's next priority in this step.
                    let def = self.state().def_of(id).expect("card in hand");
                    let instant_speed = def.is_instant()
                        || def
                            .keywords
                            .contains(antikythera_core::card::Keyword::Flash);
                    // So is one waiting for something on the stack, which
                    // may still bring its target back.
                    let waits = matches!(
                        &a.action,
                        Action::Cast {
                            respond_to: Some(_),
                            ..
                        }
                    );
                    if (!instant_speed || waits) && !self.state().stack.is_empty() {
                        break;
                    }
                    if matches!(a.action, Action::Cast { .. })
                        && let Some(k) = self.lenient_mana(d)
                    {
                        return Ok(k);
                    }
                    return fail(
                        a.line,
                        format!(
                            "{} \"{name}\" is not legal for {} at turn {} {}; legal options: {}",
                            a.action.kind_name(),
                            player_name(d.player),
                            pos.turn,
                            step_name(pos.step),
                            self.describe_options(d)
                        ),
                    );
                }
                (false, Some(idx)) => {
                    self.fired[i] = true;
                    if matches!(a.action, Action::Cast { .. }) {
                        self.cast_lines.push((i, false));
                    }
                    if let Some(targets) = targets {
                        // A disturbed spell is its back face (CR 712.8c).
                        let back;
                        let name = if matches!(
                            &a.action,
                            Action::Cast {
                                disturbed: true,
                                ..
                            }
                        ) && let Some(f) =
                            self.state().def_of(id).and_then(|d| d.faces.first())
                        {
                            back = self.state().pool.get(*f).name.clone();
                            back.as_str()
                        } else {
                            name
                        };
                        let ((mut needed, optional, variable), pending_mode) = self.cast_needs(
                            a.line,
                            id,
                            name,
                            mode,
                            // A promised gift is kept as the kicker flag.
                            matches!(&a.action, Action::Cast { kicked: true, .. })
                                || (matches!(
                                    &a.action,
                                    Action::Cast {
                                        conspired: true,
                                        ..
                                    }
                                ) && self
                                    .state()
                                    .def_of(id)
                                    .is_some_and(|d| d.gift.is_some() || d.teamwork > 0))
                                // A bargained spell (`sacrificing` names
                                // what is bargained) has the targets "If
                                // this spell was bargained, target ..."
                                // gives it.
                                || (matches!(
                                    &a.action,
                                    Action::Cast {
                                        sacrifice: Some(_),
                                        ..
                                    }
                                ) && self
                                    .state()
                                    .def_of(id)
                                    .is_some_and(|d| d.bargain && d.unkicked_targets.is_some())),
                        )?;
                        // A bestowed spell targets what it enchants; spliced
                        // cards' targets follow the spell's (CR 702.47a).
                        if let Action::Cast {
                            bestowed,
                            mutated,
                            overloaded,
                            awakened,
                            splice,
                            kicked,
                            ..
                        } = &a.action
                        {
                            if *bestowed || *awakened || *mutated {
                                needed += 1;
                            }
                            // "If this spell was kicked, return another
                            // target ...": targets only a kicked spell has.
                            if *kicked {
                                let def = self.state().def_of(id).expect("card in hand");
                                if def.kicker_targets.is_some()
                                    && let Some((t, _)) = def.spell_ability()
                                {
                                    needed = t.len();
                                }
                            }
                            if *overloaded {
                                needed = 0;
                            }
                            if !splice_refusal {
                                let pool = &self.state().pool;
                                needed += splice
                                    .iter()
                                    .filter_map(|n| pool.lookup(n))
                                    .map(|r| pool.get(r).cast_targets().len())
                                    .sum::<usize>();
                            }
                            if splice_refusal {
                                self.pending_splice.clear();
                                self.refused_splice.clone_from(splice);
                            } else {
                                self.refused_splice.clear();
                                self.pending_splice.clone_from(splice);
                            }
                        }
                        self.pending_division = match &a.action {
                            Action::Cast { divide, .. } => divide.clone(),
                            _ => Vec::new(),
                        };
                        self.pending_life = match &a.action {
                            Action::Cast { life, .. } => *life,
                            _ => None,
                        };
                        self.note_life_before(d.player);
                        self.pending_kicks = match &a.action {
                            Action::Cast { kicks, .. } => *kicks,
                            _ => None,
                        };
                        self.pending_mode = pending_mode;
                        self.pending_other_cost = matches!(
                            &a.action,
                            Action::Cast {
                                other_cost: true,
                                ..
                            }
                        );
                        self.pending_conspired = matches!(
                            &a.action,
                            Action::Cast {
                                conspired: true,
                                ..
                            }
                        );
                        (
                            self.pending_x,
                            self.pending_sacrifice,
                            self.pending_discard,
                            self.pending_kicked,
                        ) = costs;
                        let targets = expand_auto(&targets, needed);
                        // The rest may be queued (`target A: ...`).
                        let queued = self.queued[d.player.index()].len();
                        // So may the modes ("answer A: "4""), with targets
                        // of their own.
                        let asks_modes = mode.is_none()
                            && matches!(
                                self.answers[d.player.index()].front(),
                                Some((_, Queued::Text(t))) if t.parse::<u32>().is_ok()
                            );
                        if (targets.len() > needed && !variable)
                            || (!asks_modes && targets.len() + optional + queued < needed)
                        {
                            return fail(
                                a.line,
                                format!(
                                    "\"{name}\" takes {needed} target(s) but {} were scripted",
                                    targets.len()
                                ),
                            );
                        }
                        // An untargeted spell leaves the script free for
                        // the triggers its cast causes.
                        if !targets.is_empty() {
                            self.targets_asked = Some((a.line, 0));
                            self.pending_targets = Some(targets);
                        }
                    }
                    return Ok(idx);
                }
            }
        }
        if !self.held.is_empty()
            && let Some(k) = self.special_action(d, pos)?
        {
            return Ok(k);
        }
        index_of(d, &Choice::Pass).ok_or_else(|| self.unexpected(d, "no Pass option"))
    }

    /// How many targets a scripted cast of `id` takes, and the mode to
    /// choose for a modal spell (`mode N`, default the first).
    fn cast_needs(
        &self,
        line: usize,
        id: ObjId,
        name: &str,
        mode: Option<usize>,
        kicked: bool,
    ) -> Res<((usize, usize, bool), Option<usize>)> {
        let st = self.state();
        let mut def = st.def_of(id).expect("card in hand");
        // `cast "Stomp"`: the named face of the card.
        if def.name != name
            && let Some(f) = def.faces.iter().find(|f| st.pool.get(**f).name == name)
        {
            def = st.pool.get(*f);
        }
        // `cast "Turn // Burn" targeting ...`: both halves fused, the face
        // named as the whole card is (CR 702.102a).
        if let Some(f) = def
            .faces
            .iter()
            .find(|f| st.pool.get(**f).fused.is_some() && st.pool.get(**f).name == name)
        {
            def = st.pool.get(*f);
        }
        // `cast "Grind // Dust" from graveyard targeting ...`: a split card
        // in the graveyard is cast as its aftermath half (CR 702.127a).
        if def.name == name
            && st
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Graveyard)
            && let Some(f) = def
                .faces
                .iter()
                .find(|f| st.pool.get(**f).keywords.contains(Keyword::Aftermath))
        {
            def = st.pool.get(*f);
        }
        let Some(modes) = def.modes() else {
            if mode.is_some() {
                return fail(line, format!("\"{name}\" is not modal"));
            }
            let mut t = def.cast_targets();
            // CR 601.2c: targets only a kicked spell has.
            if let Some(n) = def.unkicked_targets
                && !kicked
            {
                t = &t[..usize::from(n).min(t.len())];
            }
            // "If the gift was promised, instead ... target ...": a kicked
            // spell's own targets replace the others.
            if kicked {
                t = def.kicked_cast_targets();
            }
            return Ok(((t.len(), optional_count(t), unbounded(t)), None));
        };
        let m = mode.unwrap_or(1);
        let Some(chosen) = modes.get(m - 1) else {
            return fail(
                line,
                format!("\"{name}\" has {} modes, not {m}", modes.len()),
            );
        };
        Ok((
            (
                chosen.targets.len(),
                optional_count(&chosen.targets),
                unbounded(&chosen.targets),
            ),
            Some(m),
        ))
    }

    /// A scripted `activate`: the option activating an ability of the named
    /// permanent (with the named sacrifice, if any). `Ok(None)` means the
    /// action did not fire this time (illegal as required, or waiting for
    /// an empty stack).
    #[allow(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        clippy::many_single_char_names
    )] // the parts of one `activate` line
    fn activation(
        &mut self,
        d: &Decision,
        a: &ScriptedAction,
        (of, source): (Option<PlayerId>, &str),
        (nth, scripted_mode, x): (Option<usize>, Option<usize>, Option<u32>),
        sacrifice: Option<&str>,
        discard: Option<&str>,
        targets: &[TargetRef],
    ) -> Res<Option<ChoiceId>> {
        // `activate ability "{2}: Draw"`: the permanent and the place of the
        // first ability offered whose text begins so.
        let by_text = source
            .strip_prefix(BY_TEXT)
            .and_then(|text| self.offered_by_text(d, text))
            .map(|(id, ability)| {
                let st = self.state();
                let nth = activated_places(st, id)
                    .iter()
                    .position(|a| *a == Some(ability))
                    .map(|i| i + 1);
                (
                    st.objects[id].controller,
                    st.name_of(id).to_string(),
                    nth,
                    ability,
                )
            });
        let text_ability = by_text.as_ref().map(|t| t.3);
        let (of, source, nth) = match &by_text {
            Some((of, name, nth, _)) => (Some(*of), name.as_str(), *nth),
            None => (of, source, nth),
        };
        // A cost's sacrifice or discard not written on the line may be at
        // the front of the player's queues (`answer A: "Su-Chi"`).
        let p = d.player.index();
        // CR 723.5: the permanents of a player the line's player controls.
        let whose = self.engine.controlled_player().unwrap_or(d.player);
        // A permanent that is one face of a card answers to the card's
        // whole name too ("Tergrid, God of Fright // Tergrid's Lantern").
        let is_source = |st: &GameState, s: ObjId| {
            let name = st.name_of(s);
            name == source || source.split(" // ").any(|face| face == name)
        };
        let mut from_queue: Option<(bool, String, bool)> = None;
        if sacrifice.is_none() && discard.is_none() && !a.illegal {
            let st = self.state();
            let mut fronts: Vec<(bool, String)> = Vec::new();
            if let Some((_, Queued::Text(t))) = self.answers[p].front() {
                fronts.push((true, t.clone()));
            }
            if let Some((_, TargetRef::Object(r))) = self.queued[p].front() {
                fronts.push((false, r.name.clone()));
            }
            for (is_answer, name) in fronts {
                let paid_with = |pick: fn(&Choice) -> Option<ObjId>| {
                    d.options.iter().any(|c| {
                        matches!(c, Choice::Activate { source: s, .. }
                            if st.objects[*s].controller == of.unwrap_or(whose)
                                && is_source(st, *s))
                            && pick(c).is_some_and(|o| st.name_of(o) == name)
                    })
                };
                let sac = paid_with(|c| match c {
                    Choice::Activate { sacrifice, .. } => *sacrifice,
                    _ => None,
                });
                let dis = paid_with(|c| match c {
                    Choice::Activate { discard, .. } => *discard,
                    _ => None,
                });
                if sac || dis {
                    from_queue = Some((is_answer, name, sac));
                    break;
                }
            }
        }
        let sacrifice = match &from_queue {
            Some((_, name, true)) => Some(name.as_str()),
            _ => sacrifice,
        };
        let discard = match &from_queue {
            Some((_, name, false)) => Some(name.as_str()),
            _ => discard,
        };
        let found = {
            let st = self.state();
            let names_match = |want: Option<&str>, have: &Option<ObjId>| match (want, have) {
                (Some(want), Some(have)) => st.name_of(*have) == want,
                (None, _) => true,
                (Some(_), None) => false,
            };
            // `ability N`: the Nth activated ability the permanent has.
            let nth_match = |s: ObjId, ability: AbilityId| match nth {
                _ if text_ability.is_some() => text_ability == Some(ability),
                None => true,
                Some(n) => nth_activated(st, s, n) == Some(ability),
            };
            let fits = |c: &Choice| match c {
                Choice::Activate {
                    source: s,
                    ability,
                    sacrifice: sac,
                    discard: dis,
                } => {
                    st.objects[*s].controller == of.unwrap_or(whose)
                        && is_source(st, *s)
                        && nth_match(*s, *ability)
                        && names_match(sacrifice, sac)
                        && names_match(discard, dis)
                }
                _ => false,
            };
            // Without `ability N`, an ability that isn't a mana ability
            // first (a land's "{T}: Add {R}" offered beside its other
            // abilities, Restless Spire), then any.
            let mana = |c: &Choice| {
                matches!(c, Choice::Activate { ability, .. }
                    if matches!(st.pool.ability(*ability),
                        AbilityDef::Activated(a) if a.is_mana_ability()))
            };
            let first = nth
                .is_none()
                .then(|| d.options.iter().position(|c| fits(c) && !mana(c)))
                .flatten()
                .or_else(|| d.options.iter().position(fits));
            // Lenient: with nothing named to sacrifice, XMage's player
            // gives up the worst permanent: the least mana value here.
            match first.map(|i| &d.options[i]) {
                Some(Choice::Activate {
                    source: s,
                    ability,
                    sacrifice: Some(_),
                    discard: None,
                }) if self.lenient_targets && sacrifice.is_none() && !a.illegal => d
                    .options
                    .iter()
                    .enumerate()
                    .filter_map(|(i, c)| match c {
                        Choice::Activate {
                            source: s2,
                            ability: a2,
                            sacrifice: Some(sac),
                            discard: None,
                        } if s2 == s && a2 == ability => {
                            st.obj(*sac).map(|o| (st.mana_value(o), i))
                        }
                        _ => None,
                    })
                    .min()
                    .map(|(_, i)| i),
                _ => first,
            }
        };
        if let (Some(_), Some((is_answer, _, _))) = (found, &from_queue) {
            if *is_answer {
                self.answers[p].pop_front();
            } else {
                self.queued[p].pop_front();
            }
        }
        // A land's own mana ability (`{T}: Add {G}`), which payment uses
        // without its being offered as an activation.
        // `illegal activate` is about its other abilities, and a permanent
        // that has some waits for one (a sorcery-speed one, station).
        if found.is_none()
            && !a.illegal
            && self.makes_only_mana(source)
            && targets.is_empty()
            && let Some(k) = self.tap_option(d, source, None)
        {
            if let Some(i) = self.actions.iter().position(|x| x.line == a.line) {
                self.fired[i] = true;
            }
            return Ok(Some(k));
        }
        let stack_empty = self.state().stack.is_empty();
        // Lenient: XMage's tests name an ability by its text, whatever has
        // it now (a transformed or mutated permanent, a card granted it).
        // The one activation there is, when the source named has none.
        let found = found.or_else(|| {
            if !self.lenient_targets || a.illegal || !stack_empty {
                return None;
            }
            let st = self.state();
            let pool = &st.pool;
            // The permanent that is the named card, showing another face
            // (a crafted Sunbird Standard is Sunbird Effigy).
            let same_card = d.options.iter().position(|c| {
                matches!(c, Choice::Activate { source: s, .. }
                    if st.objects[*s].controller == of.unwrap_or(whose)
                        && pool.get(st.objects[*s].card).name == source)
            });
            if same_card.is_some() {
                return same_card;
            }
            let mut others = d.options.iter().enumerate().filter(|(_, c)| {
                matches!(c, Choice::Activate { ability, .. }
                    if matches!(pool.ability(*ability),
                        AbilityDef::Activated(ab) if !ab.is_mana_ability()))
            });
            let (only, _) = others.next()?;
            others.next().is_none().then_some(only)
        });
        let step = self.state().step;
        let i = self
            .actions
            .iter()
            .position(|x| x.line == a.line)
            .expect("action exists");
        if a.illegal
            && let Some(m) = scripted_mode
        {
            self.check_ability_mode(a.line, source, m, found.map(|k| &d.options[k]))?;
        }
        match (a.illegal, found) {
            // "illegal ... targeting X": legal to activate, but not at X.
            (true, Some(idx))
                if self.scripted_target_refused(
                    idx_u32(idx),
                    targets,
                    ScriptedChoices {
                        mode: scripted_mode,
                        x,
                        ..ScriptedChoices::default()
                    },
                    a.line,
                )? =>
            {
                self.fired[i] = true;
                Ok(None)
            }
            (true, Some(_)) => fail(
                a.line,
                format!(
                    "activating \"{source}\" was legal for {} but the scenario says it must not be",
                    player_name(d.player)
                ),
            ),
            (true, None) => {
                self.fired[i] = true;
                Ok(None)
            }
            (false, None) => {
                // A sorcery-speed ability waits for an empty stack.
                if !stack_empty {
                    return Ok(None);
                }
                fail(
                    a.line,
                    format!(
                        "activating \"{source}\" is not legal for {} at turn {} {}; legal options: {}",
                        player_name(d.player),
                        a.turn,
                        step_name(step),
                        self.describe_options(d)
                    ),
                )
            }
            (false, Some(idx)) => {
                self.fired[i] = true;
                let Choice::Activate { ability, .. } = &d.options[idx] else {
                    unreachable!()
                };
                // A modal ability's targets are the chosen mode's (the
                // first, unscripted).
                let st = self.state();
                let specs = match st.pool.ability(*ability).effects() {
                    [antikythera_core::card::Effect::Modes(modes)] => {
                        let Some(m) = modes.get(scripted_mode.unwrap_or(1) - 1) else {
                            return fail(
                                a.line,
                                format!("\"{source}\"'s ability has {} modes", modes.len()),
                            );
                        };
                        // Unscripted targets: the engine's first options.
                        if targets.is_empty() {
                            &[]
                        } else {
                            m.targets.as_slice()
                        }
                    }
                    _ if scripted_mode.is_some() => {
                        return fail(a.line, format!("\"{source}\"'s ability is not modal"));
                    }
                    _ => st.pool.ability(*ability).targets(),
                };
                let (needed, optional, more) =
                    (specs.len(), optional_count(specs), unbounded(specs));
                let mut targets = expand_auto(targets, needed);
                // Lenient: a target the test left to XMage, there being
                // one choice for it.
                if self.lenient_targets && !targets.is_empty() {
                    while targets.len() < needed {
                        targets.push(TargetRef::Auto);
                    }
                }
                if (targets.len() > needed && !more)
                    || targets.len() + optional + self.queued[d.player.index()].len() < needed
                {
                    return fail(
                        a.line,
                        format!(
                            "\"{source}\"'s ability takes {needed} target(s) but {} were scripted",
                            targets.len()
                        ),
                    );
                }
                if needed > 0 {
                    self.targets_asked = Some((a.line, 0));
                    self.pending_targets = Some(targets.clone());
                }
                self.pending_x = x;
                self.pending_mode = scripted_mode;
                Ok(Some(idx_u32(idx)))
            }
        }
    }

    /// The engine asks for target `index` of the spell or ability a line
    /// puts on the stack (`None`: for no more): it doesn't ask for an
    /// optional target with nothing legal to choose (CR 601.2c), so a
    /// target the line names for a place passed over is one that couldn't
    /// be chosen.
    fn check_target_asked(&mut self, index: Option<usize>) -> Res<()> {
        let Some((line, next)) = self.targets_asked.take() else {
            return Ok(());
        };
        let Some(targets) = self.pending_targets.as_ref() else {
            return Ok(());
        };
        let upto = index.unwrap_or(targets.len()).min(targets.len());
        // A lower place is another object's (a trigger of the cast).
        if upto < next || self.lenient_targets {
            return Ok(());
        }
        if let Some(named) = targets[next..upto].iter().find(|t| is_named(t)) {
            return fail(
                line,
                format!(
                    "{} was never offered as a target: nothing was legal in its place",
                    match named {
                        TargetRef::Player(p) => format!("player {}", player_name(*p)),
                        TargetRef::Object(r) => format!("{:?}", r.name),
                        other => format!("{other:?}"),
                    }
                ),
            );
        }
        self.targets_asked = index.map(|i| (line, i + 1));
        Ok(())
    }

    fn choose_target(&mut self, d: &Decision, index: usize) -> Res<ChoiceId> {
        let line = self.current_cast_line();
        let Some(targets) = self.pending_targets.clone() else {
            return fail(
                line,
                "the engine asked for a target but no scripted cast is in progress",
            );
        };
        let Some(tr) = targets.get(index) else {
            return fail(
                line,
                format!(
                    "spell needs target #{} but only {} scripted",
                    index + 1,
                    targets.len()
                ),
            );
        };
        if matches!(tr, TargetRef::Auto) {
            if index + 1 == targets.len() {
                self.pending_targets = None;
            }
            return Ok(0);
        }
        if matches!(tr, TargetRef::None) {
            return index_of(d, &Choice::Done).ok_or_else(|| Failure {
                line,
                message: format!("target #{} can't be declined", index + 1),
            });
        }
        let t = self.target_for(d, line, tr)?;
        if index + 1 == targets.len() {
            // All chosen: a trigger that fires while the costs are paid
            // (a sacrifice, CR 601.2h) must not inherit them.
            self.pending_targets = None;
        }
        index_of(d, &Choice::Target(t)).ok_or_else(|| Failure {
            line,
            message: format!(
                "{} is not a legal target; legal targets: {}",
                self.describe_target(t),
                self.describe_options(d)
            ),
        })
    }

    /// Line of the most recently fired cast, for target errors.
    /// "You may cast it": yes. A scripted `cast "X"` at this point (in any
    /// step) supplies the spell's targets.
    fn cast_from_exile(&mut self, d: &Decision, pos: Position, card: ObjId) -> ChoiceId {
        let name = self.state().name_of(card).to_string();
        // `decline "X"`: an effect's "you may cast that card" not taken
        // (Breaching Dragonstorm's "If you don't, ...").
        let declines = self.matching(
            d.player,
            pos,
            true,
            |a| matches!(a, Action::YouMay { name: n, accept: false } if *n == name),
        );
        if let Some(&i) = declines.first() {
            self.fired[i] = true;
            return index_of(d, &Choice::Decline).unwrap_or(0);
        }
        // When only an alternative cost can be paid, the question names it.
        let only = d.labels.first().filter(|l| !l.is_empty());
        let idxs = self.matching(d.player, pos, true, |a| {
            matches!(a, Action::Cast { name: n, .. } if *n == name)
                && only.is_none_or(|l| way_words(a).is_some_and(|w| l.ends_with(w)))
        });
        if let Some(&i) = idxs.first() {
            self.fired[i] = true;
            self.take_costs(i);
            // `cast "X" overloaded`: the way is asked for next.
            if only.is_none() {
                self.pending_way =
                    way_words(&self.actions[i].action).map(|w| (self.actions[i].line, w));
            }
            if let Action::Cast { targets, .. } = &self.actions[i].action
                && !targets.is_empty()
            {
                // An earlier accepted spell's targets still wait: these
                // are the next spell's.
                if self.pending_targets.is_some() {
                    self.queued_targets.push_back(targets.clone());
                } else {
                    self.targets_asked = Some((self.actions[i].line, 0));
                    self.pending_targets = Some(targets.clone());
                }
            }
        }
        index_of(d, &Choice::Accept).unwrap_or(0)
    }

    /// `cast "X" targeting ...` at this point, for a spell an effect chose
    /// to cast, asking for targets with none scripted: its targets.
    fn cast_chosen(&mut self, d: &Decision, pos: Position, name: &str) {
        let idxs = self.matching(
            d.player,
            pos,
            true,
            |a| matches!(a, Action::Cast { name: n, .. } if *n == name),
        );
        if let Some(&i) = idxs.first() {
            // (Its first target is being asked for.)
            self.take_chosen(i, 1);
        }
    }

    /// The `cast` line of a spell an effect had its player pick, whose
    /// mode, X or kicker is asked now, before any target (CR 601.2b): the
    /// next line naming the spell, if it scripts that.
    fn take_chosen_line(&mut self, d: &Decision, pos: Position) {
        let (DecisionKind::ChooseMode { spell }
        | DecisionKind::ChooseX { spell }
        | DecisionKind::Kicker { spell }
        | DecisionKind::Buyback { spell }
        | DecisionKind::Offspring { spell }
        | DecisionKind::OptionalCost { spell }
        | DecisionKind::Multikicker { spell }
        | DecisionKind::Gift { spell }
        | DecisionKind::Teamwork { spell }) = d.kind
        else {
            return;
        };
        if !self
            .state()
            .objects
            .get(spell)
            .is_some_and(|o| o.kind == ObjKind::Card && o.zone == Zone::Stack)
        {
            return;
        }
        let name = self.state().name_of(spell).to_string();
        let named = |a: &Action| matches!(a, Action::Cast { name: n, .. } if *n == name);
        if self
            .cast_lines
            .iter()
            .any(|(i, _)| named(&self.actions[*i].action))
        {
            return;
        }
        let Some(&i) = self.matching(d.player, pos, true, named).first() else {
            return;
        };
        let Action::Cast {
            mode,
            x,
            kicks,
            kicked,
            conspired,
            ..
        } = &self.actions[i].action
        else {
            return;
        };
        if match d.kind {
            DecisionKind::ChooseMode { .. } => mode.is_some(),
            DecisionKind::ChooseX { .. } => x.is_some(),
            DecisionKind::Kicker { .. }
            | DecisionKind::Buyback { .. }
            | DecisionKind::Offspring { .. }
            | DecisionKind::OptionalCost { .. } => *kicked,
            DecisionKind::Gift { .. } | DecisionKind::Teamwork { .. } => *conspired,
            _ => kicks.is_some() || x.is_some(),
        } {
            self.take_chosen(i, 0);
        }
    }

    /// The `cast` line `i` is that of the spell an effect is casting, which
    /// has asked for `asked` of its targets.
    fn take_chosen(&mut self, i: usize, asked: usize) {
        self.fired[i] = true;
        self.take_costs(i);
        if let Action::Cast { targets, .. } = &self.actions[i].action
            && !targets.is_empty()
        {
            self.targets_asked = Some((self.actions[i].line, asked));
            self.pending_targets = Some(targets.clone());
        }
    }

    /// What the `cast` line `i` scripts besides its targets, for a spell an
    /// effect casts: its choices and additional costs (CR 601.2b, h), each
    /// taken as it is asked for (`check_modifiers`).
    fn take_costs(&mut self, i: usize) {
        self.cast_lines.push((i, true));
        if let Action::Cast {
            sacrifice,
            discard,
            kicked,
            mode,
            x,
            kicks,
            other_cost,
            conspired,
            divide,
            ..
        } = &self.actions[i].action
        {
            self.pending_kicked |= *kicked;
            self.pending_other_cost |= *other_cost;
            self.pending_conspired |= *conspired;
            self.pending_mode = mode.or(self.pending_mode);
            self.pending_x = x.or(self.pending_x);
            self.pending_kicks = kicks.or(self.pending_kicks);
            if !divide.is_empty() {
                self.pending_division.clone_from(divide);
            }
            if sacrifice.is_some() {
                self.pending_sacrifice.clone_from(sacrifice);
            }
            if discard.is_some() {
                self.pending_discard.clone_from(discard);
            }
        }
    }

    /// A card named only in the graveyard, cast by an effect ("you may
    /// cast target instant or sorcery card from your graveyard without
    /// paying its mana cost") rather than at priority.
    /// Only while nothing offers to cast it now.
    fn waiting_in_graveyard(&self, d: &Decision, name: &str) -> bool {
        let st = self.state();
        let ps = st.player(d.player);
        if ps.hand.iter().any(|id| st.name_of(*id) == name) {
            return false;
        }
        // A prepared permanent's spell of that name is cast at priority
        // (Emeritus of Conflict's Lightning Bolt, with another Lightning
        // Bolt already in the graveyard).
        if self
            .prepared_face(d.player, name)
            .is_some_and(|c| d.options.contains(&c))
        {
            return false;
        }
        let in_gy: Vec<ObjId> = ps
            .graveyard
            .iter()
            .copied()
            .filter(|id| st.name_of(*id) == name)
            .collect();
        let offered = |pred: &dyn Fn(ObjId) -> bool| {
            d.options.iter().any(|c| match c {
                Choice::Cast(id)
                | Choice::CastPermitted(id)
                | Choice::CastFlashback(id)
                | Choice::CastEscaped(id)
                | Choice::CastOffered { card: id, .. }
                | Choice::CastFaceDown(id)
                | Choice::CastFace { card: id, .. }
                | Choice::CastFaceAlt { card: id, .. }
                | Choice::CastAlt(id)
                | Choice::CastDisturb(id)
                | Choice::CastHarmonize { card: id, .. } => pred(*id),
                _ => false,
            })
        };
        if !in_gy.is_empty() {
            // One in exile that can be cast now needs no such effect.
            return !offered(&|id| in_gy.contains(&id)) && self.offered_in_exile(d, name).is_none();
        }
        // Another player's graveyard ("target instant or sorcery card from
        // an opponent's graveyard"): only while no card of that name can
        // be cast now from anywhere.
        st.players_in_game().filter(|q| *q != d.player).any(|q| {
            st.player(q)
                .graveyard
                .iter()
                .any(|id| st.name_of(*id) == name)
        }) && !offered(&|id| st.name_of(id) == name)
            && self.playable_in_exile(d.player, name, false).is_none()
            && self.top_of_library(d.player, name).is_none()
    }

    /// CR 723.5: while a player is controlled, the controller's lines
    /// name both their own cards and the controlled player's, and both
    /// players' priority decisions are theirs: a line naming a card (or,
    /// with `permanent`, a permanent) that isn't `p`'s waits for the
    /// other's decision. Never with no player controlled.
    fn someone_elses(&self, p: PlayerId, name: &str, permanent: bool) -> bool {
        let st = self.state();
        if st.player_control.is_empty() {
            return false;
        }
        if permanent {
            return !st.permanents_of(p).any(|id| st.name_of(id) == name);
        }
        let ps = st.player(p);
        let named = |id: &ObjId| {
            st.name_of(*id) == name
                || st
                    .def_of(*id)
                    .is_some_and(|d| d.faces.iter().any(|f| st.pool.get(*f).name == name))
        };
        !(ps.hand.iter().any(named)
            || ps.graveyard.iter().any(named)
            || ps.exile.iter().any(named)
            || ps.library.iter().any(named)
            || ps.outside.iter().any(named)
            || st.permanents_of(p).any(|id| named(&id))
            || ps.sideboard.iter().any(|r| st.pool.get(*r).name == name))
    }

    fn waiting_in_exile(&self, p: PlayerId, name: &str) -> bool {
        let st = self.state();
        st.player(p).exile.iter().any(|id| {
            // A card encoded on a creature (cipher) is cast as a copy by
            // its trigger.
            (matches!(
                st.objects[*id].alt,
                antikythera_core::state::AltCast::Suspended
                    | antikythera_core::state::AltCast::Rebounding
                    | antikythera_core::state::AltCast::MadnessExiled
            ) || st.encoded.iter().any(|(card, _)| card == id))
                && st.name_of(*id) == name
        })
    }

    fn current_cast_line(&self) -> usize {
        self.actions
            .iter()
            .zip(&self.fired)
            .filter(|(a, f)| **f && matches!(a.action, Action::Cast { .. }))
            .map(|(a, _)| a.line)
            .next_back()
            .unwrap_or(0)
    }

    /// The card in exile by this name whose plain cast is offered now.
    fn offered_in_exile(&self, d: &Decision, name: &str) -> Option<ObjId> {
        let st = self.state();
        d.options.iter().find_map(|c| match c {
            Choice::Cast(id) if st.objects[*id].zone == Zone::Exile && st.name_of(*id) == name => {
                Some(*id)
            }
            _ => None,
        })
    }

    /// The one cast of a card in a graveyard on offer, if there is just one.
    fn only_graveyard_cast(&self, d: &Decision) -> Option<Choice> {
        let st = self.state();
        let mut casts = d
            .options
            .iter()
            .filter(|c| matches!(c, Choice::Cast(x) if st.objects[*x].zone == Zone::Graveyard));
        let only = casts.next()?;
        casts.next().is_none().then(|| only.clone())
    }

    /// `any_cost`: a card no longer in the zone the line has it cast from
    /// (a converted test names none), as it is offered from another.
    fn offered_elsewhere(
        &self,
        d: &Decision,
        whose: PlayerId,
        name: &str,
        from_graveyard: bool,
    ) -> Option<Choice> {
        let there = if from_graveyard {
            self.in_graveyard(0, whose, name).is_ok()
        } else {
            self.in_hand(0, whose, name).is_ok() || self.face_in_hand(whose, name).is_some()
        };
        if there {
            return None;
        }
        let st = self.state();
        d.options
            .iter()
            .find(|c| match c {
                Choice::Cast(id)
                | Choice::CastPermitted(id)
                | Choice::CastFlashback(id)
                | Choice::CastEscaped(id)
                | Choice::CastOffered { card: id, .. }
                | Choice::CastAlt(id)
                | Choice::CastFree(id) => st.name_of(*id) == name,
                Choice::CastFace { card, face } => st
                    .def_of(*card)
                    .and_then(|def| def.faces.get(usize::from(*face)))
                    .is_some_and(|f| st.pool.get(*f).name == name),
                _ => false,
            })
            .cloned()
    }

    /// Lenient targets: a spell that can't be paid for yet has a mana
    /// ability the engine leaves to the player activated for it (one that
    /// costs life or a sacrifice, Boseiju, Who Shelters All), as `XMage`'s
    /// test player pays with any mana source.
    fn lenient_mana(&self, d: &Decision) -> Option<ChoiceId> {
        if !self.lenient_targets {
            return None;
        }
        let pool = &self.state().pool;
        d.options
            .iter()
            .position(|c| {
                matches!(c, Choice::Activate { ability, .. }
                    if matches!(pool.ability(*ability),
                        AbilityDef::Activated(ab) if ab.is_mana_ability()))
            })
            .map(idx_u32)
    }

    /// How many `wait one` lines at the same point, the players taking
    /// turns, come directly before action `i`.
    fn wait_ones_before(&self, i: usize) -> usize {
        (1..=i)
            .rev()
            .take_while(|k| {
                let (p, q) = (&self.actions[k - 1], &self.actions[*k]);
                matches!(p.action, Action::WaitOne)
                    && p.turn == q.turn
                    && p.step == q.step
                    && p.player != q.player
            })
            .count()
    }

    /// Lenient combat: `XMage`'s tests name an attacker again for the turn's
    /// next combat phase, so a line naming one already attacking, with no
    /// other of that name, waits for that phase.
    fn attacks_again(
        &self,
        a: &ScriptedAction,
        whose: PlayerId,
        names: &[(String, Option<TargetRef>)],
        legal: &[ObjId],
        illegal: &[ObjId],
    ) -> bool {
        let used: Vec<ObjId> = legal.iter().chain(illegal).copied().collect();
        self.lenient_combat
            && names.iter().any(|(name, _)| {
                used.iter().any(|x| self.state().name_of(*x) == name)
                    && self.creature_of(a.line, whose, name, &used).is_err()
            })
    }

    #[allow(clippy::too_many_lines)]
    fn declare_attackers(&mut self, d: &Decision, pos: Position) -> Res<ChoiceId> {
        if self.attack_queue.is_none() {
            let idxs = self.matching(d.player, pos, false, |a| matches!(a, Action::Attack(_)));
            let mut legal = Vec::new();
            let mut illegal = Vec::new();
            for i in idxs {
                self.fired[i] = true;
                let a = self.actions[i].clone();
                let Action::Attack(names) = &a.action else {
                    unreachable!()
                };
                // CR 723.5: a controlled player's attackers are chosen by
                // the controlling player, whose line this is.
                let whose = self.engine.controlled_player().unwrap_or(d.player);
                if self.attacks_again(&a, whose, names, &legal, &illegal) {
                    self.fired[i] = false;
                    self.actions[i].combat = Some(self.state().combats_this_turn + 1);
                    continue;
                }
                for (name, at) in names {
                    let used: Vec<ObjId> = legal.iter().chain(&illegal).copied().collect();
                    let mut id = self.creature_of(a.line, whose, name, &used)?;
                    // Lenient: of several creatures of that name, one that
                    // may attack (a token copy with haste beside the card
                    // that just entered).
                    if self.lenient_combat && !a.illegal {
                        let offered = |x: ObjId| {
                            d.options.iter().any(|c| match c {
                                Choice::Attackers(set) => set.contains(&x),
                                Choice::AddAttacker(y) => *y == x,
                                _ => false,
                            })
                        };
                        let st = self.state();
                        if !offered(id)
                            && let Some(other) = st.battlefield.iter().copied().find(|x| {
                                st.objects[*x].controller == whose
                                    && !used.contains(x)
                                    && st.name_of(*x) == *name
                                    && offered(*x)
                            })
                        {
                            id = other;
                        }
                    }
                    if let Some(tr) = at {
                        self.attack_targets.push((id, tr.clone(), a.illegal));
                    } else if self.lenient_combat {
                        self.plain_attackers.push(id);
                    }
                    if a.illegal && at.is_none() {
                        illegal.push(id);
                    } else {
                        legal.push(id);
                    }
                }
                for id in &illegal {
                    let offered = d.options.iter().any(|c| match c {
                        Choice::Attackers(set) => set.contains(id),
                        Choice::AddAttacker(x) => x == id,
                        _ => false,
                    });
                    if offered {
                        return fail(
                            a.line,
                            format!(
                                "attacking with \"{}\" was legal but the scenario says it must not be",
                                self.state().name_of(*id)
                            ),
                        );
                    }
                }
            }
            // Lenient: XMage asks whether to pay an attack tax (Ghostly
            // Prison); here declaring the attackers agrees to it (CR
            // 508.1h), so a `no` to it declares none.
            let p = d.player.index();
            if self.lenient_combat
                && !legal.is_empty()
                && matches!(self.answers[p].front(), Some((_, Queued::YesNo(false))))
                && {
                    let st = self.state();
                    st.battlefield.iter().any(|id| {
                        let text = &st.pool.get(st.objects[*id].def).oracle_text;
                        text.contains("can't attack you")
                            && text.contains("unless their controller pays")
                    })
                }
            {
                self.answers[p].pop_front();
                legal.clear();
            }
            self.attack_queue = Some(legal);
        }
        let mut queue = self.attack_queue.clone().unwrap_or_default();
        let line = self.line_of_kind(pos, d.player, "attack");
        if d.options.iter().any(|c| matches!(c, Choice::Attackers(_))) {
            self.attack_queue = None;
            let offered = |queue: &[ObjId]| {
                d.options.iter().position(|c| match c {
                    Choice::Attackers(set) => same_set(set, queue),
                    _ => false,
                })
            };
            let mut idx = offered(&queue);
            // `illegal attack "X" at "Y"` holds too if X can't be declared
            // with the others at all: they attack without it.
            if idx.is_none() {
                let barred: Vec<ObjId> = self
                    .attack_targets
                    .iter()
                    .filter(|(id, _, illegal)| *illegal && queue.contains(id))
                    .map(|(id, ..)| *id)
                    .collect();
                let rest: Vec<ObjId> = queue
                    .iter()
                    .copied()
                    .filter(|id| !barred.contains(id))
                    .collect();
                if !barred.is_empty()
                    && let Some(i) = offered(&rest)
                {
                    self.attack_targets.retain(|(id, ..)| !barred.contains(id));
                    queue = rest;
                    idx = Some(i);
                }
            }
            // Unscripted, declare no attackers; when a creature must attack
            // (CR 508.1d) that is not offered, so take the first declaration.
            if idx.is_none() && queue.is_empty() {
                return Ok(0);
            }
            // Lenient: the legal declaration with the most of them, and the
            // fewest others (those a requirement makes attack, CR 508.1d).
            if idx.is_none() && self.lenient_combat {
                let best = d
                    .options
                    .iter()
                    .enumerate()
                    .filter_map(|(i, c)| match c {
                        Choice::Attackers(set) => {
                            let named = set.iter().filter(|x| queue.contains(x)).count();
                            Some((named, set.len() - named, i))
                        }
                        _ => None,
                    })
                    .max_by_key(|(n, more, i)| {
                        (*n, std::cmp::Reverse(*more), std::cmp::Reverse(*i))
                    });
                return Ok(best.map_or(0, |(.., i)| idx_u32(i)));
            }
            return idx.map(idx_u32).ok_or_else(|| Failure {
                line,
                message: format!(
                    "attacking with {} is not legal; legal declarations: {}",
                    self.describe_ids(&queue),
                    self.describe_options(d)
                ),
            });
        }
        // Incremental mode.
        let Some(next) = queue.first().copied() else {
            self.attack_queue = None;
            // No `Done` means a creature must attack: add the first offered.
            return Ok(index_of(d, &Choice::Done).unwrap_or(0));
        };
        self.attack_queue = Some(queue[1..].to_vec());
        if self.lenient_combat && index_of(d, &Choice::AddAttacker(next)).is_none() {
            return self.declare_attackers(d, pos);
        }
        index_of(d, &Choice::AddAttacker(next)).ok_or_else(|| Failure {
            line,
            message: format!(
                "attacking with \"{}\" is not legal",
                self.state().name_of(next)
            ),
        })
    }

    fn declare_blockers(&mut self, d: &Decision, pos: Position) -> Res<ChoiceId> {
        if self.block_queue.is_none() {
            let idxs = self.matching(d.player, pos, false, |a| matches!(a, Action::Block { .. }));
            let mut legal: Vec<(ObjId, ObjId)> = Vec::new();
            let mut illegal: Vec<(ObjId, ObjId)> = Vec::new();
            for i in idxs {
                self.fired[i] = true;
                let a = self.actions[i].clone();
                let Action::Block { attacker, blocker } = &a.action else {
                    unreachable!()
                };
                let used: Vec<ObjId> = legal.iter().chain(&illegal).map(|(b, _)| *b).collect();
                // A distinct creature per line while there is one; then the
                // same one again (a creature blocking several attackers).
                // "You choose which creatures block" (Odric, Master
                // Tactician): the defending player's creatures, declared
                // by another player, whose line this is.
                let whose = self.engine.controlled_player().unwrap_or(d.player);
                let b = self
                    .creature_of(a.line, whose, blocker, &used)
                    .or_else(|_| self.creature_of(a.line, whose, blocker, &[]))?;
                let at = self.attacker_named(a.line, attacker)?;
                if a.illegal {
                    illegal.push((b, at));
                } else {
                    legal.push((b, at));
                }
            }
            // The `illegal` lines are one declaration, with the legal ones.
            if !illegal.is_empty() {
                let full: Vec<(ObjId, ObjId)> = legal.iter().chain(&illegal).copied().collect();
                let offered = d.options.iter().any(|c| match c {
                    Choice::Blocks(set) => same_set(set, &full),
                    Choice::AddBlock { blocker, attacker } => {
                        illegal.contains(&(*blocker, *attacker))
                    }
                    _ => false,
                });
                if offered {
                    let line = self.line_of_kind(pos, d.player, "block");
                    return fail(
                        line,
                        format!(
                            "blocking {} was legal but the scenario says it must not be",
                            self.describe_blocks(&illegal)
                        ),
                    );
                }
            }
            self.block_queue = Some(legal);
        }
        let queue = self.block_queue.clone().unwrap_or_default();
        let line = self.line_of_kind(pos, d.player, "block");
        if d.options.iter().any(|c| matches!(c, Choice::Blocks(_))) {
            self.block_queue = None;
            let idx = d.options.iter().position(|c| match c {
                Choice::Blocks(set) => same_set(set, &queue),
                _ => false,
            });
            // Unscripted, declare no blockers; when a requirement forces a
            // block (CR 509.1c) that is not offered, so take the first
            // declaration.
            if idx.is_none() && queue.is_empty() {
                return Ok(0);
            }
            if idx.is_none() && self.lenient_combat {
                let best = d
                    .options
                    .iter()
                    .enumerate()
                    .filter_map(|(i, c)| match c {
                        Choice::Blocks(set) => {
                            let named = set.iter().filter(|x| queue.contains(x)).count();
                            Some((named, set.len() - named, i))
                        }
                        _ => None,
                    })
                    .max_by_key(|(n, more, i)| {
                        (*n, std::cmp::Reverse(*more), std::cmp::Reverse(*i))
                    });
                return Ok(best.map_or(0, |(.., i)| idx_u32(i)));
            }
            return idx.map(idx_u32).ok_or_else(|| Failure {
                line,
                message: format!(
                    "blocking {} is not legal; legal declarations: {}",
                    self.describe_blocks(&queue),
                    self.describe_options(d)
                ),
            });
        }
        let Some((blocker, attacker)) = queue.first().copied() else {
            self.block_queue = None;
            // No `Done` means a requirement forces another block (CR
            // 509.1c): add the first offered.
            return Ok(index_of(d, &Choice::Done).unwrap_or(0));
        };
        self.block_queue = Some(queue[1..].to_vec());
        if self.lenient_combat && index_of(d, &Choice::AddBlock { blocker, attacker }).is_none() {
            return self.declare_blockers(d, pos);
        }
        index_of(d, &Choice::AddBlock { blocker, attacker }).ok_or_else(|| Failure {
            line,
            message: format!(
                "blocking {} is not legal",
                self.describe_blocks(&[(blocker, attacker)])
            ),
        })
    }

    /// The unscripted division of an attacker's combat damage: lethal
    /// damage to each blocker in order, and what is left over to the
    /// player or planeswalker (trample), else to the last blocker.
    fn default_division(&self, d: &Decision, attacker: ObjId) -> ChoiceId {
        let st = self.state();
        let Some(at) = st.combat.as_ref().and_then(|c| c.attacker(attacker)) else {
            return 0;
        };
        let total = d
            .options
            .iter()
            .find_map(|c| match c {
                Choice::Division(div) => Some(div.iter().map(|(_, n)| *n).sum::<u32>()),
                _ => None,
            })
            .unwrap_or(0);
        let mut left = total;
        let mut want: Vec<(Target, u32)> = Vec::new();
        for b in &at.blockers {
            if st
                .objects
                .get(*b)
                .is_none_or(|o| o.zone != Zone::Battlefield)
            {
                continue;
            }
            let give = st.lethal_for(attacker, *b).min(left);
            left -= give;
            want.push((Target::Object(*b), give));
        }
        let blockers: Vec<Target> = want.iter().map(|(t, _)| *t).collect();
        let blocker = |t: &Target| blockers.contains(t);
        let fits = |div: &[(Target, u32)], want: &[(Target, u32)]| {
            want.iter()
                .all(|(t, n)| div.iter().find(|(x, _)| x == t).map_or(0, |(_, k)| *k) == *n)
        };
        // The rest beyond the blockers, where that is offered.
        let through = d.options.iter().position(|c| match c {
            Choice::Division(div) => {
                fits(div, &want)
                    && div
                        .iter()
                        .filter(|(t, _)| !blocker(t))
                        .map(|(_, n)| *n)
                        .sum::<u32>()
                        == left
            }
            _ => false,
        });
        if let Some(i) = through {
            return idx_u32(i);
        }
        if let Some(last) = want.last_mut() {
            last.1 += left;
        }
        d.options
            .iter()
            .position(|c| match c {
                Choice::Division(div) => fits(div, &want) && div.iter().all(|(t, _)| blocker(t)),
                _ => false,
            })
            .map_or(0, idx_u32)
    }

    /// Whether the division `want` can be made from here, `idx` being the
    /// option that begins it: tried on a copy of the game.
    fn division_completes(&self, idx: usize, want: &[(Target, u32)]) -> bool {
        let mut probe = self.engine.clone();
        let mut idx = idx;
        loop {
            match probe.step(idx_u32(idx)) {
                Ok(StepResult::Decision(d)) => match next_division(d, want) {
                    Some((_, true)) => return true,
                    Some((next, false)) => idx = next,
                    None => return false,
                },
                _ => return false,
            }
        }
    }

    fn assign_damage(&mut self, d: &Decision, pos: Position, attacker: ObjId) -> Res<ChoiceId> {
        let name = self.state().name_of(attacker).to_string();
        let idxs = self.matching(
            d.player,
            pos,
            true,
            |a| matches!(a, Action::Assign { attacker, .. } if *attacker == name),
        );
        let Some(&i) = idxs.first() else {
            // XMage's default division, for its tests.
            return Ok(if self.lenient_combat {
                self.default_division(d, attacker)
            } else {
                0
            });
        };
        self.fired[i] = true;
        let a = self.actions[i].clone();
        let Action::Assign { parts, .. } = &a.action else {
            unreachable!()
        };
        // The creatures it's dividing damage among: an attacker's blockers,
        // or the attackers a blocker blocks (CR 510.1d).
        let blockers: Vec<ObjId> = self
            .state()
            .combat
            .as_ref()
            .map(|c| match c.attacker(attacker) {
                // The planeswalker it attacks too (trample over
                // planeswalkers, CR 702.19c).
                Some(at) => {
                    let mut v = at.blockers.to_vec();
                    if let Target::Object(pw) = at.attacking {
                        v.push(pw);
                    }
                    v
                }
                None => c
                    .attackers
                    .iter()
                    .filter(|at| at.blockers.contains(&attacker))
                    .map(|at| at.id)
                    .collect(),
            })
            .unwrap_or_default();
        let mut division: Vec<(Target, u32)> = Vec::new();
        for (tr, amount) in parts {
            let t = match tr {
                TargetRef::Auto | TargetRef::None => {
                    return fail(a.line, "`auto` and `none` are not damage recipients");
                }
                TargetRef::Player(p) => Target::Player(*p),
                TargetRef::Object(r) => {
                    // A name written twice is two creatures of that name
                    // (a double block by two "Grizzly Bears"), in order.
                    let id = blockers
                        .iter()
                        .copied()
                        .find(|b| {
                            self.state().name_of(*b) == r.name
                                && !division.iter().any(|(t, _)| *t == Target::Object(*b))
                        })
                        .ok_or_else(|| Failure {
                            line: a.line,
                            message: format!("\"{}\" is not in combat with \"{name}\"", r.name),
                        })?;
                    Target::Object(id)
                }
            };
            division.push((t, *amount));
        }
        // A recipient written with 0 is one assigned nothing.
        let mut want = division.clone();
        want.retain(|(_, n)| *n > 0);
        want.sort_by_key(|(t, n)| (format!("{t:?}"), *n));
        let found = match next_division(d, &want) {
            // Asked a recipient at a time: the line answers until all of
            // the damage is divided.
            Some((idx, false)) if !a.illegal => {
                self.fired[i] = false;
                return Ok(idx_u32(idx));
            }
            Some((idx, false)) => self.division_completes(idx, &want).then_some(idx),
            Some((idx, true)) => Some(idx),
            None => None,
        };
        match (a.illegal, found) {
            (true, Some(_)) => fail(
                a.line,
                format!(
                    "damage division {} was legal but the scenario says it must not be",
                    self.describe_division(&division)
                ),
            ),
            (true, None) => Ok(0),
            (false, Some(idx)) => Ok(idx_u32(idx)),
            (false, None) => fail(
                a.line,
                format!(
                    "damage division {} is not legal; legal divisions: {}",
                    self.describe_division(&division),
                    self.describe_options(d)
                ),
            ),
        }
    }

    fn discard(&mut self, d: &Decision, pos: Position) -> Res<ChoiceId> {
        // "Discard two cards unless you discard an artifact card" (CR
        // 608.2d): `choose done` declines the one matching card, so the
        // player discards the others instead.
        if let Some(done) = d.options.iter().position(|c| matches!(c, Choice::Done)) {
            let idxs = self.matching(d.player, pos, true, |a| matches!(a, Action::Choose(_)));
            if let Some(&i) = idxs.iter().find(|i| {
                matches!(&self.actions[**i].action, Action::Choose(w) if w.eq_ignore_ascii_case("done"))
            }) {
                self.fired[i] = true;
                return Ok(idx_u32(done));
            }
        }
        let idxs = self.matching(d.player, pos, false, |a| matches!(a, Action::Discard(_)));
        let Some(&i) = idxs.first() else {
            return Ok(0);
        };
        self.fired[i] = true;
        let a = self.actions[i].clone();
        let Action::Discard(name) = &a.action else {
            unreachable!()
        };
        // The card may be in another player's hand ("You choose a nonland
        // card from it. That player discards that card.").
        let st = self.state();
        let found = d
            .options
            .iter()
            // By the card's definition: a card drawn earlier in the same
            // resolution (recruit's draw, then discard) isn't in the state
            // the decision is asked from, which is rolled back to before
            // the resolution until it is answered.
            .position(
                |c| matches!(c, Choice::Discard { def, .. } if st.pool.get(*def).name == *name),
            )
            .map(idx_u32);
        if found.is_none()
            && !st
                .players
                .iter()
                .any(|p| p.hand.iter().any(|id| st.name_of(*id) == *name))
        {
            self.in_hand(a.line, d.player, name)?;
        }
        match (a.illegal, found) {
            (true, Some(_)) => fail(
                a.line,
                format!("discarding \"{name}\" was legal but the scenario says it must not be"),
            ),
            (true, None) => Ok(0),
            (false, Some(idx)) => Ok(idx),
            (false, None) => fail(a.line, format!("discarding \"{name}\" is not legal")),
        }
    }

    // ----- name resolution ---------------------------------------------------

    /// `cast "Stomp"`: a card in hand one of whose other faces has that
    /// name (an adventure, a split card's half); failing that, the top
    /// card of the library (Bolas's Citadel).
    fn face_in_hand(&self, p: PlayerId, name: &str) -> Option<Choice> {
        let st = self.state();
        let pl = st.player(p);
        // Also a card in exile a permission lets the player play (a
        // modal double-faced card exiled by Reckless Impulse).
        pl.hand
            .iter()
            .chain(pl.library.last())
            .chain(pl.exile.iter())
            .find_map(|id| {
                let def = st.pool.get(st.objects[*id].def);
                def.faces
                    .iter()
                    .position(|f| st.pool.get(*f).name == name)
                    .map(|i| Choice::CastFace {
                        card: *id,
                        face: u8::try_from(i).unwrap_or(0),
                    })
            })
    }

    /// `cast "Dread Whispers" from graveyard`: that face of a card in
    /// `p`'s graveyard.
    fn face_in_graveyard(&self, p: PlayerId, name: &str) -> Option<Choice> {
        let st = self.state();
        st.player(p).graveyard.iter().find_map(|id| {
            let def = st.pool.get(st.objects[*id].def);
            if def.layout != antikythera_core::card::Layout::Adventure {
                return None;
            }
            def.faces
                .iter()
                .position(|f| st.pool.get(*f).name == name)
                .map(|i| Choice::CastFace {
                    card: *id,
                    face: u8::try_from(i).unwrap_or(0),
                })
        })
    }

    /// `play "Akoum Teeth"`: a face of that name offered now, whatever zone
    /// its card is in.
    fn offered_face(&self, d: &Decision, name: &str) -> Option<Choice> {
        let st = self.state();
        d.options
            .iter()
            .find(|c| {
                matches!(c, Choice::CastFace { card, face } if st
                    .pool
                    .get(st.objects[*card].def)
                    .faces
                    .get(usize::from(*face))
                    .is_some_and(|f| st.pool.get(*f).name == name))
            })
            .cloned()
    }

    /// `cast "Rider in Need"`: that face of a card in the player's
    /// graveyard, when a permission offers it now (Kess, Dissident Mage).
    fn offered_graveyard_face(&self, d: &Decision, name: &str) -> Option<Choice> {
        let st = self.state();
        st.player(d.player).graveyard.iter().find_map(|id| {
            let def = st.pool.get(st.objects[*id].def);
            def.faces
                .iter()
                .position(|f| st.pool.get(*f).name == name)
                .and_then(|i| {
                    let (card, face) = (*id, u8::try_from(i).unwrap_or(0));
                    // Or free (Sins of the Past).
                    [
                        Choice::CastFace { card, face },
                        Choice::CastFaceFree { card, face },
                    ]
                    .into_iter()
                    .find(|c| d.options.contains(c))
                })
        })
    }

    fn has_offering(&self, id: ObjId) -> bool {
        self.state()
            .def_of(id)
            .is_some_and(|def| def.offering.is_some())
    }

    /// `cast "Fire" from graveyard harmonized`: a face of that name offered
    /// so, tapping `tap`.
    fn harmonized_face(&self, d: &Decision, name: &str, by: Option<ObjId>) -> Option<Choice> {
        let st = self.state();
        d.options
            .iter()
            .find(|c| {
                matches!(c, Choice::CastHarmonize { card, tap, face: Some(face), .. }
                    if *tap == by
                        && st
                            .pool
                            .get(st.objects[*card].def)
                            .faces
                            .get(usize::from(*face))
                            .is_some_and(|f| st.pool.get(*f).name == name))
            })
            .cloned()
    }

    /// `cast "Rampant Growth"`: a copy of the prepare spell of that name
    /// of a permanent `p` controls (CR 722.3c), offered while it is
    /// prepared, whatever the permanent has become a copy of since.
    fn prepared_face(&self, p: PlayerId, name: &str) -> Option<Choice> {
        let st = self.state();
        st.permanents_of(p)
            .filter(|id| {
                st.prepare_spell(*id)
                    .is_some_and(|f| st.pool.get(f).name == name)
            })
            .max_by_key(|id| st.objects[*id].prepared())
            .map(|id| Choice::CastFace { card: id, face: 0 })
    }

    /// A card of this name outside the game (`p`'s sideboard, as an
    /// object while a card lets such cards be played: The Holodeck).
    fn outside_card(&self, p: PlayerId, name: &str) -> Option<ObjId> {
        let st = self.state();
        st.player(p)
            .outside
            .iter()
            .copied()
            .find(|id| st.name_of(*id) == name)
    }

    /// A face of this name of a card in `p`'s sideboard, offered or not.
    fn outside_face(&self, p: PlayerId, name: &str) -> Option<Choice> {
        let st = self.state();
        st.player(p).outside.iter().find_map(|id| {
            let faces = &st.pool.get(st.objects[*id].def).faces;
            let i = faces.iter().position(|f| st.pool.get(*f).name == name)?;
            Some(Choice::CastFace {
                card: *id,
                face: u8::try_from(i).unwrap_or(0),
            })
        })
    }

    /// A card of this name on an adventure in `p`'s exile (CR 715.3d).
    fn on_adventure(&self, p: PlayerId, name: &str) -> Option<ObjId> {
        let st = self.state();
        st.player(p)
            .exile
            .iter()
            .copied()
            .find(|id| {
                (st.objects[*id].cast.adventure()
                    || matches!(
                        st.objects[*id].alt,
                        antikythera_core::state::AltCast::Foretold
                            | antikythera_core::state::AltCast::Plotted
                    ))
                    && st.name_of(*id) == name
            })
            .or_else(|| self.playable_in_exile(p, name, false))
    }

    /// The free cast offered of a card that isn't in a hand, by the name of
    /// the card or of its face.
    fn offered_free_elsewhere(&self, d: &Decision, name: &str) -> Option<Choice> {
        let st = self.state();
        let found = d.options.iter().find(|c| {
            let (Choice::CastFree(id) | Choice::CastFaceFree { card: id, .. }) = c else {
                return false;
            };
            let o = &st.objects[*id];
            let named = match c {
                Choice::CastFaceFree { face, .. } => {
                    let f = st.pool.get(o.def).faces[usize::from(*face)];
                    st.pool.get(f).name == name
                }
                _ => st.name_of(*id) == name,
            };
            o.zone != Zone::Hand && named
        });
        found.cloned()
    }

    /// An exiled card `p` may play (impulse draw); failing that, with
    /// `any`, any card in exile by that name (an `illegal` line checks it
    /// can't be played).
    fn playable_in_exile(&self, p: PlayerId, name: &str, any: bool) -> Option<ObjId> {
        let st = self.state();
        st.exile_casts
            .as_ref()
            .and_then(|e| {
                e.playable
                    .iter()
                    .find(|pe| {
                        pe.player == p
                            && st.objects.get(pe.card).is_some_and(|o| {
                                o.zone == Zone::Exile && st.name_of(pe.card) == name
                            })
                    })
                    .map(|pe| pe.card)
            })
            .or_else(|| {
                if !any {
                    return None;
                }
                st.objects
                    .iter()
                    .find(|(id, o)| o.zone == Zone::Exile && st.name_of(*id) == name)
                    .map(|(id, _)| id)
            })
    }

    /// The top card of `p`'s library, if it has this name: "You may cast
    /// creature spells from the top of your library" (CR 601.3).
    fn top_of_library(&self, p: PlayerId, name: &str) -> Option<ObjId> {
        let st = self.state();
        st.player(p)
            .library
            .last()
            .copied()
            .filter(|id| st.name_of(*id) == name)
            // Another player's, which they may play the top card of this
            // turn (Xanathar, Guild Kingpin).
            .or_else(|| {
                st.shared_tops()
                    .iter()
                    .filter(|(who, _)| *who == p)
                    .filter_map(|(_, q)| st.player(*q).library.last().copied())
                    .find(|id| st.name_of(*id) == name)
            })
            // Or play cards from the hand of (Sen Triplets).
            .or_else(|| {
                st.shared_hands()
                    .iter()
                    .filter(|(who, _)| *who == p)
                    .flat_map(|(_, q)| st.player(*q).hand.iter().copied())
                    .find(|id| st.name_of(*id) == name)
            })
    }

    /// The card cast for an alternative cost of its own: in the graveyard
    /// when the line says so (Kethis, the Hidden Hand).
    fn own_way_card(&self, line: usize, p: PlayerId, name: &str, graveyard: bool) -> Res<ObjId> {
        if graveyard {
            self.in_graveyard(line, p, name)
        } else {
            self.in_hand_or_playable(line, p, name)
        }
    }

    /// A card in `p`'s hand, else an exiled card they may play, the top
    /// card of their library or a card in their sideboard: what an alternative cost casts.
    fn in_hand_or_playable(&self, line: usize, p: PlayerId, name: &str) -> Res<ObjId> {
        self.in_hand(line, p, name).or_else(|e| {
            self.playable_in_exile(p, name, false)
                .or_else(|| self.top_of_library(p, name))
                .or_else(|| self.outside_card(p, name))
                .ok_or(e)
        })
    }

    fn in_hand(&self, line: usize, p: PlayerId, name: &str) -> Res<ObjId> {
        self.state()
            .player(p)
            .hand
            .iter()
            .copied()
            .find(|id| self.state().name_of(*id) == name)
            .ok_or_else(|| Failure {
                line,
                message: format!(
                    "\"{name}\" is not in {}'s hand (hand: {})",
                    player_name(p),
                    self.describe_ids(&self.state().player(p).hand)
                ),
            })
    }

    /// Whether `id` is a card in a graveyard with an aftermath half named
    /// `name`.
    fn aftermath_in_graveyard(&self, id: ObjId, name: &str) -> bool {
        let st = self.state();
        st.objects
            .get(id)
            .is_some_and(|o| o.zone == Zone::Graveyard)
            && st.def_of(id).is_some_and(|def| {
                def.faces.iter().any(|f| {
                    let f = st.pool.get(*f);
                    f.name == name && f.keywords.contains(Keyword::Aftermath)
                })
            })
    }

    /// `cannot_activate "X" ability N` would pass without testing anything
    /// if N is past X's last activated ability, now or as printed (it may
    /// have lost them, or have them only at a level). One past it says that
    /// X hasn't been given another; more is an error.
    fn check_ability_number(&self, line: usize, name: &str, n: usize) -> Res<()> {
        let st = self.state();
        let most = st
            .objects
            .iter()
            .filter(|(id, _)| st.name_of(*id) == name)
            .map(|(id, o)| {
                let printed = st.pool.get(o.def).abilities.iter();
                let printed = printed.filter(|a| matches!(a, AbilityDef::Activated(_)));
                activated_places(st, id).len().max(printed.count())
            })
            .max();
        match most {
            Some(most) if most + 1 < n => fail(
                line,
                format!("\"{name}\" has no activated ability {n}: it has {most}"),
            ),
            _ => Ok(()),
        }
    }

    fn in_graveyard(&self, line: usize, p: PlayerId, name: &str) -> Res<ObjId> {
        self.state()
            .player(p)
            .graveyard
            .iter()
            .copied()
            // `cast "Mind" from graveyard`: by its aftermath half (CR
            // 702.127a).
            .find(|id| {
                let st = self.state();
                st.name_of(*id) == name || self.aftermath_in_graveyard(*id, name)
            })
            // One in another player's graveyard that they may cast ("you
            // may cast a spell from among those cards", Locke).
            .or_else(|| {
                let st = self.state();
                st.exile_casts.as_ref().and_then(|e| {
                    e.playable
                        .iter()
                        .map(|pe| (pe.player, pe.card))
                        .find_map(|(q, id)| {
                            (q == p
                                && st
                                    .objects
                                    .get(id)
                                    .is_some_and(|o| o.zone == Zone::Graveyard)
                                && st.name_of(id) == name)
                                .then_some(id)
                        })
                })
            })
            .ok_or_else(|| Failure {
                line,
                message: format!(
                    "\"{name}\" is not in {}'s graveyard (graveyard: {})",
                    player_name(p),
                    self.describe_ids(&self.state().player(p).graveyard)
                ),
            })
    }

    /// A creature `p` controls named `name`, other than those in `used`.
    fn creature_of(&self, line: usize, p: PlayerId, name: &str, used: &[ObjId]) -> Res<ObjId> {
        let st = self.state();
        st.battlefield
            .iter()
            .copied()
            .filter(|id| st.objects[*id].controller == p && !used.contains(id))
            .find(|id| st.name_of(*id) == name)
            .ok_or_else(|| Failure {
                line,
                message: format!(
                    "{} controls no (further) \"{name}\" (battlefield: {})",
                    player_name(p),
                    self.describe_ids(&st.permanents_of(p).collect::<Vec<_>>())
                ),
            })
    }

    fn attacker_named(&self, line: usize, name: &str) -> Res<ObjId> {
        let st = self.state();
        st.combat
            .as_ref()
            .map(|c| c.attackers.iter().map(|a| a.id).collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .find(|id| st.name_of(*id) == name)
            .ok_or_else(|| Failure {
                line,
                message: format!("\"{name}\" is not attacking"),
            })
    }

    /// Resolve an object reference against the battlefield. One match is
    /// required unless the reference names a controller, in which case the
    /// first match under that controller is used.
    /// A named object on the battlefield (or, failing that, a spell on the
    /// stack, or a card in a graveyard, for "target creature card in your
    /// graveyard").
    fn resolve_obj(&self, line: usize, r: &ObjRef) -> Res<ObjId> {
        let st = self.state();
        let mut matches: Vec<ObjId> = st
            .battlefield
            .iter()
            .copied()
            .filter(|id| r.player.is_none_or(|p| st.objects[*id].controller == p))
            .filter(|id| st.name_of(*id) == r.name)
            .collect();
        if matches.is_empty() {
            // A spell on the stack, for "target spell".
            matches = st
                .stack
                .iter()
                .copied()
                .filter(|id| st.objects[*id].kind != ObjKind::Ability)
                .filter(|id| r.player.is_none_or(|p| st.objects[*id].controller == p))
                .filter(|id| st.name_of(*id) == r.name)
                .collect();
        }
        if matches.is_empty() {
            matches = st
                .players
                .iter()
                .flat_map(|p| p.graveyard.iter().copied())
                .filter(|id| r.player.is_none_or(|p| st.objects[*id].owner == p))
                .filter(|id| st.name_of(*id) == r.name)
                .collect();
        }
        if matches.is_empty() {
            // A card in exile, for "target exiled card with warp".
            matches = st
                .players
                .iter()
                .flat_map(|p| p.exile.iter().copied())
                .filter(|id| r.player.is_none_or(|p| st.objects[*id].owner == p))
                .filter(|id| st.name_of(*id) == r.name)
                .collect();
        }
        matches.sort_by_key(|id| st.objects[*id].timestamp);
        match (matches.len(), r.player, r.pick) {
            (0, None, _) => fail(line, format!("no \"{}\" on the battlefield", r.name)),
            (0, Some(p), _) => fail(
                line,
                format!("{} controls no \"{}\"", player_name(p), r.name),
            ),
            (_, _, Some(Pick::Newest)) => Ok(matches[matches.len() - 1]),
            (_, _, Some(Pick::Oldest | Pick::Any | Pick::All))
            | (1, _, None)
            | (_, Some(_), None) => Ok(matches[0]),
            (n, None, None) => fail(
                line,
                format!(
                    "{n} objects named \"{}\" on the battlefield; qualify with A or B, or oldest/newest",
                    r.name
                ),
            ),
        }
    }

    /// An `illegal activate ... mode N` must name a mode the ability has: an
    /// authoring error must not pass as a refusal. An ability not offered
    /// is looked for among those of the permanents of that name.
    fn check_ability_mode(
        &self,
        line: usize,
        source: &str,
        m: usize,
        offered: Option<&Choice>,
    ) -> Res<()> {
        let st = self.state();
        let modes_of = |a: AbilityId| match st.pool.ability(a) {
            ab @ AbilityDef::Activated(_) => match ab.effects() {
                [antikythera_core::card::Effect::Modes(modes)] => modes.len(),
                _ => 0,
            },
            _ => 0,
        };
        let most = if let Some(Choice::Activate { ability, .. }) = offered {
            Some(modes_of(*ability))
        } else {
            // None there to look at: the refusal stands.
            st.objects
                .iter()
                .filter(|(id, o)| o.zone == Zone::Battlefield && st.name_of(*id) == source)
                .filter_map(|(id, _)| st.characteristics(id))
                .flat_map(|c| {
                    c.abilities
                        .iter()
                        .copied()
                        .map(modes_of)
                        .collect::<Vec<_>>()
                })
                .filter(|n| *n > 0)
                .max()
        };
        match most {
            Some(0) => fail(line, format!("\"{source}\"'s ability is not modal")),
            Some(n) if m > n => fail(line, format!("\"{source}\"'s ability has {n} modes")),
            _ => Ok(()),
        }
    }

    /// For an `illegal` line with targets: on a copy of the game, take the
    /// action and answer target choices as scripted; whether the engine
    /// refuses one of the scripted targets (other choices take the first
    /// option, the mode and X the scripted ones; a scripted mode, X or
    /// replicate count not offered counts as refused, CR 700.2a). A
    /// scripted target the engine never asks for (a variable group with
    /// nothing legal to choose, CR 601.2c) counts as refused, and so does a
    /// scripted sacrifice or discard not among those offered (CR 601.2b,
    /// h); one never asked for is an authoring error.
    #[allow(clippy::too_many_lines)] // one arm per decision a cast asks
    fn scripted_target_refused(
        &self,
        idx: ChoiceId,
        targets: &[TargetRef],
        scripted: ScriptedChoices<'_>,
        line: usize,
    ) -> Res<bool> {
        let ScriptedChoices {
            mut mode,
            x,
            promised,
            mut kicked,
            other_cost,
            mut sacrifice,
            mut discard,
        } = scripted;
        let mut sim = self.engine.clone();
        if sim.step(idx).is_err() {
            return Ok(false);
        }
        let mut asked = 0;
        let mut replicated = false;
        for _ in 0..64 {
            let StepResult::Decision(d) = sim.current().clone() else {
                return Ok(false);
            };
            // The optional costs are settled before targets (CR 601.2b-c):
            // one scripted `kicked` the engine never asked about can't be
            // paid.
            match d.kind {
                DecisionKind::Kicker { .. }
                | DecisionKind::Multikicker { .. }
                | DecisionKind::Buyback { .. }
                | DecisionKind::Offspring { .. }
                | DecisionKind::Gift { .. }
                | DecisionKind::OptionalCost { .. } => kicked = false,
                DecisionKind::ChooseTarget { .. } | DecisionKind::PriorityAction if kicked => {
                    return self.unkicked_refusal(idx, line);
                }
                _ => {}
            }
            let pick = match d.kind {
                // What `sacrificing` or `discarding` names.
                DecisionKind::ChooseSacrifice { .. }
                | DecisionKind::Bargain { .. }
                | DecisionKind::Casualty { .. }
                    if let Some(name) = sacrifice.take() =>
                {
                    match cost_named(sim.state(), &d, name) {
                        Some(k) => k,
                        None => return Ok(true),
                    }
                }
                DecisionKind::ChooseDiscardCost { .. } if let Some(name) = discard.take() => {
                    match cost_named(sim.state(), &d, name) {
                        Some(k) => k,
                        None => return Ok(true),
                    }
                }
                // "Buyback—Sacrifice a land.": paid only if `kicked`, with
                // the permanent named (unnamed, the first).
                DecisionKind::Buyback { .. } if promised => match sacrifice.take() {
                    Some(name) => match cost_named(sim.state(), &d, name) {
                        Some(k) => k,
                        None => return Ok(true),
                    },
                    None => index_of(&d, &Choice::Accept).unwrap_or(0),
                },
                DecisionKind::Buyback { .. }
                | DecisionKind::Bargain { .. }
                | DecisionKind::Casualty { .. } => index_of(&d, &Choice::Decline).unwrap_or(0),
                DecisionKind::ChooseAdditionalCost { .. } => {
                    index_of(&d, &Choice::Mode(usize::from(other_cost))).unwrap_or(0)
                }
                // `mode N`, for the spell or ability itself only.
                DecisionKind::ChooseMode { .. } => match mode.take() {
                    Some(m) => match index_of(&d, &Choice::Mode(m - 1)) {
                        Some(i) => i,
                        None => return Ok(true),
                    },
                    None => 0,
                },
                // `replicated N` is the first instance's (CR 702.56b).
                DecisionKind::Replicate { .. } if std::mem::replace(&mut replicated, true) => 0,
                // A replicate count the mana can't pay for counts as
                // refused (CR 702.56a), and so does a scripted X the
                // engine doesn't offer (above what the mana or the cost's
                // other parts allow, CR 601.2b).
                DecisionKind::Replicate { .. }
                | DecisionKind::Multikicker { .. }
                | DecisionKind::ChooseX { .. } => match x {
                    Some(x) => match index_of(&d, &Choice::X(x)) {
                        Some(i) => i,
                        None => return Ok(true),
                    },
                    None => 0,
                },
                DecisionKind::PhyrexianLife { .. } => match self.pending_life {
                    Some(n) => match index_of(&d, &Choice::X(n)) {
                        Some(i) => i,
                        None => return Ok(true),
                    },
                    None => 0,
                },
                DecisionKind::ChooseTarget { index, .. } => {
                    // A target named for a place passed over, with nothing
                    // legal to choose for it.
                    if targets
                        .get(asked..index)
                        .is_some_and(|skipped| skipped.iter().any(is_named))
                    {
                        return Ok(true);
                    }
                    let Some(tr) = targets.get(index) else {
                        return Ok(false);
                    };
                    asked = asked.max(index + 1);
                    if matches!(tr, TargetRef::Auto) {
                        0
                    } else if matches!(tr, TargetRef::None) {
                        match index_of(&d, &Choice::Done) {
                            Some(k) => k,
                            None => return Ok(true),
                        }
                    } else {
                        let t = self.target_for(&d, line, tr)?;
                        match index_of(&d, &Choice::Target(t)) {
                            Some(k) => k,
                            None => return Ok(true),
                        }
                    }
                }
                // A trailing `none` the engine declined itself (nothing
                // legal) is never asked.
                DecisionKind::PriorityAction => {
                    let needed = targets.len()
                        - targets
                            .iter()
                            .rev()
                            .take_while(|t| matches!(t, TargetRef::None))
                            .count();
                    if asked < needed {
                        return Ok(true);
                    }
                    if let Some(name) = sacrifice.or(discard) {
                        return fail(
                            line,
                            format!("the cast never asked for \"{name}\" to be given up as a cost"),
                        );
                    }
                    return Ok(false);
                }
                // Kicked, or the gift promised, only if scripted: either
                // changes the spell's targets (CR 601.2c, 702.174m).
                DecisionKind::Kicker { .. }
                | DecisionKind::Gift { .. }
                | DecisionKind::Offspring { .. }
                | DecisionKind::OptionalCost { .. } => {
                    let want = if promised {
                        Choice::Accept
                    } else {
                        Choice::Decline
                    };
                    index_of(&d, &want).unwrap_or(0)
                }
                _ => 0,
            };
            if sim.step(pick).is_err() {
                return Ok(false);
            }
        }
        Ok(false)
    }

    /// An `illegal cast ... kicked` whose optional cost the engine didn't
    /// ask about: refused, since the player can't pay it, if the card
    /// offered as option `idx` has one; otherwise an authoring error.
    fn unkicked_refusal(&self, idx: ChoiceId, line: usize) -> Res<bool> {
        let StepResult::Decision(d) = self.engine.current() else {
            return Ok(false);
        };
        let def = d
            .options
            .get(idx as usize)
            .and_then(Choice::card)
            .and_then(|id| self.state().def_of(id));
        match def {
            Some(def)
                if def.kicker.is_none()
                    && def.kicker_cost.is_none()
                    && def.multikicker.is_none()
                    && def.buyback.is_none()
                    && def.buyback_sacrifice.is_none()
                    && def.buyback_discard == 0
                    && def.offspring.is_none()
                    && def.gift.is_none()
                    && def.optional_cost.is_none() =>
            {
                fail(
                    line,
                    format!("\"{}\" has no optional cost to be kicked with", def.name),
                )
            }
            _ => Ok(true),
        }
    }

    /// `resolve_target` for a target decision: when the named object is
    /// not among the options, an ability on the stack named after its
    /// source that is ("target activated ability"), or a spell there of
    /// that name that is ("target spell", with a permanent of the same name
    /// on the battlefield): the newest, unless `oldest` is written.
    fn target_for(&self, d: &Decision, line: usize, tr: &TargetRef) -> Res<Target> {
        let t = self.resolve_target(line, tr)?;
        if index_of(d, &Choice::Target(t)).is_some() {
            return Ok(t);
        }
        let TargetRef::Object(r) = tr else {
            return Ok(t);
        };
        let st = self.state();
        let find = |ability: bool| {
            let mut legal = st.stack.iter().copied().filter(|id| {
                (st.objects[*id].kind == ObjKind::Ability) == ability
                    && r.player.is_none_or(|p| st.objects[*id].controller == p)
                    && st.name_of(*id) == r.name
                    && index_of(d, &Choice::Target(Target::Object(*id))).is_some()
            });
            if matches!(r.pick, Some(Pick::Oldest)) {
                legal.next()
            } else {
                legal.last()
            }
        };
        Ok(find(true).or_else(|| find(false)).map_or(t, Target::Object))
    }

    /// Whether the stack is as an `in response to` line wants it.
    fn responds(&self, r: &Response) -> bool {
        let st = self.state();
        let found = st.stack.iter().any(|id| {
            let o = &st.objects[*id];
            let ability = o.kind == ObjKind::Ability;
            st.name_of(*id) == r.name
                && match r.what {
                    // (Without the spell there may be its enters trigger.)
                    RespondTo::Any => !r.not || !ability,
                    RespondTo::Trigger => ability && r.nth.is_none_or(|n| self.is_trigger(*id, n)),
                    RespondTo::Copy => !ability && o.cast.copy(),
                    RespondTo::Top => st.stack.last() == Some(id),
                }
        });
        found != r.not
    }

    /// Whether there is an object of each target's name for `spell` to aim
    /// at: one still a spell on the stack only if it targets spells.
    fn targets_there(&self, p: PlayerId, spell: &str, targets: &[TargetRef]) -> bool {
        let st = self.state();
        let at_spells = self
            .in_hand(0, p, spell)
            .ok()
            .and_then(|id| st.def_of(id))
            .is_some_and(|d| d.cast_targets().iter().any(|t| t.is_spell()));
        targets.iter().all(|t| match t {
            TargetRef::Object(r) => {
                let any = ObjRef {
                    pick: Some(Pick::Any),
                    ..r.clone()
                };
                self.resolve_obj(0, &any)
                    .is_ok_and(|id| at_spells || st.objects[id].zone != Zone::Stack)
            }
            _ => true,
        })
    }

    /// Whether the ability on the stack is its source's Nth triggered one.
    fn is_trigger(&self, id: ObjId, n: usize) -> bool {
        let st = self.state();
        st.objects[id].ability.is_some_and(|on_stack| {
            let source = st.pool.get(st.objects[on_stack.source].def);
            source
                .ability_ids
                .iter()
                .filter(|a| matches!(st.pool.ability(**a), AbilityDef::Triggered(_)))
                .nth(n - 1)
                == Some(&on_stack.ability)
        })
    }

    /// The source and the ability of the first activation offered whose text
    /// begins with `text`.
    fn offered_by_text(&self, d: &Decision, text: &str) -> Option<(ObjId, AbilityId)> {
        let st = self.state();
        d.options.iter().find_map(|c| {
            let Choice::Activate {
                source, ability, ..
            } = c
            else {
                return None;
            };
            let AbilityDef::Activated(a) = st.pool.ability(*ability) else {
                return None;
            };
            let name = st.name_of(*source);
            let want = plain_ability(text, name);
            // (Scavenge given to a card has the giver's text.)
            let given = a.cost.own_mana && a.cost.exile_self;
            (plain_ability(&a.text, name).starts_with(&want) || given && want == "scavenge")
                .then_some((*source, *ability))
        })
    }

    /// `can_activate ability "..."`, `can_cast "X" overloaded` and
    /// `can_unmorph "X"`: whether the decision offers it. `None` for any
    /// other assertion.
    fn check_offered(&self, d: &Decision, line: usize, a: &Assertion) -> Option<Res<()>> {
        let st = self.state();
        let (what, can, want) = match a {
            Assertion::CanActivateText(text, want) => (
                format!("an ability \"{text}\""),
                self.offered_by_text(d, text).is_some()
                    || text.strip_prefix("{T}: Add ").is_some_and(|m| {
                        d.options.iter().any(|c| {
                            matches!(c, Choice::TapForMana { .. })
                                && c.describe(st).ends_with(m.trim_end_matches('.'))
                        })
                    }),
                *want,
            ),
            Assertion::CanCastAs { name, how, want } => (
                format!("cast \"{name}\" {how}"),
                d.options.iter().any(|c| self.casts_as(c, name, how)),
                *want,
            ),
            Assertion::CanSpecial { verb, name, want } => {
                let named = |id: ObjId| {
                    st.name_of(id) == name
                        || st
                            .def_of(id)
                            .is_some_and(|d| d.faces.iter().any(|f| st.pool.get(*f).name == *name))
                };
                let can = d.options.iter().any(|c| match (c, verb.as_str()) {
                    (Choice::TurnFaceUp(id), "unmorph") => {
                        [st.objects[*id].card, st.face_up_def(*id)]
                            .iter()
                            .any(|c| st.pool.get(*c).name == *name)
                    }
                    (Choice::Suspend(id), "suspend")
                    | (Choice::Foretell(id), "foretell")
                    | (Choice::Plot(id), "plot") => named(*id),
                    (Choice::Unlock { obj, door }, "unlock") => st
                        .pool
                        .get(st.objects[*obj].def)
                        .doors
                        .as_deref()
                        .is_some_and(|d| st.pool.get(d.half(*door)).name == *name),
                    _ => false,
                });
                (format!("{verb} \"{name}\""), can, *want)
            }
            _ => return None,
        };
        Some(if can == want {
            Ok(())
        } else {
            fail(
                line,
                format!(
                    "{what} is {} for {}; legal options: {}",
                    if can { "legal" } else { "not legal" },
                    player_name(d.player),
                    self.describe_options(d)
                ),
            )
        })
    }

    /// Whether the option casts the card (or the face) of that name in the
    /// way `how` says.
    fn casts_as(&self, c: &Choice, name: &str, how: &str) -> bool {
        let st = self.state();
        let (card, face) = match c {
            Choice::Cast(id)
            | Choice::CastFaceDown(id)
            | Choice::CastEvoke(id)
            | Choice::CastDash(id)
            | Choice::CastWarp(id)
            | Choice::CastPermitted(id)
            | Choice::CastFlashback(id)
            | Choice::CastEscaped(id)
            | Choice::CastFree(id)
            | Choice::CastFreePrototyped(id)
            | Choice::CastSneak(id)
            | Choice::CastImpending(id)
            | Choice::CastWebSlinging(id)
            | Choice::CastAlt(id)
            | Choice::CastBestow(id)
            | Choice::CastMutate(id)
            | Choice::CastOverload(id)
            | Choice::CastAwaken(id)
            | Choice::CastDisturb(id) => (*id, None),
            Choice::CastOffered { card, .. } => (*card, None),
            Choice::CastFace { card, face }
            | Choice::CastFaceAlt { card, face }
            | Choice::CastFaceFree { card, face } => (*card, Some(usize::from(*face))),
            Choice::CastHarmonize { card, face, .. } => (*card, face.map(usize::from)),
            _ => return false,
        };
        let def = st.pool.get(st.objects[card].def);
        let faces: Vec<&str> = def
            .faces
            .iter()
            .map(|f| st.pool.get(*f).name.as_str())
            .collect();
        let named = match face {
            Some(i) => faces.get(i).is_some_and(|f| *f == name),
            // Disturbed, the card is cast as its back face.
            None => {
                st.name_of(card) == name
                    || def.name == name
                    || (how == "disturbed" && faces.contains(&name))
            }
        };
        let text = self.describe_choice(c);
        named
            && match how {
                "from graveyard" => st.objects[card].zone == Zone::Graveyard,
                "from exile" => st.objects[card].zone == Zone::Exile,
                "face_down" => matches!(c, Choice::CastFaceDown(_)),
                "blitzed" | "prototyped" => text.ends_with("alternative"),
                _ => text.split(' ').any(|w| w == how),
            }
    }

    fn resolve_target(&self, line: usize, tr: &TargetRef) -> Res<Target> {
        Ok(match tr {
            TargetRef::Player(p) => Target::Player(*p),
            TargetRef::Object(r) => Target::Object(self.resolve_obj(line, r)?),
            TargetRef::Auto | TargetRef::None => {
                return fail(line, "`auto` and `none` cannot name a specific target");
            }
        })
    }

    fn line_of_kind(&self, pos: Position, player: PlayerId, kind: &str) -> usize {
        self.actions
            .iter()
            .filter(|a| a.player == player && a.turn == pos.turn && a.action.kind_name() == kind)
            .map(|a| a.line)
            .next()
            .unwrap_or(0)
    }

    fn unexpected(&self, d: &Decision, what: &str) -> Failure {
        Failure {
            line: 0,
            message: format!(
                "{what} in {:?} decision: {}",
                d.kind,
                self.describe_options(d)
            ),
        }
    }

    // ----- assertions --------------------------------------------------------

    #[allow(clippy::too_many_lines)] // one arm per assertion kind
    fn check(&self, line: usize, a: &Assertion) -> Res<()> {
        let st = self.state();
        match a {
            Assertion::Life(p, want) => {
                let have = st.player(*p).life;
                expect(line, format!("life of {}", player_name(*p)), have, *want)
            }
            Assertion::Poison(p, want) => {
                let have = st.player(*p).poison;
                expect(line, format!("poison of {}", player_name(*p)), have, *want)
            }
            Assertion::Rad(p, want) => {
                let have = st.player(*p).rad;
                expect(line, format!("rad of {}", player_name(*p)), have, *want)
            }
            Assertion::Energy(p, want) => {
                let have = st.player(*p).energy;
                expect(line, format!("energy of {}", player_name(*p)), have, *want)
            }
            Assertion::Designation { key, player, want } => {
                let have = designation(st, key, *player);
                let what = match player {
                    Some(p) => format!("{key} of {}", player_name(*p)),
                    None => key.clone(),
                };
                if have == *want {
                    Ok(())
                } else {
                    fail(line, format!("{what} is {have:?}, expected {want:?}"))
                }
            }
            Assertion::ZoneContains {
                zone,
                player,
                name,
                count,
            } => {
                let named = self.name_in_zone(*zone, name);
                let have = self
                    .zone_names(*zone, *player)
                    .iter()
                    .filter(|n| *n == name || **n == named)
                    .count();
                match count {
                    Some(want) => expect(
                        line,
                        format!(
                            "copies of \"{name}\" in {}'s {zone:?}",
                            player_name(*player)
                        ),
                        have,
                        *want,
                    ),
                    None if have >= 1 => Ok(()),
                    None => fail(
                        line,
                        format!(
                            "{}'s {zone:?} does not contain \"{name}\" (contains: {})",
                            player_name(*player),
                            join(&self.zone_names(*zone, *player))
                        ),
                    ),
                }
            }
            Assertion::ZoneLacks { zone, player, name } => {
                if self.zone_names(*zone, *player).iter().any(|n| n == name) {
                    fail(
                        line,
                        format!(
                            "{}'s {zone:?} contains \"{name}\" but should not",
                            player_name(*player)
                        ),
                    )
                } else {
                    Ok(())
                }
            }
            Assertion::ZoneCount {
                zone,
                player,
                count,
            } => expect(
                line,
                format!("cards in {}'s {zone:?}", player_name(*player)),
                self.zone_names(*zone, *player).len(),
                *count,
            ),
            Assertion::Power(r, want) => {
                let id = self.resolve_obj(line, r)?;
                let c = st.characteristics(id).expect("object exists");
                expect(line, format!("power of \"{}\"", r.name), c.power(), *want)
            }
            Assertion::Toughness(r, want) => {
                let id = self.resolve_obj(line, r)?;
                let c = st.characteristics(id).expect("object exists");
                expect(
                    line,
                    format!("toughness of \"{}\"", r.name),
                    c.toughness(),
                    *want,
                )
            }
            Assertion::Damage(r, want) => {
                let id = self.resolve_obj(line, r)?;
                expect(
                    line,
                    format!("damage on \"{}\"", r.name),
                    st.objects[id].damage,
                    *want,
                )
            }
            // `assert tapped any "X"` / `all "X"`: some, or every,
            // permanent of that name is.
            Assertion::Tapped(r, want) if matches!(r.pick, Some(Pick::Any | Pick::All)) => {
                let named: Vec<ObjId> = st
                    .battlefield
                    .iter()
                    .copied()
                    .filter(|id| r.player.is_none_or(|p| st.objects[*id].controller == p))
                    .filter(|id| st.name_of(*id) == r.name)
                    .collect();
                let right = named
                    .iter()
                    .filter(|id| st.objects[**id].tapped == *want)
                    .count();
                let ok = if r.pick == Some(Pick::All) {
                    right == named.len() && right > 0
                } else {
                    right > 0
                };
                if ok {
                    return Ok(());
                }
                let word = if *want { "tapped" } else { "untapped" };
                fail(
                    line,
                    format!(
                        "{right} of {} \"{}\" on the battlefield are {word}",
                        named.len(),
                        r.name
                    ),
                )
            }
            Assertion::Pt(r, power, toughness) => {
                let have: Vec<(i32, i32)> = if matches!(r.pick, Some(Pick::Any | Pick::All)) {
                    st.battlefield
                        .iter()
                        .copied()
                        .filter(|id| r.player.is_none_or(|p| st.objects[*id].controller == p))
                        .filter(|id| st.name_of(*id) == r.name)
                        .filter_map(|id| st.characteristics(id))
                        .map(|c| (c.power(), c.toughness()))
                        .collect()
                } else {
                    let id = self.resolve_obj(line, r)?;
                    st.characteristics(id)
                        .map(|c| (c.power(), c.toughness()))
                        .into_iter()
                        .collect()
                };
                let want = (*power, *toughness);
                let ok = if r.pick == Some(Pick::All) {
                    !have.is_empty() && have.iter().all(|pt| *pt == want)
                } else {
                    have.contains(&want)
                };
                if ok {
                    return Ok(());
                }
                fail(
                    line,
                    format!(
                        "power/toughness of \"{}\" is {have:?}, expected {power}/{toughness}",
                        r.name
                    ),
                )
            }
            Assertion::CanCast(..)
            | Assertion::CanPlay(..)
            | Assertion::CanActivate(..)
            | Assertion::CanActivateText(..)
            | Assertion::CanCastAs { .. }
            | Assertion::CanSpecial { .. } => fail(
                line,
                "can_cast and can_activate belong in a `check` action, where a player has priority",
            ),
            Assertion::TappedCount(name, want_tapped, count) => {
                let n = st
                    .battlefield
                    .iter()
                    .filter(|id| st.name_of(**id) == name.as_str())
                    .filter(|id| st.objects[**id].tapped == *want_tapped)
                    .count();
                let word = if *want_tapped { "tapped" } else { "untapped" };
                expect(
                    line,
                    format!("{word} permanents named \"{name}\""),
                    n,
                    *count,
                )
            }
            Assertion::Tapped(r, want) => {
                let id = self.resolve_obj(line, r)?;
                expect(
                    line,
                    format!("tapped state of \"{}\"", r.name),
                    st.objects[id].tapped,
                    *want,
                )
            }
            Assertion::Known(p, name, want) => {
                // A face-down permanent by the card it is (CR 708.5).
                let face_down = st.battlefield.iter().any(|id| {
                    st.face_down_card_for(*p, *id)
                        .is_some_and(|c| st.pool.get(c).name == *name)
                });
                let known = face_down
                    || st
                        .players
                        .iter()
                        .flat_map(|q| q.library.iter().chain(q.hand.iter()))
                        .any(|id| st.name_of(*id) == *name && st.knows(*p, *id))
                    // A card in exile: face up, known to all; face down,
                    // to those who may look (CR 406.3).
                    || st
                        .players
                        .iter()
                        .flat_map(|q| q.exile.iter())
                        .any(|id| st.name_of(*id) == *name && st.knows(*p, *id));
                expect(
                    line,
                    format!("whether {} knows \"{name}\"", player_name(*p)),
                    known,
                    *want,
                )
            }
            Assertion::ExiledFaceDown(name, want) => {
                let found: Vec<bool> = st
                    .players
                    .iter()
                    .flat_map(|q| q.exile.iter())
                    .filter(|id| st.name_of(**id) == *name)
                    .map(|id| st.objects[*id].exiled_face_down())
                    .collect();
                if found.is_empty() {
                    fail(line, format!("no card named \"{name}\" in exile"))
                } else {
                    expect(
                        line,
                        format!("whether \"{name}\" is exiled face down"),
                        found.contains(want),
                        true,
                    )
                }
            }
            Assertion::Winner(p) => match st.result {
                Some(GameResult::Win { winner }) if winner == *p => Ok(()),
                other => fail(
                    line,
                    format!("expected {} to win; result is {other:?}", player_name(*p)),
                ),
            },
            Assertion::Draw => match st.result {
                Some(GameResult::Draw) => Ok(()),
                other => fail(line, format!("expected a draw; result is {other:?}")),
            },
            Assertion::GameOver(want) => {
                expect(line, "game over".to_string(), st.result.is_some(), *want)
            }
            Assertion::Turn(want) => expect(line, "turn".to_string(), st.turn_number, *want),
            Assertion::Step(want) => {
                if st.step == *want {
                    Ok(())
                } else {
                    fail(
                        line,
                        format!(
                            "step is {} but expected {}",
                            step_name(st.step),
                            step_name(*want)
                        ),
                    )
                }
            }
            Assertion::StackCount(want) => expect(
                line,
                "objects on the stack".to_string(),
                st.stack.len(),
                *want,
            ),
            Assertion::StackTop(want) => {
                let have = st
                    .stack
                    .last()
                    .map_or("nothing".to_string(), |id| st.name_of(*id).to_string());
                if have == *want {
                    Ok(())
                } else {
                    fail(
                        line,
                        format!("top of the stack is {have}, expected \"{want}\""),
                    )
                }
            }
            Assertion::HasKeyword(r, kw, want) => {
                let id = self.resolve_obj(line, r)?;
                let c = st.characteristics(id).expect("object exists");
                let Some(k) = keyword_by_name(kw) else {
                    return fail(line, format!("unknown keyword `{kw}`"));
                };
                expect(line, format!("\"{}\" has {kw}", r.name), c.has(k), *want)
            }
            Assertion::Is(r, what, want) => {
                let id = self.resolve_obj(line, r)?;
                let c = st.characteristics(id).expect("object exists");
                let lower = what.to_lowercase();
                let have = if let Some(t) = card_type_by_name(&lower) {
                    c.types.contains(t)
                } else if let Some(t) = supertype_by_name(&lower) {
                    c.supertypes.contains(t)
                } else if let Some(col) = color_by_name(&lower) {
                    c.colors.contains(col)
                } else if lower == "colorless" {
                    c.colors.is_colorless()
                } else if let Some(sub) = st
                    .pool
                    .subtype_lookup(what)
                    .or_else(|| st.pool.subtype_lookup(&capitalize(&lower)))
                {
                    c.has_subtype(sub)
                } else {
                    return fail(line, format!("unknown type, subtype, or color `{what}`"));
                };
                expect(line, format!("\"{}\" is {what}", r.name), have, *want)
            }
            Assertion::Counters(r, kind, want) => {
                let id = self.resolve_obj(line, r)?;
                let Some(k) = CounterKind::by_name(&kind.replace('_', " ")) else {
                    return fail(line, format!("unknown counter kind `{kind}`"));
                };
                expect(
                    line,
                    format!("{kind} counters on \"{}\"", r.name),
                    st.objects[id].counters(k),
                    *want,
                )
            }
            Assertion::Attached(aura, to) => {
                let a = self.resolve_obj(line, aura)?;
                let t = self.resolve_obj(line, to)?;
                if st.objects[a].attached_to == Some(t) {
                    return Ok(());
                }
                let have = st.objects[a]
                    .attached_to
                    .map_or("nothing".to_string(), |x| format!("\"{}\"", st.name_of(x)));
                fail(
                    line,
                    format!(
                        "\"{}\" is attached to {have}, expected \"{}\"",
                        aura.name, to.name
                    ),
                )
            }
            Assertion::NoAbilities(r) => {
                let id = self.resolve_obj(line, r)?;
                let c = st.characteristics(id).expect("object exists");
                // What an effect says about it ("its activated abilities
                // can't be activated") is no ability of it (CR 113.12).
                if c.has_no_listed_abilities() || c.has_no_abilities() {
                    Ok(())
                } else {
                    fail(
                        line,
                        format!(
                            "\"{}\" has abilities: keywords {:?}, {} other",
                            r.name,
                            c.keywords,
                            c.abilities.len()
                        ),
                    )
                }
            }
        }
    }

    /// The name a card `name` names has in `zone`: a back face's or a
    /// Room door's card has its front face's or its full name off the
    /// battlefield and the stack (`whole_card`).
    fn name_in_zone(&self, zone: Zone, name: &str) -> String {
        let pool = &self.state().pool;
        match pool.lookup(name) {
            Some(def) if !matches!(zone, Zone::Battlefield | Zone::Stack | Zone::Command) => {
                pool.get(whole_card(pool, def)).name.clone()
            }
            _ => name.to_string(),
        }
    }

    fn zone_names(&self, zone: Zone, p: PlayerId) -> Vec<String> {
        let st = self.state();
        let ids: Vec<ObjId> = match zone {
            Zone::Battlefield => st.permanents_of(p).collect(),
            Zone::Stack => st.stack.clone(),
            Zone::Command => Vec::new(),
            Zone::Library => st.player(p).library.iter().rev().copied().collect(),
            z => st.player(p).zone_mut_free(z).to_vec(),
        };
        let mut names: Vec<String> = ids.iter().map(|id| st.name_of(*id).to_string()).collect();
        // CR 722.3c: while a permanent is prepared, a copy of its prepare
        // spell is in exile. The engine keeps a mark on the permanent in
        // its place; the exile zone is shown with the copy.
        if zone == Zone::Exile {
            for id in st.permanents_of(p) {
                if st.objects[id].prepared()
                    && let Some(f) = st.prepare_spell(id)
                {
                    names.push(st.pool.get(f).name.clone());
                }
            }
        }
        names
    }

    // ----- descriptions for messages -------------------------------------------

    fn describe_ids(&self, ids: &[ObjId]) -> String {
        if ids.is_empty() {
            return "nothing".to_string();
        }
        join(
            &ids.iter()
                .map(|id| format!("\"{}\"", self.state().name_of(*id)))
                .collect::<Vec<_>>(),
        )
    }

    fn describe_target(&self, t: Target) -> String {
        match t {
            Target::Player(p) => format!("player {}", player_name(p)),
            Target::Object(id) => format!("\"{}\"", self.state().name_of(id)),
        }
    }

    fn describe_blocks(&self, blocks: &[(ObjId, ObjId)]) -> String {
        if blocks.is_empty() {
            return "nothing".to_string();
        }
        join(
            &blocks
                .iter()
                .map(|(b, a)| {
                    format!(
                        "\"{}\" with \"{}\"",
                        self.state().name_of(*a),
                        self.state().name_of(*b)
                    )
                })
                .collect::<Vec<_>>(),
        )
    }

    fn describe_division(&self, div: &[(Target, u32)]) -> String {
        join(
            &div.iter()
                .map(|(t, n)| format!("{} {n}", self.describe_target(*t)))
                .collect::<Vec<_>>(),
        )
    }

    #[allow(clippy::too_many_lines)] // one arm per choice kind
    fn describe_choice(&self, c: &Choice) -> String {
        match c {
            Choice::Keep => "keep".into(),
            Choice::Mulligan => "mulligan".into(),
            Choice::Bottom(id) => format!("bottom {}", self.describe_ids(&[*id])),
            Choice::Pass => "pass".into(),
            Choice::PlayLand(id) => format!("play {}", self.describe_ids(&[*id])),
            Choice::Cast(id) => format!("cast {}", self.describe_ids(&[*id])),
            Choice::CastFace { card, face } => {
                format!("cast face {face} of {}", self.describe_ids(&[*card]))
            }
            Choice::CastFaceAlt { card, face } => {
                format!(
                    "cast face {face} of {} alternative",
                    self.describe_ids(&[*card])
                )
            }
            Choice::CastFaceFree { card, face } => {
                format!("cast face {face} of {} free", self.describe_ids(&[*card]))
            }
            Choice::CastFaceDown(id) => format!("cast {} face down", self.describe_ids(&[*id])),
            Choice::Unlock { .. } | Choice::IgnoreSearchBan(_) => c.describe(self.state()),
            Choice::CastEvoke(id) => format!("cast {} evoked", self.describe_ids(&[*id])),
            Choice::CastDash(id) => format!("cast {} dashed", self.describe_ids(&[*id])),
            Choice::CastWarp(id) => format!("cast {} warped", self.describe_ids(&[*id])),
            Choice::CastPermitted(id) | Choice::CastFlashback(id) => {
                format!(
                    "cast {} from graveyard permitted",
                    self.describe_ids(&[*id])
                )
            }
            Choice::CastEscaped(id) => {
                format!("cast {} from graveyard escaped", self.describe_ids(&[*id]))
            }
            Choice::CastOffered { card, how } => format!(
                "cast {}{} alternative",
                self.describe_ids(&[*card]),
                if *how == AltCast::Free { " free" } else { "" }
            ),
            Choice::CastFree(id) => format!("cast {} free", self.describe_ids(&[*id])),
            Choice::CastFreePrototyped(id) => {
                format!("cast {} free prototyped", self.describe_ids(&[*id]))
            }
            Choice::CastSneak(id) => format!("cast {} sneaked", self.describe_ids(&[*id])),
            Choice::CastImpending(id) => {
                format!("cast {} impending", self.describe_ids(&[*id]))
            }
            Choice::CastWebSlinging(id) => {
                format!("cast {} webslung", self.describe_ids(&[*id]))
            }
            Choice::CastAlt(id) => format!("cast {} alternative", self.describe_ids(&[*id])),
            Choice::CastBestow(id) => format!("cast {} bestowed", self.describe_ids(&[*id])),
            Choice::CastMutate(id) => format!("cast {} mutated", self.describe_ids(&[*id])),
            Choice::CastOverload(id) => {
                format!("cast {} overloaded", self.describe_ids(&[*id]))
            }
            Choice::CastAwaken(id) => format!("cast {} awakened", self.describe_ids(&[*id])),
            Choice::CastDisturb(id) => format!("cast {} disturbed", self.describe_ids(&[*id])),
            Choice::CastHarmonize {
                card, tap, face, ..
            } => {
                let of = match face {
                    Some(i) => format!("face {i} of {}", self.describe_ids(&[*card])),
                    None => self.describe_ids(&[*card]),
                };
                match tap {
                    Some(c) => format!("cast {of} harmonized tapping {}", self.describe_ids(&[*c])),
                    None => format!("cast {of} harmonized"),
                }
            }
            Choice::Suspend(id) => format!("suspend {}", self.describe_ids(&[*id])),
            Choice::Foretell(id) => format!("foretell {}", self.describe_ids(&[*id])),
            Choice::Plot(id) => format!("plot {}", self.describe_ids(&[*id])),
            Choice::TurnFaceUp(id) => {
                let card = self.state().objects[*id].card;
                format!("turn {} face up", self.state().pool.get(card).name)
            }
            Choice::Target(t) => self.describe_target(*t),
            Choice::Attackers(set) => format!("attack with {}", self.describe_ids(set)),
            Choice::AddAttacker(id) => format!("add attacker {}", self.describe_ids(&[*id])),
            Choice::Blocks(set) => format!("block {}", self.describe_blocks(set)),
            Choice::AddBlock { blocker, attacker } => {
                format!(
                    "add block {}",
                    self.describe_blocks(&[(*blocker, *attacker)])
                )
            }
            Choice::Done => "done".into(),
            Choice::Color(c) => format!("{c:?}").to_lowercase(),
            Choice::Colorless => "colorless".into(),
            Choice::TapForMana { .. } | Choice::SpendMana { .. } | Choice::ActivateForMana(_) => {
                c.describe(self.state())
            }
            Choice::Subtype(s) => self.state().pool.subtype_name(*s).to_string(),
            Choice::Division(div) => format!("assign {}", self.describe_division(div)),
            Choice::Divide(parts) => format!(
                "dividing {}",
                join(&parts.iter().map(u32::to_string).collect::<Vec<_>>())
            ),
            Choice::Discard { def, .. } => {
                format!("discard {}", self.state().pool.get(*def).name)
            }
            Choice::Trigger(i) => format!(
                "trigger of \"{}\"",
                self.state()
                    .pending_triggers
                    .get(*i)
                    .map_or("?", |t| self.state().name_of_or_lki(t.ability.source))
            ),
            Choice::Replacement { def, .. } => {
                format!("apply \"{}\"", self.state().pool.get(*def).name)
            }
            Choice::Activate {
                source,
                sacrifice,
                discard,
                ..
            } => {
                let mut out = format!("activate {}", self.describe_ids(&[*source]));
                if let Some(s) = sacrifice {
                    out = format!("{out} sacrificing {}", self.describe_ids(&[*s]));
                }
                if let Some(c) = discard {
                    out = format!("{out} discarding {}", self.describe_ids(&[*c]));
                }
                out
            }
            Choice::X(n) => format!("X = {n}"),
            Choice::ScryBottom(ids) => format!("bottom {}", self.describe_ids(ids)),
            Choice::SurveilGraveyard(ids) => format!("graveyard {}", self.describe_ids(ids)),
            Choice::Order(ids) => format!("order {}", self.describe_ids(ids)),
            Choice::Sacrifice(id) => format!("sacrifice {}", self.describe_ids(&[*id])),
            Choice::AttackTarget(t) => format!("attack {}", self.describe_target(*t)),
            Choice::KeepLegend { def, age, .. } => {
                format!("keep \"{}\" #{}", self.state().pool.get(*def).name, age + 1)
            }
            Choice::Mode(i) => format!("mode {}", i + 1),
            Choice::Accept => "accept".into(),
            Choice::Decline => "decline".into(),
            Choice::CopyOf { obj, def } => {
                let st = self.state();
                let who = st
                    .obj(*obj)
                    .map_or(String::new(), |o| format!("{} ", player_name(o.controller)));
                let name = match st.obj(*obj) {
                    Some(_) => st.name_of(*obj),
                    None => st.pool.get(*def).name.as_str(),
                };
                format!("copy {who}\"{name}\"")
            }
            Choice::NoCopy => "copy nothing".into(),
        }
    }

    fn describe_options(&self, d: &Decision) -> String {
        let parts: Vec<String> = d
            .options
            .iter()
            .take(12)
            .map(|c| self.describe_choice(c))
            .collect();
        let more = d.options.len().saturating_sub(12);
        if more > 0 {
            format!("[{}; and {more} more]", parts.join("; "))
        } else {
            format!("[{}]", parts.join("; "))
        }
    }
}

trait ZoneFree {
    fn zone_mut_free(&self, z: Zone) -> &[ObjId];
}

impl ZoneFree for antikythera_core::state::PlayerState {
    fn zone_mut_free(&self, z: Zone) -> &[ObjId] {
        match z {
            Zone::Hand => &self.hand,
            Zone::Graveyard => &self.graveyard,
            Zone::Exile => &self.exile,
            Zone::Library => &self.library,
            Zone::Battlefield | Zone::Stack | Zone::Command | Zone::PhasedOut => &[],
        }
    }
}

/// The option of a combat damage division that gives `want`, and true; or,
/// asked a recipient at a time (`Flow::AssignDamage`), the one that gives
/// the next recipient what `want` does, and false.
fn next_division(d: &Decision, want: &[(Target, u32)]) -> Option<(usize, bool)> {
    let total = |div: &[(Target, u32)]| div.iter().map(|(_, n)| *n).sum::<u32>();
    let to =
        |div: &[(Target, u32)], t: Target| div.iter().find(|(x, _)| *x == t).map_or(0, |(_, n)| *n);
    if want.is_empty() {
        let none = |c: &Choice| matches!(c, Choice::Division(div) if div.is_empty());
        return d.options.iter().position(none).map(|i| (i, true));
    }
    // All of the damage: some option gives it all.
    let power = d.options.iter().filter_map(|c| match c {
        Choice::Division(div) => Some(total(div)),
        _ => None,
    });
    let power = power.max()?;
    if total(want) != power {
        return None;
    }
    d.options.iter().enumerate().find_map(|(i, c)| match c {
        Choice::Division(div) if div.iter().all(|(t, n)| to(want, *t) == *n) => {
            (!div.is_empty()).then_some((i, total(div) == power))
        }
        _ => None,
    })
}

fn index_of(d: &Decision, c: &Choice) -> Option<ChoiceId> {
    d.options.iter().position(|o| o == c).map(idx_u32)
}

/// The option giving up the object of this name as a cost.
fn cost_named(st: &GameState, d: &Decision, name: &str) -> Option<ChoiceId> {
    d.options
        .iter()
        .position(|c| match c {
            Choice::Sacrifice(id) => st.name_of(*id) == name,
            Choice::Discard { def, .. } => st.pool.get(*def).name == name,
            _ => false,
        })
        .map(idx_u32)
}

fn idx_u32(i: usize) -> ChoiceId {
    u32::try_from(i).expect("option index fits in u32")
}

fn same_set<T: PartialEq>(a: &[T], b: &[T]) -> bool {
    a.len() == b.len() && a.iter().all(|x| b.contains(x)) && b.iter().all(|x| a.contains(x))
}

fn join(items: &[String]) -> String {
    if items.is_empty() {
        "nothing".to_string()
    } else {
        items.join(", ")
    }
}

fn keyword_by_name(name: &str) -> Option<Keyword> {
    let lower = name.to_lowercase().replace('_', "");
    Keyword::ALL
        .into_iter()
        .find(|k| format!("{k:?}").to_lowercase() == lower)
}

fn card_type_by_name(lower: &str) -> Option<CardType> {
    Some(match lower {
        "artifact" => CardType::Artifact,
        "battle" => CardType::Battle,
        "creature" => CardType::Creature,
        "enchantment" => CardType::Enchantment,
        "instant" => CardType::Instant,
        "kindred" => CardType::Kindred,
        "land" => CardType::Land,
        "planeswalker" => CardType::Planeswalker,
        "sorcery" => CardType::Sorcery,
        _ => return None,
    })
}

fn supertype_by_name(lower: &str) -> Option<Supertype> {
    Some(match lower {
        "basic" => Supertype::Basic,
        "legendary" => Supertype::Legendary,
        "snow" => Supertype::Snow,
        "world" => Supertype::World,
        _ => return None,
    })
}

fn color_by_name(lower: &str) -> Option<antikythera_core::mana::Color> {
    use antikythera_core::mana::Color;
    Some(match lower {
        "white" => Color::White,
        "blue" => Color::Blue,
        "black" => Color::Black,
        "red" => Color::Red,
        "green" => Color::Green,
        _ => return None,
    })
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// A designation's value as `Assertion::Designation` names it.
fn designation(st: &GameState, key: &str, p: Option<PlayerId>) -> String {
    let d = &st.desig;
    let who = |q: Option<PlayerId>| q.map_or("none", player_name).to_string();
    let p = p.unwrap_or(PlayerId(0));
    match key {
        "monarch" => who(d.monarch),
        "initiative" => who(d.initiative),
        "daynight" => match d.day_night {
            antikythera_core::state::DayNight::Neither => "neither",
            antikythera_core::state::DayNight::Day => "day",
            antikythera_core::state::DayNight::Night => "night",
        }
        .to_string(),
        "speed" => d.speed(p).to_string(),
        "tempted" => d.tempted(p).to_string(),
        "ring_bearer" => st
            .ring_bearer(p)
            .map_or("none".to_string(), |b| st.name_of(b).to_string()),
        "blessing" => if d.blessed(p) { "yes" } else { "no" }.to_string(),
        "story" => if d.storied(p) { "yes" } else { "no" }.to_string(),
        "completed" => d.completed(p).to_string(),
        "dungeon" => d.dungeon(p).map_or("none".to_string(), |m| {
            let def = st.pool.get(st.objects[m.obj].def);
            format!("{} / {}", def.name, def.rooms[usize::from(m.room)].name)
        }),
        _ => "?".to_string(),
    }
}

#[allow(clippy::needless_pass_by_value)] // call sites pass temporaries
fn expect<T: PartialEq + std::fmt::Debug>(line: usize, what: String, have: T, want: T) -> Res<()> {
    if have == want {
        Ok(())
    } else {
        fail(line, format!("{what} is {have:?}, expected {want:?}"))
    }
}

/// Targets that may be left unchosen ("up to two"; a variable group, CR
/// 601.2c, counts as one; a target chosen at random is never scripted).
fn optional_count(specs: &[antikythera_core::card::TargetSpec]) -> usize {
    specs
        .iter()
        .filter(|s| {
            matches!(
                s,
                antikythera_core::card::TargetSpec::UpTo(_)
                    | antikythera_core::card::TargetSpec::Random(_)
                    | antikythera_core::card::TargetSpec::Many(_)
            )
        })
        .count()
}

/// Whether more targets than specs may be chosen (a variable group).
fn unbounded(specs: &[antikythera_core::card::TargetSpec]) -> bool {
    matches!(
        specs.last(),
        Some(antikythera_core::card::TargetSpec::Many(_))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;
    use antikythera_dsl::builtin_pool;

    fn run_text(text: &str) -> Report {
        let pool = Arc::new(builtin_pool());
        let scenarios = parse(text).expect("parses");
        run(&pool, &scenarios[0])
    }

    #[test]
    fn illegal_scripted_action_fails_the_scenario() {
        let r = run_text(
            r#"scenario "x" {
  battlefield A: "Forest", "Forest", "Hill Giant"
  hand A: "Grizzly Bears"
  turn 1 A: cast "Grizzly Bears"
  turn 1 A: attack "Grizzly Bears"
  run_to turn 1 postcombat_main
}"#,
        );
        let f = r.failure.expect("summoning-sick attack must fail");
        assert_eq!(f.line, 5);
        assert!(f.message.contains("not legal"), "{}", f.message);
    }

    /// `illegal cast ... mode N` judges mode N, not the first one offered:
    /// a target legal for it was legal, and a mode the card doesn't have
    /// is an authoring error, not a refusal.
    #[test]
    fn illegal_cast_judges_the_scripted_mode() {
        let run = |cast: &str| {
            run_text(&format!(
                r#"scenario "x" {{
  battlefield A: 2 "Mountain"
  battlefield B: "Grizzly Bears", "Rod of Ruin"
  hand A: "Abrade"
  illegal turn 1 A: cast "Abrade" {cast}
  run_to turn 1 end
}}"#
            ))
            .failure
            .map(|f| f.message)
        };
        assert_eq!(run(r#"mode 2 targeting "Grizzly Bears""#), None);
        assert_eq!(run(r#"mode 1 targeting "Rod of Ruin""#), None);
        let m = run(r#"mode 2 targeting "Rod of Ruin""#).expect("legal");
        assert!(m.contains("was legal"), "{m}");
        let m = run(r#"mode 3 targeting "Grizzly Bears""#).expect("no such mode");
        assert!(m.contains("has 2 modes"), "{m}");
        let m = run(r#"mode 2 targeting "Grizzly Bears", "Rod of Ruin""#).expect("too many");
        assert!(m.contains("takes 1 target"), "{m}");
        // Not castable at all: still not a mode the card has.
        let r = run_text(
            r#"scenario "x" {
  hand A: "Abrade"
  illegal turn 1 A: cast "Abrade" mode 9
  run_to turn 1 end
}"#,
        );
        let m = r.failure.expect("no such mode").message;
        assert!(m.contains("has 2 modes"), "{m}");
    }

    /// The combinations of modes a spell offers stop where its text says:
    /// a pawprint spell's at five pawprints (CR 700.2i), so {P}{P}{P} twice
    /// is not after {P}{P}{P} alone (only no modes at all is), and "choose
    /// one. If ..., you may choose two instead" at pairs. A scenario can't
    /// say so, as naming a mode that isn't there is an authoring error.
    #[test]
    fn combined_modes_stop_at_the_most_allowed() {
        for (card, modes) in [("Season of the Burrow", 16), ("Flame of Anor", 6)] {
            let r = run_text(&format!(
                r#"scenario "x" {{
  hand A: "{card}"
  illegal turn 1 A: cast "{card}" mode {}
  run_to turn 1 end
}}"#,
                modes + 1
            ));
            let m = r.failure.expect("no such mode").message;
            assert!(m.contains(&format!("has {modes} modes")), "{m}");
        }
    }

    /// An optional target the engine passes over, nothing being legal for
    /// it, can't be one a line names: Cease's two cards are from a single
    /// graveyard.
    #[test]
    fn a_named_target_never_offered_is_refused() {
        let run = |line: &str| {
            run_text(&format!(
                r#"scenario "x" {{
  battlefield A: 2 "Swamp"
  graveyard A: "Grizzly Bears"
  graveyard B: "Hill Giant"
  hand A: "Cease // Desist"
  {line}
  run_to turn 1 end
}}"#
            ))
            .failure
            .map(|f| f.message)
        };
        let two = r#"turn 1 A: cast "Cease" targeting "Grizzly Bears", "Hill Giant", player A"#;
        assert_eq!(run(&format!("illegal {two}")), None);
        let m = run(two).expect("two graveyards");
        assert!(m.contains("never offered"), "{m}");
        let one = r#"turn 1 A: cast "Cease" targeting "Grizzly Bears", none, player A"#;
        assert_eq!(run(one), None);
        let m = run(&format!("illegal {one}")).expect("legal");
        assert!(m.contains("was legal"), "{m}");
    }

    /// A cost named on an `illegal cast` line: refused only if the game
    /// asks for it and doesn't offer that object; a cost the spell doesn't
    /// have is an authoring error.
    #[test]
    fn illegal_cast_checks_the_named_cost() {
        let run = |cast: &str| {
            run_text(&format!(
                r#"scenario "x" {{
  battlefield A: "Plains", "Mountain", "Forest", "Grizzly Bears"
  hand A: "Shock", "Reaping the Rewards"
  illegal turn 1 A: cast {cast}
  run_to turn 1 end
}}"#
            ))
            .failure
            .map(|f| f.message)
        };
        let m = run(r#""Reaping the Rewards" kicked sacrificing "Forest""#).expect("legal");
        assert!(m.contains("was legal"), "{m}");
        assert_eq!(
            run(r#""Reaping the Rewards" kicked sacrificing "Grizzly Bears""#),
            None
        );
        let m = run(r#""Shock" sacrificing "Grizzly Bears" targeting player B"#).expect("no cost");
        assert!(m.contains("never asked"), "{m}");
    }

    /// `cannot_activate "X" ability N`: one past the last ability, it has no
    /// other; further past tests nothing.
    #[test]
    fn a_check_of_an_ability_it_lacks_fails() {
        let run = |check: &str| {
            run_text(&format!(
                r#"scenario "x" {{
  battlefield A: "Prodigal Sorcerer" tapped
  start turn 1 A precombat_main
  turn 1 A: check {check}
  run_to turn 1 end
}}"#
            ))
            .failure
            .map(|f| f.message)
        };
        assert_eq!(
            run(r#"cannot_activate "Prodigal Sorcerer" ability 1"#),
            None
        );
        assert_eq!(
            run(r#"cannot_activate "Prodigal Sorcerer" ability 2"#),
            None
        );
        let m = run(r#"cannot_activate "Prodigal Sorcerer" ability 3"#).expect("no ability 3");
        assert!(m.contains("no activated ability 3"), "{m}");
    }

    /// `paying_life N` that nothing asked about: fine where life was the
    /// only way to pay, a failure where the mana paid it all.
    #[test]
    fn paying_life_never_asked_for_fails() {
        let run = |setup: &str| {
            run_text(&format!(
                r#"scenario "x" {{
  {setup}
  hand A: "Gut Shot"
  turn 1 A: cast "Gut Shot" paying_life 1 targeting player B
  run_to turn 1 end
}}"#
            ))
            .failure
            .map(|f| f.message)
        };
        assert_eq!(run(r#"battlefield A: "Mountain""#), None);
        assert_eq!(run("life A 20"), None);
        // 1 life: only {R} can pay (CR 119.4), and nothing is asked.
        let m = run("life A 1\n  battlefield A: \"Mountain\"").expect("ignored");
        assert!(m.contains("never asked"), "{m}");
    }

    /// `illegal cast ... kicked` passes when the spell can be cast but its
    /// kicker can't be paid, with or without targets.
    #[test]
    fn illegal_cast_kicked_checks_the_kicker() {
        let run = |lands: u32, cast: &str| {
            run_text(&format!(
                r#"scenario "x" {{
  battlefield A: {lands} "Forest", {lands} "Mountain", "Grizzly Bears"
  hand A: "Kavu Titan", "Burst Lightning", "Shock"
  start turn 1 A precombat_main
  illegal turn 1 A: cast {cast}
  run_to turn 1 end
}}"#
            ))
            .failure
            .map(|f| f.message)
        };
        for cast in [
            r#""Kavu Titan" kicked"#,
            r#""Burst Lightning" kicked targeting player B"#,
        ] {
            assert_eq!(run(2, cast), None, "{cast}");
            let m = run(4, cast).expect("the kicker can be paid");
            assert!(m.contains("was legal"), "{m}");
        }
        let m = run(4, r#""Shock" kicked targeting player B"#).expect("no kicker");
        assert!(m.contains("no optional cost"), "{m}");
    }

    #[test]
    fn wrong_assertion_fails_with_its_line() {
        let r = run_text(
            r#"scenario "x" {
  battlefield A: "Grizzly Bears"
  turn 1 A: attack "Grizzly Bears"
  run_to turn 1 postcombat_main
  assert life B 20
}"#,
        );
        let f = r.failure.expect("wrong life must fail");
        assert_eq!(f.line, 5);
        assert!(f.message.contains("18"), "{}", f.message);
    }

    /// A `decline` naming no decision's card answers none: the assertion it
    /// spoils says so, and without one the line itself fails.
    #[test]
    fn an_answer_that_matches_no_decision_is_reported() {
        let run = |name: &str, assert: &str| {
            run_text(&format!(
                r#"scenario "x" {{
  battlefield A: "Twining Twins"
  battlefield B: 2 "Island"
  hand B: "Unsummon"
  turn 2 B: cast "Unsummon" targeting "Twining Twins"
  turn 2 B: decline "{name}"
  run_to turn 2 end
  {assert}
}}"#
            ))
            .failure
        };
        let stays = r#"assert battlefield A contains "Twining Twins""#;
        assert_eq!(run("Twining Twins", stays), None);
        assert_eq!(run("Unsummon", stays), None);
        let f = run("Hill Giant", stays).expect("the ward was paid");
        assert_eq!(f.line, 8);
        assert!(
            f.message.contains("not used so far: decline (line 6)"),
            "{}",
            f.message
        );
        let f = run("Hill Giant", "").expect("an unused line");
        assert_eq!(f.line, 6);
    }

    /// `illegal ... unmorph` is judged where it stands: after the cast and
    /// the `wait` above it, not at the first priority of the turn.
    #[test]
    fn illegal_unmorph_is_judged_in_order() {
        let run = |lands: u32, lines: &str| {
            run_text(&format!(
                r#"scenario "x" {{
  battlefield A: {lands} "Mountain"
  battlefield B: "Mountain"
  hand A: "Battering Craghorn"
  hand B: "Shock"
  {lines}
  run_to turn 1 end
}}"#
            ))
            .failure
            .map(|f| f.message)
        };
        let after = r#"turn 1 A: cast "Battering Craghorn" face_down
  turn 1 A: wait
  illegal turn 1 A: unmorph "Battering Craghorn""#;
        // {3} to cast it, {1}{R}{R} to turn it up.
        assert_eq!(run(5, after), None);
        let m = run(6, after).expect("it can be turned up");
        assert!(m.contains("was legal"), "{m}");
        // Above the cast, there is nothing to turn up yet.
        let before = r#"illegal turn 1 A: unmorph "Battering Craghorn"
  turn 1 A: cast "Battering Craghorn" face_down"#;
        assert_eq!(run(6, before), None);
        // B's line above it, too: A passes priority until it is made.
        let theirs = r#"turn 1 A: cast "Battering Craghorn" face_down
  turn 1 A: wait
  turn 1 B: wait
  turn 1 B: cast "Shock" targeting player A
  illegal turn 1 precombat_main A: unmorph "Battering Craghorn""#;
        let m = run(6, theirs);
        assert!(
            m.as_ref().is_some_and(|m| m.contains("was legal")),
            "in response to the Shock: {m:?}"
        );
    }

    #[test]
    fn unreached_action_fails() {
        let r = run_text(
            r#"scenario "x" {
  battlefield A: "Grizzly Bears"
  turn 3 A: attack "Grizzly Bears"
  run_to turn 2 upkeep
}"#,
        );
        let f = r.failure.expect("unreached action must fail");
        assert_eq!(f.line, 3);
        assert!(f.message.contains("never reached"), "{}", f.message);
    }

    #[test]
    fn action_at_a_passed_point_fails() {
        let r = run_text(
            r#"scenario "x" {
  hand A: "Forest"
  turn 1 untap A: play "Forest"
  run_to turn 2 upkeep
}"#,
        );
        let f = r.failure.expect("nobody has priority in the untap step");
        assert_eq!(f.line, 3);
        assert!(f.message.contains("never offered"), "{}", f.message);
    }

    #[test]
    fn unknown_card_and_bad_target_are_reported() {
        let r = run_text("scenario \"x\" {\n  battlefield A: \"No Such Card\"\n}");
        assert_eq!(r.failure.expect("unknown card").line, 2);
        let r = run_text(
            r#"scenario "x" {
  battlefield A: "Mountain"
  hand A: "Lightning Bolt"
  turn 1 A: cast "Lightning Bolt" targeting "Hill Giant"
  run_to turn 1 begin_combat
}"#,
        );
        let f = r.failure.expect("missing target");
        assert_eq!(f.line, 4);
        assert!(f.message.contains("no \"Hill Giant\""), "{}", f.message);
    }

    #[test]
    fn queued_targets_and_answers_are_taken_in_order() {
        let r = run_text(
            r#"scenario "queue" {
  battlefield A: 2 "Mountain"
  hand A: 2 "Shock"
  battlefield B: "Grizzly Bears"
  turn 1 A: cast "Shock" targeting auto
  turn 1 A: wait
  turn 1 A: cast "Shock" targeting auto
  target A: "Grizzly Bears"
  target A: player B
  run_to turn 1 end
  assert graveyard B contains "Grizzly Bears"
  assert life B 18
}"#,
        );
        assert!(r.failure.is_none(), "{:?}", r.failure);
    }

    #[test]
    fn an_unused_queue_entry_fails() {
        let r = run_text(
            r#"scenario "left over" {
  answer A: yes
  target B: player A
  run_to turn 1 end
}"#,
        );
        let f = r.failure.expect("must fail");
        assert_eq!(f.line, 2);
        assert!(f.message.contains("never used"), "{}", f.message);
    }

    #[test]
    fn skip_is_reported() {
        let r = run_text("scenario \"x\" {\n  skip \"not yet\"\n}");
        assert_eq!(r.skipped.as_deref(), Some("not yet"));
        assert!(!r.passed());
    }
}
