//! Syntax tree for scenario files. See `design.md` §7.1 and `SYNTAX.md`.

use antikythera_core::ids::PlayerId;
use antikythera_core::mana::Mana;
use antikythera_core::state::Zone;
use antikythera_core::turn::Step;

/// Players are named `A` (index 0) and `B` (index 1).
pub fn player_name(p: PlayerId) -> &'static str {
    if p.index() == 0 { "A" } else { "B" }
}

/// Turn numbers a game takes in a `Position`: the `n`th game a restart
/// began (CR 727, counted from 0) has its turns from `n * GAME_TURNS`.
pub const GAME_TURNS: u32 = 1000;

/// A point in the game: turn number and step. Ordered lexicographically.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Debug)]
pub struct Position {
    pub turn: u32,
    pub step: Step,
}

/// Where to stop running.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum RunTarget {
    Position(Position),
    /// Run until that step has been played: its last priority pass, or
    /// the first decision after it.
    Through(Position),
    /// Run until the game is over.
    End,
}

#[derive(Clone, Debug)]
pub struct Scenario {
    pub name: String,
    pub line: usize,
    /// Set by `skip "reason"`: the scenario is parsed but not run.
    pub skip: Option<String>,
    pub setup: SetupSpec,
    pub statements: Vec<Statement>,
}

#[derive(Clone, Debug)]
pub struct CardSpec {
    pub name: String,
    pub count: usize,
    pub tapped: bool,
    /// `on "Name"`: attach this Aura to that permanent.
    pub attached_to: Option<String>,
    /// `with N +1/+1`: counters already on the permanent.
    pub counters: Vec<(String, u32)>,
}

#[derive(Clone, Debug)]
pub struct ZoneSpec {
    pub line: usize,
    pub zone: Zone,
    pub player: PlayerId,
    pub cards: Vec<CardSpec>,
}

#[derive(Clone, Debug, Default)]
#[allow(clippy::struct_excessive_bools)]
pub struct SetupSpec {
    pub life: [Option<i32>; 2],
    /// `poison B: 9`: starting poison counters.
    pub poison: [u32; 2],
    /// `rad B: 3`: starting rad counters.
    pub rad: [u32; 2],
    /// `energy A: 3`: starting energy counters.
    pub energy: [u32; 2],
    /// `speed A: 3`: starting speed (CR 702.179).
    pub speed: [u8; 2],
    pub zones: Vec<ZoneSpec>,
    /// `sideboard A: "Lightning Bolt"`: cards outside the game (CR
    /// 400.11a), for "a card you own from outside the game".
    pub sideboards: Vec<ZoneSpec>,
    /// `start turn N P [step]`.
    pub start: Option<(u32, PlayerId, Step)>,
    pub seed: Option<u64>,
    /// `opening hand`: before play begins, each player may put cards
    /// with "If this card is in your opening hand, ..." from their hand
    /// onto the battlefield (CR 103.6a).
    pub opening_hand: bool,
    /// `lenient combat`: a scripted attacker or blocker that may not be
    /// declared is left out rather than failing the scenario (as `XMage`'s
    /// tests declare them).
    pub lenient_combat: bool,
    /// `lenient targets`: an unscripted target that may be the opponent is
    /// (as `XMage`'s test player chooses), rather than the first legal one.
    pub lenient_targets: bool,
    /// `lenient targets own`: as `lenient targets`, but an unscripted
    /// target that may be the player is (as `XMage`'s test player aims
    /// what helps).
    pub lenient_own: bool,
    /// `pay_by_hand A`: the player is asked how each cost is paid
    /// (`Engine::set_pay_by_hand`).
    pub pay_by_hand: [bool; 2],
}

#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum Statement {
    Action(ScriptedAction),
    RunTo {
        line: usize,
        target: RunTarget,
    },
    Assert {
        line: usize,
        assertion: Assertion,
    },
    /// `answer A: yes` / `target A: "Hill Giant"`: an entry on a player's
    /// queue of answers or of targets.
    Queue {
        line: usize,
        player: PlayerId,
        item: Queued,
    },
}

