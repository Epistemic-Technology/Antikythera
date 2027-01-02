//! Loops within a turn (CR 732, 104.4b; docs/decisions/loops.md).
//!
//! The `Engine` notes the decisions of a turn once something in it hints at
//! a loop: the same ability activated twice, the same card cast three
//! times, or `ARM_RESOLUTIONS` spells and abilities resolved. Until then a
//! step pays a few comparisons (`Engine::may_loop`).
//!
//! - When the same choices have been made twice in a row, with nothing the
//!   player making them used up and nothing left to chance, that player
//!   names how many more times to repeat them (`DecisionKind::LoopCount`),
//!   an opponent who had priority along the way accepts or names a place to
//!   stop, and the engine takes the choices (CR 732.2).
//! - When the same position comes back again and again with no player having
//!   chosen anything, the game is a draw (CR 104.4b, 732.4).
//!
//! Only a player with priority may propose a shortcut (CR 732.2a), and what
//! is repeated is whole actions: a cycle begins and ends at a decision with
//! priority. What is chosen in the middle of an action (the cards exiled for
//! one escape cost, the mana of one payment) is repeated along with the
//! action, but is never a cycle of its own.
//!
//! The loop's questions are asked between two decisions of the game: the
//! next one is set aside (`Offer::held`) and put back afterwards.

use std::hash::{Hash, Hasher};
use std::mem::Discriminant;

use smallvec::SmallVec;

use super::Engine;
use crate::card::{CardRef, CounterKind};
use crate::decision::{Choice, ChoiceId, Decision, DecisionKind, StepResult};
use crate::event::Event;
use crate::ids::{IdHasher, ObjId, PlayerId};
use crate::state::{GameState, MAX_RESOLUTIONS_PER_TURN, Target};
use crate::turn::Step;

/// The most times a player may have one loop repeated in a turn.
pub const MAX_REPETITIONS: u32 = 1000;

/// Resolutions in a turn after which its decisions are noted.
const ARM_RESOLUTIONS: u32 = 12;
/// Activations of one ability, and casts of one card, likewise.
const ARM_ACTIVATIONS: u8 = 2;
const ARM_CASTS: u8 = 3;
/// Different actions counted at once; the oldest makes way.
const COUNTED: usize = 6;
/// The longest cycle looked for, in decisions.
const MAX_CYCLE: usize = 64;
/// Decisions kept: two of the longest cycles, and some.
const MAX_STEPS: usize = 256;
/// How often a position must come up, with nothing chosen between, for the
/// game to be a draw. More than once in case something counts to three or
/// four ("the third time this ability has resolved this turn").
const DRAW_REPEATS: usize = 5;
/// How often an opponent may stop one loop in a turn. A bound, so that a
/// player with an endless supply of responses can't hold up the game.
const MAX_STOPS: u32 = 10;

/// What the engine remembers of a turn to notice a loop.
#[derive(Clone, Default)]
pub(super) struct LoopWatch {
    turn: u32,
    next: u8,
    /// How often each action was taken this turn, by `action_key`.
    counted: [(u32, u8); COUNTED],
    /// Made once a loop is suspected.
    log: Option<Box<LoopLog>>,
}

#[derive(Clone)]
struct LoopLog {
    turn: u32,
    steps: Vec<Noted>,
    /// The positions seen since a player last chose anything.
    quiet: Vec<u64>,
    /// The loops asked about this turn.
    known: Vec<Known>,
    /// The loop being asked about.
    offer: Option<Box<Offer>>,
    /// The current decision is that of the player who stopped a loop: they
    /// must do something other than pass (CR 732.2c).
    no_pass: bool,
}

#[derive(Clone)]
struct Known {
    signature: u64,
    /// Repetitions carried out, or `MAX_REPETITIONS` once declined.
    repeated: u32,
    stops: u32,
}

/// One decision as it was taken.
#[derive(Clone)]
struct Noted {
    player: PlayerId,
    kind: Discriminant<DecisionKind>,
    priority: bool,
    /// About cards nobody knew (a scry): never part of a shortcut.
    unknown: bool,
    /// There was something to choose, and it wasn't to pass.
    chosen: bool,
    choice: Choice,
    /// The choice with each object as what it is, not which it is.
    shape: u64,
    /// Among the options of that shape, how many come before and after it.
    before: u32,
    after: u32,
    text: String,
    /// The position before a decision with priority, where alone a cycle
    /// may begin.
    position: Option<Box<Position>>,
    /// What was on top of the stack.
    top: Option<CardRef>,
}

/// How to find a repetition's choice among the options.
#[derive(Clone)]
enum Pick {
    Same(Choice),
    /// The option of this shape with so many of them before it.
    FromFirst(u64, u32),
    /// The same, with so many after it (the newest token).
    FromLast(u64, u32),
}

#[derive(Clone)]
struct Repeated {
    player: PlayerId,
    kind: Discriminant<DecisionKind>,
    pick: Pick,
}

#[derive(Clone)]
struct Offer {
    signature: u64,
    driver: PlayerId,
    cycle: Vec<Repeated>,
    /// Where in the cycle an opponent had priority, with what was on top
    /// of the stack.
    places: Vec<(usize, PlayerId, Option<CardRef>)>,
    /// The loop in words.
    text: String,
    count: u32,
    /// The game's next decision, and whose it is if another makes it.
    held: StepResult,
    controlled: Option<PlayerId>,
}

/// What a loop may not use up, and what tells whether it is predictable.
#[derive(Clone)]
struct Position {
    step: Step,
    active: PlayerId,
    stack: u64,
    rng: u128,
    drawn: usize,
    sides: SmallVec<[Side; 2]>,
}

#[derive(Clone)]
struct Side {
    life: i32,
    energy: u32,
    poison: u32,
    mana: [u32; 6],
    /// Sorted.
    hand: Vec<u32>,
    graveyard: Vec<u32>,
    exiled: usize,
    library: Vec<ObjId>,
    /// By definition: how many, how many untapped, and the counters worth
    /// having and not.
    permanents: Vec<(u32, [u32; 4])>,
}

impl Position {
    fn of(s: &GameState) -> Position {
        Position {
            step: s.step,
            active: s.active_player,
            stack: stack_hash(s),
            rng: s.rng.get_word_pos(),
            drawn: s.drawn_this_turn.len(),
            sides: (0..s.players.len()).map(|i| Side::of(s, i)).collect(),
        }
    }

    /// Whether the way from here to `later` depended on nothing unknown: no
    /// shuffle, coin, die or draw. Cards milled are allowed, since what they
    /// are changes nothing in a cycle that is the same each time.
    fn predictable(&self, later: &Position) -> bool {
        self.rng == later.rng
            && self.drawn == later.drawn
            && self.sides.iter().zip(&later.sides).all(|(a, b)| {
                a.library.starts_with(&b.library)
                    && a.library.len() - b.library.len()
                        <= (b.graveyard.len() + b.exiled)
                            .saturating_sub(a.graveyard.len() + a.exiled)
            })
    }

    /// Whether `later` is this place in the turn again with nothing of
    /// `driver`'s used up.
    fn sustained(&self, later: &Position, driver: PlayerId) -> bool {
        let (Some(a), Some(b)) = (
            self.sides.get(driver.index()),
            later.sides.get(driver.index()),
        ) else {
            return false;
        };
        self.step == later.step
            && self.active == later.active
            && self.stack == later.stack
            && b.life >= a.life
            && b.energy >= a.energy
            && b.poison <= a.poison
            && a.mana.iter().zip(&b.mana).all(|(x, y)| y >= x)
            && contains(&b.hand, &a.hand)
            && contains(&b.graveyard, &a.graveyard)
            && a.permanents.iter().all(|(def, x)| {
                b.permanents
                    .binary_search_by_key(def, |(d, _)| *d)
                    .is_ok_and(|i| {
                        let y = b.permanents[i].1;
                        y[0] >= x[0] && y[1] >= x[1] && y[2] >= x[2] && y[3] <= x[3]
                    })
            })
    }
}