/// An entry on a player's queue (`answer` and `target` lines). Unlike a
/// scripted action it is tied to no point in the game: each decision the
/// player meets takes the entry at the front of the queue if that entry
/// can answer it. This is how `XMage`'s tests script choices (`setChoice`,
/// `addTarget`), and converted tests use it.
#[derive(Clone, Debug)]
pub enum Queued {
    /// `answer A: yes` / `no`: a yes-or-no question.
    YesNo(bool),
    /// `answer A: done`: stop choosing.
    Done,
    /// `answer A: x 3`: the value of X.
    X(u32),
    /// `answer A: "Grizzly Bears"`, `answer A: "red"`, `answer A: "2"`:
    /// the option of that name or description.
    Text(String),
    /// `target A: "Hill Giant"`, `target A: player B`, `target A: none`.
    Target(TargetRef),
}

/// Before the source of an `activate` line that names an ability by its text
/// instead (`activate ability "{2}: Draw"`).
pub const BY_TEXT: &str = "ability: ";

/// `in response to "X"` and its variants: when a `cast` or `activate` line
/// may fire.
#[derive(Clone, Eq, PartialEq, Debug)]
pub struct Response {
    pub name: String,
    pub what: RespondTo,
    /// `not in response to`: only while there is none on the stack.
    pub not: bool,
    /// `trigger "X" ability 2`: the second of its triggered abilities.
    pub nth: Option<usize>,
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum RespondTo {
    /// An object of that name.
    Any,
    /// `trigger "X"`: an ability of a source of that name.
    Trigger,
    /// `copy "X"`: a copy of a spell of that name.
    Copy,
    /// `top "X"`: an object of that name on top of the stack.
    Top,
}

/// A reference to an object by name, optionally qualified by controller
/// and, where several match, by age (`oldest "X"` / `newest "X"`).
#[derive(Clone, Debug)]
pub struct ObjRef {
    pub player: Option<PlayerId>,
    pub name: String,
    pub pick: Option<Pick>,
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum Pick {
    Oldest,
    Newest,
    /// `any "X"`: as a target, the first legal one of that name (how
    /// `XMage`'s tests name a target); in `assert tapped` and `assert pt`,
    /// some permanent of that name; elsewhere, the oldest.
    Any,
    /// `all "X"`: in `assert tapped` and `assert pt`, every permanent of
    /// that name (and at least one); elsewhere, the oldest.
    All,
}

#[derive(Clone, Debug)]
pub enum TargetRef {
    Player(PlayerId),
    Object(ObjRef),
    /// `targeting auto`: every target takes the engine's first legal option
    /// (how `XMage`'s tests target when only one choice exists).
    Auto,
    /// `none`: an optional ("up to one") target declined; the later
    /// targets are still chosen (CR 601.2c).
    None,
}

/// `targeting auto` stands for as many automatic targets as are needed.
pub fn expand_auto(targets: &[TargetRef], needed: usize) -> Vec<TargetRef> {
    if matches!(targets, [TargetRef::Auto]) {
        vec![TargetRef::Auto; needed]
    } else {
        targets.to_vec()
    }
}

#[derive(Clone, Debug)]
pub enum Action {
    Play(String),
    Cast {
        name: String,
        /// `from graveyard`: cast with flashback (CR 702.34).
        from_graveyard: bool,
        /// `from exile`: the card in exile (foretold, plotted, on an
        /// adventure), where one in the hand could be cast too.
        from_exile: bool,
        /// `any_cost`: if the card cannot be cast the plain way, cast it
        /// whichever other way is offered (dash, an alternative cost,
        /// without paying). `XMage`'s tests cast this way.
        any_cost: bool,
        /// `kicked`: pay the kicker (CR 702.33).
        kicked: bool,
        /// `mode N` (1-based) for a modal spell.
        mode: Option<usize>,
        /// `x N` for a spell with {X} in its cost.
        x: Option<u32>,
        /// `x N multikicked M`: the multikicker count of a spell that also
        /// has {X} in its cost (Comet Storm); without an `x`, `multikicked`
        /// is `x`.
        kicks: Option<u32>,
        /// `sacrificing "X"` / `discarding "X"`: additional costs.
        sacrifice: Option<String>,
        discard: Option<String>,
        targets: Vec<TargetRef>,
        /// `in response to "X"`: fire only while an object named X is on
        /// the stack; `in response to trigger "X"`, only while an ability
        /// of a source named X is (the creature spell X has resolved and
        /// its enters trigger waits).
        respond_to: Option<Response>,
        /// `face_down`: cast face down for {3} (morph, CR 702.37c).
        face_down: bool,
        /// `evoked`: cast for the evoke cost (CR 702.74).
        evoked: bool,
        /// `dashed`: cast for the dash cost (CR 702.109).
        dashed: bool,
        /// `warped`: cast for the warp cost (CR 702.185a).
        warped: bool,
        /// `permitted`: from the graveyard by a permission to cast it
        /// from there (Lurrus) rather than its own way (escape; CR 601.3).
        permitted: bool,
        /// `escaped`: from the graveyard with escape (CR 702.138a), where
        /// the card has another way from there too (escape given to it by
        /// Underworld Breach beside its own flashback).
        escaped: bool,
        /// `free`: cast from hand without paying its mana cost by a static
        /// permission (Omniscience, CR 118.9).
        free: bool,
        /// `sneaked`: cast for the sneak cost (CR 702.190a), returning the
        /// unblocked attacker named by `sacrificing`.
        sneaked: bool,
        /// `webslung`: cast for the web-slinging cost (CR 702.188a),
        /// returning the tapped creature named by `sacrificing`.
        webslung: bool,
        /// `impending`: cast for the impending cost (CR 702.176a).
        impending: bool,
        /// `alternative granted`, `prototyped granted`: for the alternative
        /// cost a permanent gives a card that has one of its own, or
        /// prototype: the "face" of `Choice::CastFaceAlt`.
        granted: Option<u8>,
        /// `alternative`: cast for the alternative cost the card's text
        /// offers (CR 118.9, "rather than pay this spell's mana cost").
        alternative: bool,
        /// `bestowed`: cast for the bestow cost, as an Aura spell (CR
        /// 702.103a); its target is the creature it enchants. `from
        /// graveyard bestowed` casts it from the graveyard.
        bestowed: bool,
        /// `mutated`: cast for the mutate cost, as a mutating creature
        /// spell (CR 702.140a); its target is the creature it merges
        /// with. `from graveyard mutated` casts it from the graveyard.
        mutated: bool,
        /// `overloaded`: cast for the overload cost, without targets (CR
        /// 702.96).
        overloaded: bool,
        /// `awakened`: cast for the awaken cost (CR 702.113a); the land
        /// it awakens is its last target.
        awakened: bool,
        /// `disturbed`: cast transformed from the graveyard for the
        /// disturb cost (CR 702.146a).
        disturbed: bool,
        /// `harmonized`, `harmonized tapping "Grizzly Bears"`: cast from
        /// the graveyard for the harmonize cost (CR 702.180a), tapping
        /// that creature to reduce it by its power.
        harmonized: bool,
        tapping: Option<String>,
        /// `conspired`: conspire the spell (CR 702.78a), tapping two
        /// creatures the engine picks.
        conspired: bool,
        /// `splicing "X", "Y"`: cards in hand spliced onto the Arcane
        /// spell (CR 702.47a), in order; their targets follow the spell's.
        splice: Vec<String>,
        /// `other_cost`: pay the second of the spell's two additional costs
        /// ("sacrifice a creature or pay {3}", CR 601.2b); otherwise the
        /// first that can be paid.
        other_cost: bool,
        /// `dividing 2, 1` after the targets: how a divided spell splits
        /// its damage or counters among them, in target order (CR
        /// 601.2d).
        divide: Vec<u32>,
        /// `paying_life N` after `x`: pay N of the spell's Phyrexian mana
        /// symbols with 2 life each (CR 601.2b, 107.4f); otherwise as
        /// few as can be.
        life: Option<u32>,
    },
    /// `unmorph "X"`: turn the face-down permanent that is card X face up;
    /// `unmorph "X" x 3` chooses 3 for the X in its cost.
    TurnFaceUp(String, Option<u32>),
    /// `suspend "X"`: suspend card X from the hand (a special action).
    /// `suspend "X" x 3`: X for "Suspend X" (CR 702.62a; unscripted, 1).
    Suspend(String, Option<u32>),
    /// `foretell "X"`: foretell card X from the hand (a special action).
    Foretell(String),
    /// `plot "X"`: plot card X from the hand (a special action).
    Plot(String),
    /// `unlock "Door"`: unlock that locked door (half) of a Room the
    /// player controls (CR 709.5e, a special action).
    Unlock(String),
    /// `ignore "Leonin Arbiter"`: pay that "Players can't search
    /// libraries." permanent's cost to ignore it this turn (a special
    /// action).
    IgnoreSearchBan(String),
    /// `attack "X" [at <target>], ...`: attackers, each optionally with
    /// the player or planeswalker it attacks (CR 508.1a).
    Attack(Vec<(String, Option<TargetRef>)>),
    Block {
        attacker: String,
        blocker: String,
    },
    /// Divide `attacker`'s combat damage.
    Assign {
        attacker: String,
        parts: Vec<(TargetRef, u32)>,
    },
    Discard(String),
    /// `trigger "Source" [targeting ...]`: when the player orders several
    /// pending triggers, put this source's trigger on the stack next; when
    /// its targets are chosen, use these.
    Trigger {
        source: String,
        /// `mode N` (1-based) for a modal triggered ability (CR 700.2,
        /// 603.3c).
        mode: Option<usize>,
        targets: Vec<TargetRef>,
        /// `dividing 2, 1`: each target's share of a divided amount (CR
        /// 601.2d), in target order.
        divide: Vec<u32>,
    },
    /// `apply "Source"`: when several replacement or prevention effects
    /// apply to one event, apply this source's first (CR 616.1).
    Apply(String),
    /// `wait`: pass priority until the stack is empty before any later
    /// action of this player at the same point fires.
    Wait,
    /// `wait one`: pass priority until one object has left the stack.
    WaitOne,
    /// `check life B 18`: an assertion made when the player has priority at
    /// this point, after the player's earlier actions there.
    Check(Box<Assertion>),
    /// `activate "Source" [sacrificing "X"] [targeting ...]`: activate an
    /// ability of a permanent the player controls (CR 602).
    Activate {
        /// `activate B "Flailing Soldier"`: a permanent that player
        /// controls ("Any player may activate this ability.", CR 602.1);
        /// unqualified, the acting player's.
        of: Option<PlayerId>,
        source: String,
        /// `ability N` (1-based among the permanent's activated abilities;
        /// one it has only at a level keeps its printed place).
        ability: Option<usize>,
        /// `mode N` (1-based) for a modal activated ability (CR 700.2).
        mode: Option<usize>,
        /// `x N` for an ability with {X} in its cost (CR 602.2b).
        x: Option<u32>,
        /// `paying_life N`: N of its Phyrexian symbols paid with life
        /// (CR 602.2b, 601.2b).
        life: Option<u32>,
        sacrifice: Option<String>,
        /// `discarding "X"` for a "discard a card" cost.
        discard: Option<String>,
        targets: Vec<TargetRef>,
        /// `dividing 5, 3`: each target's share of a divided amount (CR
        /// 602.2b, 601.2d), in target order.
        divide: Vec<u32>,
        /// `in response to "X"`: only while that spell is on the stack;
        /// with `true` (`in response to trigger "X"`), an ability of a
        /// source of that name.
        respond_to: Option<Response>,
    },
    /// `keep oldest|newest "Name"`: under the legend rule (CR 704.5j), keep
    /// the oldest or newest of the player's legendary permanents of that
    /// name.
    Keep {
        name: String,
        newest: bool,
    },
    /// `accept "Source"` / `decline "Source"`: the answer to that card's
    /// "you may" as it resolves.
    YouMay {
        name: String,
        accept: bool,
    },
    /// `copy "Name"` / `copy nothing`: what a Clone enters as a copy of.
    Copy(Option<ObjRef>),
    /// `choose red`, `choose Island`, `choose "Merfolk"`: a color or type
    /// chosen as a permanent enters or an effect resolves.
    Choose(String),
    /// `pay with "Plains", "Mox Diamond" for green, pool red`: how the cost
    /// of the action above is paid (CR 601.2g-h), step by step; what the
    /// line leaves, the engine pays.
    Pay(Vec<PayStep>),
    /// `tap "Taiga" for green`: tap a permanent for mana at priority (CR
    /// 605.3a); without a color, the first it makes.
    Tap {
        source: String,
        mana: Option<Mana>,
    },
    /// `loop 40`: how many more times to repeat the loop the player has
    /// gone round (CR 732.2a); or, for the opponent, after how many of
    /// them to get priority, `at 2` the second place in the cycle where
    /// they have it.
    Loop {
        times: u32,
        at: usize,
    },
    /// `surveil "Forest", "Island"` / `scry "Forest"` / `surveil none`:
    /// the cards of the top ones looked at that go to the graveyard (or
    /// the bottom); the rest stay on top (CR 701.42a, 701.18a). With
    /// `in order` a scry puts them on the bottom in the line's order (the
    /// first named nearest the top), which a scry of more than four cards
    /// always does; `top "Island", "Forest"` puts the cards kept back on
    /// top in that order, the first named on top (those not named after
    /// them, in their order). Otherwise each pile keeps its order.
    Down {
        surveil: bool,
        cards: Vec<String>,
        in_order: bool,
        top: Vec<String>,
    },
}

/// What one step of a `pay with` line uses.
#[derive(Clone, Eq, PartialEq, Debug)]
pub enum PaySource {
    /// `"Forest"`: tap it, or activate a mana ability of it.
    Permanent(String),
    /// `pool red`: mana in the pool; `pool restricted red`: mana that may
    /// be spent only on some things (CR 106.6).
    Pool { restricted: bool },
}

/// One step of a `pay with` line: `"Taiga" for green`, `"Phyrexian Altar"
/// for red sacrificing "Grizzly Bears"`, `pool red`.
#[derive(Clone, Eq, PartialEq, Debug)]
pub struct PayStep {
    pub source: PaySource,
    /// All the mana it makes, where the line says; the mana spent, for one
    /// from the pool.
    pub mana: Vec<Mana>,
    /// What an activation's cost gives up.
    pub giving: Option<String>,
}

impl std::fmt::Display for PayStep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.source {
            PaySource::Permanent(name) => write!(f, "\"{name}\"")?,
            PaySource::Pool { restricted } => {
                write!(
                    f,
                    "{}mana of the pool",
                    if *restricted { "restricted " } else { "" }
                )?;
            }
        }
        for (i, m) in self.mana.iter().enumerate() {
            let name = match m {
                Mana::Colored(c) => format!("{c:?}").to_lowercase(),
                _ => "colorless".to_string(),
            };
            write!(f, "{}{name}", if i == 0 { " for " } else { " " })?;
        }
        if let Some(g) = &self.giving {
            write!(f, " giving up \"{g}\"")?;
        }
        Ok(())
    }
}