impl Side {
    fn of(s: &GameState, i: usize) -> Side {
        let p = &s.players[i];
        let defs = |ids: &[ObjId]| {
            let mut v: Vec<u32> = ids.iter().map(|id| s.objects[*id].def.0).collect();
            v.sort_unstable();
            v
        };
        let mut each: Vec<(u32, [u32; 4])> = s
            .battlefield
            .iter()
            .map(|id| &s.objects[*id])
            .filter(|o| o.controller.index() == i)
            .map(|o| {
                let (mut good, mut bad) = (0, 0);
                for (kind, n) in &o.counters {
                    *(if unwanted(*kind) { &mut bad } else { &mut good }) += n;
                }
                (o.def.0, [1, u32::from(!o.tapped), good, bad])
            })
            .collect();
        each.sort_unstable_by_key(|(d, _)| *d);
        let mut permanents: Vec<(u32, [u32; 4])> = Vec::new();
        for (def, n) in each {
            match permanents.last_mut() {
                Some((d, sum)) if *d == def => {
                    for (a, b) in sum.iter_mut().zip(n) {
                        *a += b;
                    }
                }
                _ => permanents.push((def, n)),
            }
        }
        let c = p.mana_pool.colored;
        Side {
            life: p.life,
            energy: p.energy,
            poison: p.poison,
            mana: [c[0], c[1], c[2], c[3], c[4], p.mana_pool.colorless],
            hand: defs(&p.hand),
            graveyard: defs(&p.graveyard),
            exiled: p.exile.len(),
            library: p.library.clone(),
            permanents,
        }
    }
}

/// Counters a permanent's controller doesn't want.
fn unwanted(k: CounterKind) -> bool {
    matches!(
        k,
        CounterKind::MinusOneMinusOne
            | CounterKind::MinusZeroMinusOne
            | CounterKind::MinusZeroMinusTwo
            | CounterKind::MinusOneMinusZero
            | CounterKind::MinusTwoMinusOne
            | CounterKind::MinusTwoMinusTwo
            | CounterKind::Stun
    )
}

/// Whether sorted `all` has everything in sorted `part`, as often.
fn contains(all: &[u32], part: &[u32]) -> bool {
    let mut rest = all.iter();
    part.iter().all(|x| rest.any(|y| y == x))
}

/// An object as what it is: its definition, controller, zone, and whether
/// it is tapped. Two tokens of a kind are alike.
fn hash_object(h: &mut IdHasher, s: &GameState, id: ObjId) {
    match s.objects.get(id) {
        Some(o) => (o.def, o.controller, o.zone, o.kind, o.tapped).hash(h),
        None => u32::MAX.hash(h),
    }
}

fn hash_target(h: &mut IdHasher, s: &GameState, t: Target) {
    match t {
        Target::Player(p) => p.hash(h),
        Target::Object(id) => hash_object(h, s, id),
    }
}

fn stack_hash(s: &GameState) -> u64 {
    let mut h = IdHasher::default();
    for id in &s.stack {
        hash_object(&mut h, s, *id);
        let o = &s.objects[*id];
        o.ability.map(|a| a.ability).hash(&mut h);
        for t in &o.targets {
            hash_target(&mut h, s, *t);
        }
    }
    h.finish()
}

/// `Noted::shape`.
fn shape(c: &Choice, s: &GameState) -> u64 {
    let mut hasher = IdHasher::default();
    let h = &mut hasher;
    std::mem::discriminant(c).hash(h);
    if let Some(id) = c.card() {
        hash_object(h, s, id);
    }
    match c {
        Choice::Trigger(_)
        | Choice::Replacement { .. }
        | Choice::Mode(_)
        | Choice::X(_)
        | Choice::Color(_)
        | Choice::Subtype(_)
        | Choice::Divide(_) => c.hash(h),
        Choice::Target(t) | Choice::AttackTarget(t) => hash_target(h, s, *t),
        Choice::Attackers(ids)
        | Choice::ScryBottom(ids)
        | Choice::SurveilGraveyard(ids)
        | Choice::Order(ids) => {
            for id in ids {
                hash_object(h, s, *id);
            }
        }
        Choice::Blocks(pairs) => {
            for (b, a) in pairs {
                hash_object(h, s, *b);
                hash_object(h, s, *a);
            }
        }
        Choice::AddBlock { blocker, attacker } => {
            hash_object(h, s, *blocker);
            hash_object(h, s, *attacker);
        }
        Choice::Division(parts) => {
            for (t, n) in parts {
                hash_target(h, s, *t);
                n.hash(h);
            }
        }
        Choice::Discard { card, def } => {
            hash_object(h, s, *card);
            def.hash(h);
        }
        Choice::CopyOf { obj, def } => {
            hash_object(h, s, *obj);
            def.hash(h);
        }
        Choice::KeepLegend { def, age, .. } => (def, age).hash(h),
        Choice::Activate {
            source,
            ability,
            sacrifice,
            discard,
        } => {
            hash_object(h, s, *source);
            ability.hash(h);
            for id in [sacrifice, discard].into_iter().flatten() {
                hash_object(h, s, *id);
            }
        }
        Choice::CastFace { face, .. }
        | Choice::CastFaceAlt { face, .. }
        | Choice::CastFaceFree { face, .. } => face.hash(h),
        Choice::CastHarmonize {
            tap, face, given, ..
        } => {
            (face, given).hash(h);
            if let Some(id) = tap {
                hash_object(h, s, *id);
            }
        }
        Choice::Bottom(id)
        | Choice::AddAttacker(id)
        | Choice::Sacrifice(id)
        | Choice::Suspend(id)
        | Choice::Foretell(id)
        | Choice::Plot(id)
        | Choice::TurnFaceUp(id)
        | Choice::IgnoreSearchBan(id) => hash_object(h, s, *id),
        Choice::Unlock { obj, door } => {
            hash_object(h, s, *obj);
            door.hash(h);
        }
        Choice::TapForMana { source, mana } => {
            hash_object(h, s, *source);
            mana.hash(h);
        }
        Choice::SpendMana { mana, restricted } => (mana, restricted).hash(h),
        Choice::ActivateForMana(a) => {
            hash_object(h, s, a.source);
            (a.ability, a.made).hash(h);
        }
        _ => {}
    }
    hasher.finish()
}

/// Everything that could make one time round a loop differ from the last:
/// equal hashes mean the same position. What only ever grows (events of
/// the turn, timestamps) is left out.
fn exact(s: &GameState, d: &Decision) -> u64 {
    let mut h = IdHasher::default();
    (d.player, std::mem::discriminant(&d.kind)).hash(&mut h);
    (s.step, s.active_player, s.priority, s.consecutive_passes).hash(&mut h);
    s.rng.get_word_pos().hash(&mut h);
    stack_hash(s).hash(&mut h);
    // What a turn has a limited supply of.
    for n in [
        s.effects.len(),
        s.replacements.len(),
        s.pending_triggers.len(),
        s.delayed_triggers.len(),
        s.limited_this_turn.len(),
        s.done_this_turn.len(),
        s.limited_granted_this_turn.len(),
        s.designated.len(),
        s.extra_phases.len(),
        s.extra_steps.len(),
        usize::from(s.combats_this_turn),
        s.phased_out.len(),
    ] {
        n.hash(&mut h);
    }
    s.desig.hash(&mut h);
    let mut board = 0u64;
    for id in &s.battlefield {
        let obj = &s.objects[*id];
        let mut one = IdHasher::default();
        hash_object(&mut one, s, *id);
        (obj.damage, obj.marks, obj.chosen).hash(&mut one);
        let mut counters = 0u64;
        for c in &obj.counters {
            let mut inner = IdHasher::default();
            c.hash(&mut inner);
            counters = counters.wrapping_add(inner.finish());
        }
        counters.hash(&mut one);
        if let Some(to) = obj.attached_to {
            hash_object(&mut one, s, to);
        }
        board = board.wrapping_add(one.finish());
    }
    board.hash(&mut h);
    for p in &s.players {
        (p.life, p.poison, p.energy, p.rad).hash(&mut h);
        (p.mana_pool.colored, p.mana_pool.colorless).hash(&mut h);
        p.library.hash(&mut h);
        for zone in [&p.hand, &p.graveyard, &p.exile] {
            zone.len().hash(&mut h);
            let mut cards = 0u64;
            for id in zone {
                let mut one = IdHasher::default();
                hash_object(&mut one, s, *id);
                cards = cards.wrapping_add(one.finish());
            }
            cards.hash(&mut h);
        }
    }
    h.finish()
}