impl Action {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Action::Play(_) => "play",
            Action::Cast { .. } => "cast",
            Action::Attack(_) => "attack",
            Action::Block { .. } => "block",
            Action::Assign { .. } => "assign",
            Action::Discard(_) => "discard",
            Action::Trigger { .. } => "trigger",
            Action::Apply(_) => "apply",
            Action::Activate { .. } => "activate",
            Action::Keep { .. } => "keep",
            Action::YouMay { accept: true, .. } => "accept",
            Action::YouMay { accept: false, .. } => "decline",
            Action::Copy(_) => "copy",
            Action::Choose(_) => "choose",
            Action::Pay(_) => "pay",
            Action::Tap { .. } => "tap",
            Action::Loop { .. } => "loop",
            Action::Down { surveil: true, .. } => "surveil",
            Action::Down { surveil: false, .. } => "scry",
            Action::Wait | Action::WaitOne => "wait",
            Action::Check(_) => "check",
            Action::TurnFaceUp(..) => "unmorph",
            Action::Suspend(..) => "suspend",
            Action::Foretell(_) => "foretell",
            Action::Plot(_) => "plot",
            Action::Unlock(_) => "unlock",
            Action::IgnoreSearchBan(_) => "ignore",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ScriptedAction {
    pub line: usize,
    pub turn: u32,
    /// `None` means any step of the turn (used for damage assignment, which
    /// may happen in the first-strike or regular damage step).
    pub step: Option<Step>,
    /// `turn 2 declare_attackers combat 2 A: ...`: only in that combat
    /// phase of the turn (additional combat phases, CR 500.8), counted
    /// from 1; `None`, the first time the step is reached.
    pub combat: Option<u8>,
    /// `turn 1 upkeep 2 A: ...`: only in that upkeep step of the turn
    /// (additional ones, CR 500.8, 500.9), counted from 1, wherever in the
    /// turn it comes; `None`, any upkeep step before the turn's next step.
    pub upkeep: Option<u8>,
    pub player: PlayerId,
    pub action: Action,
    /// `illegal ...`: the action must *not* be offered when its point is
    /// reached; the default choice is taken instead.
    pub illegal: bool,
}

#[derive(Clone, Debug)]
pub enum Assertion {
    Life(PlayerId, i32),
    /// `assert poison B 1`.
    Poison(PlayerId, u32),
    /// `assert rad B 1`.
    Rad(PlayerId, u32),
    /// `assert energy A 2`.
    Energy(PlayerId, u32),
    /// A designation (CR 309, 701.54, 702.131, 702.179, 725, 726, 731):
    /// `assert monarch A`, `assert initiative none`, `assert daynight
    /// night`, `assert speed A 2`, `assert tempted A 1`, `assert
    /// ring_bearer A "Grizzly Bears"`, `assert blessing A yes`, `assert
    /// dungeon A "Lost Mine of Phandelver" "Goblin Lair"` (or `none`),
    /// `assert completed A 1`: the value as text.
    Designation {
        key: String,
        player: Option<PlayerId>,
        want: String,
    },
    /// `zone P contains [N] "name"`: at least one, or exactly N.
    ZoneContains {
        zone: Zone,
        player: PlayerId,
        name: String,
        count: Option<usize>,
    },
    ZoneLacks {
        zone: Zone,
        player: PlayerId,
        name: String,
    },
    ZoneCount {
        zone: Zone,
        player: PlayerId,
        count: usize,
    },
    Power(ObjRef, i32),
    Toughness(ObjRef, i32),
    Damage(ObjRef, u32),
    Tapped(ObjRef, bool),
    /// `pt "X" 2 2`: power and toughness together; with `any` or `all`,
    /// of some or of every permanent of that name.
    Pt(ObjRef, i32, i32),
    /// `can_cast "X"` / `cannot_cast "X"`, `can_activate "X"` /
    /// `cannot_activate "X"`: whether the player with priority may cast (or
    /// play) the card, or activate an ability of the permanent (`ability N`:
    /// the Nth of its activated abilities). Only in a `check`.
    CanCast(String, bool),
    /// `can_play "X"` / `cannot_play "X"`: whether the player may play the
    /// card as a land (not cast it, as a land with morph may be). Only in
    /// a `check`.
    CanPlay(String, bool),
    CanActivate(String, bool, Option<usize>),
    /// `can_activate ability "{2}: Draw"`: whether the player may activate
    /// an ability whose text begins so, whatever has it.
    CanActivateText(String, bool),
    /// `can_cast "X" overloaded`: whether the player may cast the card that
    /// way (the words of a `cast` line, or `from graveyard`, `from exile`).
    CanCastAs {
        name: String,
        how: String,
        want: bool,
    },
    /// `can_unmorph "X"`, `can_unlock`, `can_suspend`, `can_foretell`,
    /// `can_plot`: whether the player may take the special action.
    CanSpecial {
        verb: String,
        name: String,
        want: bool,
    },
    /// `tapped_count "X" 2` / `untapped_count "X" 2`: how many permanents
    /// named X are tapped (untapped).
    TappedCount(String, bool, usize),
    Winner(PlayerId),
    Draw,
    GameOver(bool),
    Turn(u32),
    Step(Step),
    StackCount(usize),
    /// `has "X" flying` / `has not "X" flying`.
    HasKeyword(ObjRef, String, bool),
    /// `is "X" creature` / `is not "X" mountain`: a type, supertype, subtype,
    /// or color.
    Is(ObjRef, String, bool),
    /// `counters "X" +1/+1 3`.
    Counters(ObjRef, String, u32),
    /// `attached "Aura" to "X"`.
    Attached(ObjRef, ObjRef),
    /// `no_abilities "X"`.
    NoAbilities(ObjRef),
    /// `stack top "X"`: the top object of the stack is named X.
    StackTop(String),
    /// `known A "X"` / `unknown A "X"`: whether a card named X in a library
    /// or hand is known to player A (revealed to them or looked at by
    /// them, `GameObject::revealed`).
    Known(PlayerId, String, bool),
    /// `face_down "X"` / `face_up "X"`: a card named X in exile is
    /// exiled face down (CR 406.3), or face up.
    ExiledFaceDown(String, bool),
}

/// Step names accepted in scenario files.
pub const STEP_NAMES: [(&str, Step); 15] = [
    ("untap", Step::Untap),
    ("upkeep", Step::Upkeep),
    ("draw", Step::Draw),
    ("precombat_main", Step::PrecombatMain),
    ("main1", Step::PrecombatMain),
    ("begin_combat", Step::BeginningOfCombat),
    ("declare_attackers", Step::DeclareAttackers),
    ("declare_blockers", Step::DeclareBlockers),
    ("first_strike_damage", Step::FirstStrikeDamage),
    ("combat_damage", Step::CombatDamage),
    ("end_combat", Step::EndOfCombat),
    ("postcombat_main", Step::PostcombatMain),
    ("main2", Step::PostcombatMain),
    ("end", Step::End),
    ("cleanup", Step::Cleanup),
];

pub fn step_by_name(name: &str) -> Option<Step> {
    STEP_NAMES.iter().find(|(n, _)| *n == name).map(|(_, s)| *s)
}

pub fn step_name(step: Step) -> &'static str {
    STEP_NAMES
        .iter()
        .find(|(_, s)| *s == step)
        .map_or("?", |(n, _)| n)
}

pub fn zone_by_name(name: &str) -> Option<Zone> {
    Some(match name {
        "battlefield" => Zone::Battlefield,
        "hand" => Zone::Hand,
        "graveyard" => Zone::Graveyard,
        "library" => Zone::Library,
        "exile" => Zone::Exile,
        _ => return None,
    })
}