impl Noted {
    fn of(s: &GameState, d: &Decision, choice: usize) -> Noted {
        let c = &d.options[choice];
        let chosen = d.options.len() > 1 && *c != Choice::Pass;
        let priority = d.kind == DecisionKind::PriorityAction;
        let me = shape(c, s);
        let (mut before, mut after) = (0, 0);
        if chosen {
            for (i, o) in d.options.iter().enumerate() {
                if i != choice && shape(o, s) == me {
                    *(if i < choice { &mut before } else { &mut after }) += 1;
                }
            }
        }
        Noted {
            player: d.player,
            kind: std::mem::discriminant(&d.kind),
            priority,
            unknown: matches!(
                d.kind,
                DecisionKind::Scry { .. } | DecisionKind::Surveil { .. }
            ),
            chosen,
            choice: c.clone(),
            shape: me,
            before,
            after,
            text: if chosen {
                d.describe_option(choice, s)
            } else {
                String::new()
            },
            position: priority.then(|| Box::new(Position::of(s))),
            top: s.stack.last().map(|id| s.objects[*id].def),
        }
    }

    /// How to make this choice again, if `self` is `earlier` a cycle later.
    fn again(&self, earlier: &Noted) -> Option<Pick> {
        if self.player != earlier.player
            || self.kind != earlier.kind
            || self.chosen != earlier.chosen
        {
            return None;
        }
        if self.choice == earlier.choice {
            Some(Pick::Same(self.choice.clone()))
        } else if self.shape != earlier.shape {
            None
        } else if self.before == earlier.before {
            Some(Pick::FromFirst(self.shape, self.before))
        } else if self.after == earlier.after {
            Some(Pick::FromLast(self.shape, self.after))
        } else {
            None
        }
    }
}

impl Repeated {
    /// This choice among the options of `d`; `None` if `d` isn't the
    /// question it answered or no longer offers it.
    fn find(&self, d: &Decision, s: &GameState) -> Option<ChoiceId> {
        if d.player != self.player || std::mem::discriminant(&d.kind) != self.kind {
            return None;
        }
        let of = |want: u64| {
            d.options
                .iter()
                .enumerate()
                .filter(move |(_, c)| shape(c, s) == want)
                .map(|(i, _)| i)
        };
        let i = match &self.pick {
            Pick::Same(c) => d.options.iter().position(|o| o == c)?,
            Pick::FromFirst(want, n) => of(*want).nth(*n as usize)?,
            Pick::FromLast(want, n) => {
                let all: Vec<usize> = of(*want).collect();
                all[all.len().checked_sub(*n as usize + 1)?]
            }
        };
        ChoiceId::try_from(i).ok()
    }
}

impl LoopWatch {
    /// Counts an action of the turn; true once it has been taken often
    /// enough to suspect a loop.
    fn count(&mut self, s: &GameState, c: &Choice) -> bool {
        if self.turn != s.turn_number {
            self.turn = s.turn_number;
            self.counted = [(0, 0); COUNTED];
        }
        let (key, enough) = match c {
            // A land tapped for mana by hand isn't one.
            Choice::Activate {
                source, ability, ..
            } if !s.def_of(*source).is_some_and(crate::card::CardDef::is_land) => {
                (ability.0 << 1 | 1, ARM_ACTIVATIONS)
            }
            Choice::Activate { .. } | Choice::PlayLand(_) => return false,
            _ => match c.card().and_then(|id| s.objects.get(id)) {
                Some(o) => ((o.def.0 + 1) << 1, ARM_CASTS),
                None => return false,
            },
        };
        if let Some((_, n)) = self.counted.iter_mut().find(|(k, _)| *k == key) {
            *n = n.saturating_add(1);
            return *n >= enough;
        }
        self.counted[usize::from(self.next) % COUNTED] = (key, 1);
        self.next = self.next.wrapping_add(1);
        false
    }
}

impl LoopLog {
    fn known(&mut self, signature: u64) -> &mut Known {
        let i = self
            .known
            .iter()
            .position(|k| k.signature == signature)
            .unwrap_or_else(|| {
                self.known.push(Known {
                    signature,
                    repeated: 0,
                    stops: 0,
                });
                self.known.len() - 1
            });
        &mut self.known[i]
    }
}

impl Engine {
    /// Whether the current decision is about a loop, not one of the game's.
    pub fn loop_question(&self) -> bool {
        self.loops.log.as_ref().is_some_and(|l| l.offer.is_some())
    }

    /// The cheap test every step makes: whether `option` could be part of a
    /// loop worth noting.
    #[inline(always)]
    #[allow(clippy::inline_always)] // every step
    pub(super) fn may_loop(&self, kind: DecisionKind, option: &Choice) -> bool {
        self.loops.log.is_some()
            || self.state.resolutions_this_turn >= ARM_RESOLUTIONS
            // (`matches!`: the derived comparisons aren't inlined.)
            || (matches!(kind, DecisionKind::PriorityAction) && !matches!(option, Choice::Pass))
    }

    /// Before a step that `may_loop`: counts the action, and notes the
    /// decision once a loop is suspected.
    #[inline(never)]
    pub(super) fn note_for_loops(&mut self, choice: usize) {
        let StepResult::Decision(d) = &self.current else {
            return;
        };
        let turn = self.state.turn_number;
        if self.loops.log.as_ref().is_some_and(|l| l.turn != turn) {
            self.loops.log = None;
        }
        if self.loops.log.is_none() {
            let counted = d.kind == DecisionKind::PriorityAction
                && self.loops.count(&self.state, &d.options[choice]);
            if !counted && self.state.resolutions_this_turn < ARM_RESOLUTIONS {
                return;
            }
        }
        let noted = Noted::of(&self.state, d, choice);
        let log = self.loops.log.get_or_insert_with(|| {
            Box::new(LoopLog {
                turn,
                steps: Vec::new(),
                quiet: Vec::new(),
                known: Vec::new(),
                offer: None,
                no_pass: false,
            })
        });
        log.no_pass = false;
        if noted.chosen {
            log.quiet.clear();
        }
        if log.steps.len() >= MAX_STEPS {
            log.steps.drain(..MAX_STEPS - 2 * MAX_CYCLE);
        }
        log.steps.push(noted);
    }

    /// After a step, while decisions are being noted: a loop just closed is
    /// a draw or asked about. Only at a decision with priority: in the
    /// middle of an action nobody may propose a shortcut (CR 732.2a), and
    /// the position shown is that before the action, or stands still while
    /// one cost is chosen for.
    #[inline(never)]
    pub(super) fn look_for_loop(&mut self) {
        let StepResult::Decision(d) = &self.current else {
            return;
        };
        let Some(log) = self.loops.log.as_deref_mut() else {
            return;
        };
        if log.turn != self.state.turn_number {
            self.loops.log = None;
            return;
        }
        if d.kind != DecisionKind::PriorityAction {
            return;
        }
        // CR 104.4b, 732.4.
        if self.state.resolutions_this_turn >= ARM_RESOLUTIONS
            && log.steps.last().is_some_and(|s| !s.chosen)
        {
            let now = exact(&self.state, d);
            log.quiet.push(now);
            if log.quiet.iter().filter(|h| **h == now).count() >= DRAW_REPEATS {
                self.state.resolutions_this_turn = MAX_RESOLUTIONS_PER_TURN;
                if let Some(r) = self.state.check_game_over() {
                    self.controlled = None;
                    self.current = StepResult::Over(r);
                }
                return;
            }
        }
        let Some((signature, cycle, from)) = Self::closed_cycle(&self.state, d, &log.steps) else {
            return;
        };
        let left = MAX_REPETITIONS.saturating_sub(log.known(signature).repeated);
        if left == 0 {
            return;
        }
        let driver = d.player;
        let taken = &log.steps[from..];
        let places = taken
            .iter()
            .enumerate()
            .filter(|(_, s)| s.priority && s.player != driver)
            .map(|(i, s)| (i, s.player, s.top))
            .collect();
        let text = taken
            .iter()
            .filter(|s| s.chosen)
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join("; ");
        let question = Decision {
            player: driver,
            kind: DecisionKind::LoopCount,
            options: std::iter::once(Choice::Decline)
                .chain((1..=left).map(Choice::X))
                .collect(),
            labels: vec![format!("don't repeat the loop ({text})")],
        };
        let held = std::mem::replace(&mut self.current, StepResult::Decision(question));
        log.offer = Some(Box::new(Offer {
            signature,
            driver,
            cycle,
            places,
            text,
            count: 0,
            held,
            controlled: self.controlled.take(),
        }));
    }

    /// The shortest cycle that the last decisions went round twice and that
    /// `d`, a decision with priority, would begin again, if it is a loop its
    /// player can be asked about: its signature (the same wherever in the
    /// cycle it is noticed), its choices, and where its last time round
    /// begins in `steps`.
    fn closed_cycle(
        s: &GameState,
        d: &Decision,
        steps: &[Noted],
    ) -> Option<(u64, Vec<Repeated>, usize)> {
        let total = steps.len();
        let mut now = None;
        // A cycle has something in it that its player chose.
        let last = steps
            .iter()
            .rev()
            .position(|x| x.chosen && x.player == d.player)?;
        for len in last + 1..=(total / 2).min(MAX_CYCLE) {
            let (one, two) = (&steps[total - 2 * len..total - len], &steps[total - len..]);
            if !two[0].priority || two[0].player != d.player {
                continue;
            }
            // It begins with an action, or with the pass that lets a
            // trigger resolve if triggers alone keep it going.
            if !two[0].chosen && two.iter().any(|x| x.chosen && x.priority) {
                continue;
            }
            let Some(cycle) = two
                .iter()
                .zip(one)
                .map(|(y, x)| {
                    y.again(x).map(|pick| Repeated {
                        player: y.player,
                        kind: y.kind,
                        pick,
                    })
                })
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            // An opponent who acts in it isn't having it done to them, and
            // a look at unknown cards isn't predictable.
            if two
                .iter()
                .any(|x| x.unknown || (x.chosen && x.priority && x.player != d.player))
            {
                continue;
            }
            let (Some(pos_a), Some(pos_b)) = (&one[0].position, &two[0].position) else {
                continue;
            };
            let now = now.get_or_insert_with(|| Position::of(s));
            if pos_a.sustained(pos_b, d.player)
                && pos_b.sustained(now, d.player)
                && pos_a.predictable(pos_b)
                && pos_b.predictable(now)
                && cycle[0].find(d, s).is_some()
            {
                let signature = two.iter().fold(len as u64, |sum, x| {
                    let mut h = IdHasher::default();
                    (x.player, x.shape).hash(&mut h);
                    sum.wrapping_add(h.finish())
                });
                return Some((signature, cycle, total - len));
            }
        }
        None
    }

    /// Answers a question about a loop.
    #[cold]
    pub(super) fn answer_loop(&mut self, choice: usize) {
        let StepResult::Decision(d) = &self.current else {
            return;
        };
        let (kind, option) = (d.kind, d.options[choice].clone());
        let Some(log) = self.loops.log.as_deref_mut() else {
            return;
        };
        let Some(mut offer) = log.offer.take() else {
            return;
        };
        let known = log.known(offer.signature);
        match (kind, option) {
            (DecisionKind::LoopCount, Choice::X(n)) => {
                offer.count = n;
                match offer.places.first() {
                    // CR 732.2b.
                    Some((_, opponent, _)) if known.stops < MAX_STOPS => {
                        let question = Decision {
                            player: *opponent,
                            kind: DecisionKind::LoopResponse { count: n },
                            options: std::iter::once(Choice::Accept)
                                .chain((0..n).map(Choice::X))
                                .collect(),
                            labels: vec![format!(
                                "accept: the loop is repeated {n} time{} ({})",
                                if n == 1 { "" } else { "s" },
                                offer.text
                            )],
                        };
                        self.current = StepResult::Decision(question);
                        log.offer = Some(offer);
                    }
                    _ => self.repeat_loop(*offer, None),
                }
            }
            (DecisionKind::LoopResponse { .. }, Choice::X(n)) => {
                known.stops += 1;
                offer.count = n;
                if let [(place, ..)] = offer.places[..] {
                    self.repeat_loop(*offer, Some(place));
                    return;
                }
                let question = Decision {
                    player: offer.places[0].1,
                    kind: DecisionKind::LoopPlace { after: n },
                    options: (0..offer.places.len()).map(Choice::Mode).collect(),
                    labels: offer
                        .places
                        .iter()
                        .map(|(_, _, top)| match top {
                            Some(def) => {
                                format!("with {} on the stack", self.state.pool.get(*def).name)
                            }
                            None => "with the stack empty".to_string(),
                        })
                        .collect(),
                };
                self.current = StepResult::Decision(question);
                log.offer = Some(offer);
            }
            (DecisionKind::LoopPlace { .. }, Choice::Mode(i)) => {
                let place = offer.places.get(i).map(|(p, ..)| *p);
                self.repeat_loop(*offer, place);
            }
            (DecisionKind::LoopResponse { .. }, _) => self.repeat_loop(*offer, None),
            // Not asked about this loop again this turn.
            _ => {
                known.repeated = MAX_REPETITIONS;
                self.current = offer.held;
                self.controlled = offer.controlled;
            }
        }
    }

    /// CR 732.2c: takes the choices of the loop `offer.count` times, then
    /// up to `stop` in the cycle if an opponent named a place. Ends early,
    /// with whatever decision comes up, when a choice can't be repeated.
    fn repeat_loop(&mut self, offer: Offer, stop: Option<usize>) {
        self.current = offer.held;
        self.controlled = offer.controlled;
        self.state.emit(Event::LoopRepeated {
            player: offer.driver,
            times: offer.count,
        });
        // The repetitions are the player's to have: they don't count
        // towards the resolutions that make a turn a draw.
        let resolutions = self.state.resolutions_this_turn;
        let mut done = 0;
        while done < offer.count && self.take_all(&offer.cycle) {
            self.state.resolutions_this_turn = resolutions;
            done += 1;
        }
        let stopped = done == offer.count && stop.is_some_and(|p| self.take_all(&offer.cycle[..p]));
        let Some(log) = self.loops.log.as_deref_mut() else {
            return;
        };
        log.steps.clear();
        log.quiet.clear();
        let known = log.known(offer.signature);
        known.repeated = (known.repeated + done).min(MAX_REPETITIONS);
        if stopped {
            // CR 732.2c: "the player who now has priority must make a
            // different game choice than what was originally proposed". One
            // who can't had no reason to stop the loop, and isn't asked
            // again.
            if matches!(&self.current, StepResult::Decision(d) if d.options.len() > 1) {
                log.no_pass = true;
                self.drop_pass();
            } else {
                known.stops = MAX_STOPS;
            }
        }
    }

    /// Takes each choice in turn; false when one can't be.
    fn take_all(&mut self, cycle: &[Repeated]) -> bool {
        cycle.iter().all(|r| {
            let StepResult::Decision(d) = &self.current else {
                return false;
            };
            let Some(i) = r.find(d, &self.state) else {
                return false;
            };
            self.take(i);
            true
        })
    }

    /// Takes the pass out of the current decision.
    fn drop_pass(&mut self) {
        if let StepResult::Decision(d) = &mut self.current
            && d.kind == DecisionKind::PriorityAction
            && d.options.len() > 1
            && d.labels.is_empty()
        {
            d.options.retain(|c| *c != Choice::Pass);
        }
    }

    /// After `determinize` listed the game's decision anew: a loop's
    /// question (`asked`, the decision before) stands in front of it again,
    /// and a player who stopped a loop still may not pass.
    pub(super) fn loop_after_determinize(&mut self, asked: StepResult) {
        let Some(log) = self.loops.log.as_deref_mut() else {
            return;
        };
        if let Some(offer) = &mut log.offer {
            offer.held = std::mem::replace(&mut self.current, asked);
            offer.controlled = self.controlled.take();
        } else if log.no_pass {
            self.drop_pass();
        }
    }
}
