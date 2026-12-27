//! The decision interface: what the engine hands to a player and what it
//! accepts back (design §4.7).

use serde::{Deserialize, Serialize};

use crate::card::{AbilityDef, AbilityId, CardRef};
use crate::ids::{ObjId, PlayerId};
use crate::state::{GameResult, GameState, Target};

/// Index into `Decision::options`.
pub type ChoiceId = u32;

/// The most cards a scry or surveil asks about in one decision, an option
/// for each subset of them (2^4 = 16 options); with more it asks a card at
/// a time (`DecisionKind::Scry`).
pub const SCRY_SUBSETS_MAX: u32 = 4;

#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum DecisionKind {
    /// Keep or mulligan the opening hand (CR 103.5).
    Mulligan,
    /// Put a card from hand on the bottom of the library after mulliganing.
    Bottom,
    /// Take an action with priority or pass (CR 117).
    PriorityAction,
    /// Choose the `index`th target of `spell` (CR 601.2c).
    ChooseTarget { spell: ObjId, index: usize },
    /// Declare attackers (CR 508.1).
    DeclareAttackers,
    /// Declare blockers (CR 509.1).
    DeclareBlockers,
    /// Divide `attacker`'s combat damage among its blockers (CR 510.1c),
    /// or a blocker's among the attackers it blocks (`attacker` is then
    /// the blocker, CR 510.1d).
    AssignCombatDamage { attacker: ObjId },
    /// Discard to maximum hand size (CR 514.1).
    Discard,
    /// Choose which of several triggered abilities to put on the stack next
    /// (CR 603.3b). The one chosen first resolves last.
    OrderTriggers,
    /// Several replacement or prevention effects apply to one event: the
    /// affected player chooses which applies first (CR 616.1).
    ChooseReplacement,
    /// A player controls two or more legendary permanents with the same
    /// name and chooses which to keep (CR 704.5j).
    LegendRule,
    /// Choose the mode of a modal spell being cast (CR 601.2b, 700.2).
    ChooseMode { spell: ObjId },
    /// A "you may" clause of `def` as a spell or ability resolves.
    YouMay { def: CardRef },
    /// What a permanent enters as a copy of (CR 707; Clone), or nothing.
    ChooseCopy,
    /// X for a spell with {X} in its mana cost (CR 601.2b); the options are
    /// the values the player can pay for.
    ChooseX { spell: ObjId },
    /// A permanent to sacrifice as an additional cost of casting the spell
    /// (CR 601.2h).
    ChooseSacrifice { spell: ObjId },
    /// A card to discard as an additional cost of casting the spell.
    ChooseDiscardCost { spell: ObjId },
    /// The player or planeswalker `attacker` attacks (CR 508.1a).
    ChooseAttackTarget { attacker: ObjId },
    /// Scry: which of the top cards go to the bottom (CR 701.22). Of up
    /// to `SCRY_SUBSETS_MAX` cards, one decision with an option per
    /// subset, then a `ScryOrder` for each pile of two or more cards; of
    /// more, one per card going down (`ScryBottom` of that card), ending
    /// with the empty option, then a `ChooseCard` per card kept to order
    /// them from the top down.
    Scry { count: u32 },
    /// Surveil: which of the top cards go to the graveyard (CR 701.25),
    /// asked as for `Scry`.
    Surveil { count: u32 },
    /// The order of the cards a scry, surveil or fateseal of up to
    /// `SCRY_SUBSETS_MAX` cards puts on the bottom (`bottom`) or back on
    /// top of the library "in any order" (CR 701.22a, 701.25a, 701.29a):
    /// a `Choice::Order` for each order, the current one first.
    ScryOrder { bottom: bool },
    /// A color: of one mana of any color an ability adds, or a color
    /// chosen as a permanent enters or an effect resolves ("the color of
    /// your choice").
    ChooseColor,
    /// A creature type or basic land type, chosen as a permanent enters or
    /// an effect resolves ("the creature type of your choice"):
    /// `Subtype` options.
    ChooseType,
    /// A permanent to sacrifice for an edict ("sacrifices a creature of
    /// their choice"): `Sacrifice` options.
    Edict,
    /// A card to find in a library search (CR 701.19): `Target` of a
    /// library card, or `Decline` to find nothing.
    SearchLibrary,
    /// "Counter target spell unless its controller pays ...": pay or not.
    PayOrCounter { def: CardRef },
    /// Whether the owner puts `def` on top of their library (or Nth from
    /// the top): `Accept`; or on the bottom: `Decline`.
    TopOrBottom { def: CardRef },
    /// Which of `spell`'s two additional costs to pay (CR 601.2b):
    /// `Mode(0)` the first printed, `Mode(1)` the other; only those that
    /// can be paid.
    ChooseAdditionalCost { spell: ObjId },
    /// Whether to pay `spell`'s kicker (CR 702.33): `Accept` kicks.
    Kicker { spell: ObjId },
    /// Whether to pay a spell's buyback cost (CR 702.27).
    Buyback { spell: ObjId },
    /// Whether to pay a spell's offspring cost (CR 702.175a).
    Offspring { spell: ObjId },
    /// Whether to bargain a spell (CR 702.166a): `Sacrifice` options for
    /// the artifact, enchantment, or token, or `Decline`.
    Bargain { spell: ObjId },
    /// Whether to pay `spell`'s casualty cost (CR 702.153a): `Sacrifice`
    /// options for the creatures with enough power, or `Decline`.
    Casualty { spell: ObjId },
    /// How many times to pay `spell`'s multikicker cost (CR 702.33c): `X`
    /// options from 0.
    Multikicker { spell: ObjId },
    /// How many times to pay `spell`'s replicate cost (CR 702.56a): `X`
    /// options from 0.
    Replicate { spell: ObjId },
    /// Whether to cast `spell` using teamwork: `Accept` taps creatures
    /// with enough total power (the engine picks them), `Decline` doesn't.
    Teamwork { spell: ObjId },
    /// Whether to promise an opponent a gift as `spell` is cast (CR
    /// 702.174a): `Accept` or `Decline`.
    Gift { spell: ObjId },
    /// Whether to pay `spell`'s optional additional cost ("you may collect
    /// evidence 6", "you may blight 1"): `Accept` pays it (the engine picks
    /// the cards or creature), `Decline` doesn't.
    OptionalCost { spell: ObjId },
    /// Which card from the hand to put onto the battlefield (offered as
    /// `Choice::Discard` options), or `Done` for none.
    PutFromHand,
    /// Which card to reveal from the hand or the library's top (Eladamri,
    /// Korvecdal).
    RevealHandOrTop,
    /// Whether to cast an exiled card now (madness, suspend, rebound,
    /// cascade): `Accept` casts it.
    CastFromExile { card: ObjId },
    /// How `spell` divides its damage or counters among its targets as it
    /// is cast (CR 601.2d): `Divide` options.
    Divide { spell: ObjId },
    /// An object for an effect to act on as it resolves ("tap another
    /// untapped creature you control", "return a creature card from your
    /// graveyard to your hand"): `Sacrifice` options for permanents,
    /// `Discard` options for cards, and `Done` to stop where the effect
    /// says "up to".
    ChooseCard,
    /// Which of `def`'s alternatives to do as it resolves ("sacrifice an
    /// artifact or discard a card", "your choice of lifelink or
    /// indestructible"): `Mode` options.
    ChooseOption { def: CardRef },
    /// A card in hand with splice onto Arcane to splice onto `spell` as it
    /// is cast (CR 702.47a): `Discard` options naming the cards, or `Done`.
    Splice { spell: ObjId },
    /// Whether to conspire `spell` (CR 702.78a): `Accept` taps two
    /// untapped creatures the caster controls that share a color with it
    /// (the engine picks them), `Decline` doesn't.
    Conspire { spell: ObjId },
    /// The `index`th target of `spell`, a copy of a spell (CR 707.10c):
    /// `Target` options, the copied target first (keep it).
    CopyTarget { spell: ObjId, index: usize },
    /// Which attacker joins the band `leader` leads (CR 702.22c):
    /// `AddAttacker` options, or `Done` to close it.
    FormBand { leader: ObjId },
    /// How many of `spell`'s Phyrexian mana symbols its caster pays with 2
    /// life each (CR 601.2b, 107.4f): `X` options, the counts the rest of
    /// the cost can then be paid with, fewest first.
    PhyrexianLife { spell: ObjId },
    /// How to go on paying a mana cost (CR 601.2g-h), asked again after
    /// each step of players who pay by hand (`Engine::set_pay_by_hand`):
    /// `Done`, always the first option, leaves the rest to the engine;
    /// `TapForMana`, `SpendMana` and `ActivateForMana` options are the
    /// steps that leave the rest payable. The labels say what each does,
    /// the first what is left to pay. `spell` is the spell or ability
    /// being paid for; a null id for any other cost.
    PayMana { spell: ObjId },
    /// The player has gone round a loop twice and may have it repeated (CR
    /// 732.2a): `Decline`, or `X` for how many more times. The first
    /// option's label tells the loop's actions.
    LoopCount,
    /// An opponent's answer to a loop to be repeated `count` times (CR
    /// 732.2b): `Accept`, or `X` for a smaller number of times after which
    /// they get priority.
    LoopResponse { count: u32 },
    /// Where in the time round after `after` more the opponent gets
    /// priority, when they had it more than once: labeled `Mode` options.
    LoopPlace { after: u32 },
}

/// A mana ability activated while a cost is paid, as one of the ways it
/// can turn out (`Choice::ActivateForMana`).
#[derive(Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub struct ManaActivation {
    pub source: ObjId,
    pub ability: AbilityId,
    /// The permanent or card given up for its cost.
    pub given: Option<ObjId>,
    /// The mana it adds: white, blue, black, red, green, colorless.
    pub made: [u8; 6],
}

/// `Choice::CastFaceAlt`: the card itself, not one of its faces.
pub const GRANTED_WHOLE: u8 = u8::MAX;
/// `Choice::CastFaceAlt`: the card as a prototyped spell (CR 718.3; the
/// ruling: "an alternative cost may be applied to a spell cast this way").
pub const GRANTED_PROTOTYPED: u8 = u8::MAX - 1;

#[derive(Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum Choice {
    Keep,
    Mulligan,
    Bottom(ObjId),
    Pass,
    PlayLand(ObjId),
    Cast(ObjId),
    Target(Target),
    /// A complete attacker declaration.
    Attackers(Vec<ObjId>),
    /// Incremental declaration: add one attacker.
    AddAttacker(ObjId),
    /// A complete blocker declaration as (blocker, attacker) pairs.
    Blocks(Vec<(ObjId, ObjId)>),
    /// Incremental declaration: one creature blocks one attacker.
    AddBlock {
        blocker: ObjId,
        attacker: ObjId,
    },
    /// Finish an incremental declaration.
    Done,
    /// Combat damage division as (recipient, amount) pairs.
    Division(Vec<(Target, u32)>),
    /// Discard this card; `def` names it when the state shown predates
    /// the question (a card drawn by the same resolution, see
    /// `KeepLegend`).
    Discard {
        card: ObjId,
        def: CardRef,
    },
    /// Put the pending triggered ability at this index of
    /// `GameState::pending_triggers` on the stack.
    Trigger(usize),
    /// Apply the `index`th applicable replacement effect, from card `def`.
    Replacement {
        index: usize,
        def: CardRef,
    },
    /// Activate an ability of a permanent (CR 602); `sacrifice` is the
    /// permanent chosen for a "sacrifice a Goblin" cost.
    Activate {
        source: ObjId,
        ability: AbilityId,
        sacrifice: Option<ObjId>,
        /// The card chosen for a "discard a card" cost.
        discard: Option<ObjId>,
    },
    /// Keep this legendary permanent; the others with its name go to the
    /// graveyard (CR 704.5j). Asked in the middle of an action and so
    /// possibly shown against the state before it: the card and the
    /// permanent's rank by age (0 = oldest) describe it without the object.
    KeepLegend {
        obj: ObjId,
        def: CardRef,
        age: usize,
    },
    /// Cast a modal spell with this mode (an index into its modes).
    Mode(usize),
    /// Do the optional thing.
    Accept,
    /// Do not.
    Decline,
    /// Enter as a copy of this permanent; `def` names it when the state
    /// shown predates the question (see `KeepLegend`).
    CopyOf {
        obj: ObjId,
        def: CardRef,
    },
    /// Enter as itself.
    NoCopy,
    /// The value of X.
    X(u32),
    /// Sacrifice this permanent as an additional cost.
    Sacrifice(ObjId),
    /// Attack this player or planeswalker.
    AttackTarget(Target),
    /// Scry: put these cards on the bottom, in this order; the rest stay
    /// on top.
    ScryBottom(Vec<ObjId>),
    /// Surveil: put these cards into the graveyard.
    SurveilGraveyard(Vec<ObjId>),
    /// Put these cards in this order, the first nearest the top of the
    /// library (`DecisionKind::ScryOrder`).
    Order(Vec<ObjId>),
    /// A color of mana to add (CR 106.4), or a chosen color.
    Color(crate::mana::Color),
    /// Tap this permanent for one mana of this kind (`mana` is a color or
    /// colorless): at priority, or for the cost being paid
    /// (`DecisionKind::PayMana`), where a creature or artifact tapped for
    /// convoke, improvise or waterbend is named so too. Only for players
    /// who pay by hand (`Engine::set_pay_by_hand`).
    TapForMana {
        source: ObjId,
        mana: crate::mana::Mana,
    },
    /// Pay one symbol of the cost with a mana of this kind from the pool;
    /// `restricted`: one that may be spent only on some things (CR 106.6).
    SpendMana {
        mana: crate::mana::Mana,
        restricted: bool,
    },
    /// Activate a mana ability while paying a cost (CR 605.3a).
    ActivateForMana(Box<ManaActivation>),
    /// Colorless mana, beside the colors, for "one mana of any type"
    /// (Reflecting Pool, CR 106.1b).
    Colorless,
    /// A chosen creature type or basic land type.
    Subtype(crate::card::Subtype),
    /// Cast one of a card's other faces: an adventurer's spell (CR 715.3)
    /// or a split card's half (CR 709.3), `face` indexing `CardDef::faces`.
    CastFace {
        card: ObjId,
        face: u8,
    },
    /// Cast a card for its evoke cost (CR 702.74a).
    CastEvoke(ObjId),
    /// Cast a card for its dash cost (CR 702.109a).
    CastDash(ObjId),
    /// Cast a card from hand for its warp cost (CR 702.185a).
    CastWarp(ObjId),
    /// Cast a card from a graveyard by a permission to cast it from there
    /// (Lurrus of the Dream-Den), for its mana cost and the permission's
    /// costs, when the card also has a way of its own from there (escape,
    /// flashback; `Choice::Cast`): the player chooses which (CR 601.2b,
    /// 601.3).
    CastPermitted(ObjId),
    /// Cast a card from a graveyard for a flashback cost given to it
    /// (Snapcaster Mage) when it has flashback of its own (`Choice::Cast`):
    /// the player chooses any of its flashback costs (CR 702.34a).
    CastFlashback(ObjId),
    /// Cast a card from a graveyard with escape a permanent gives it
    /// (Underworld Breach), when the card also has another way from there
    /// (`Choice::Cast`: flashback, a permission of its own, retrace, or
    /// escape of its own): the player chooses which (CR 601.2b, 702.138a).
    CastEscaped(ObjId),
    /// Cast a card from hand without paying its mana cost, by a static
    /// permission (`AbilityDef::CastFree`: Omniscience); or an exiled card
    /// that may be cast so or for its mana cost
    /// (`PlayableExile::either_cost`); its other faces are
    /// `CastFaceFree`.
    CastFree(ObjId),
    /// The same as a prototyped spell (CR 702.160a, 718.3): prototype isn't
    /// an alternative cost.
    CastFreePrototyped(ObjId),
    /// Cast a card from hand for its sneak cost (CR 702.190a); the
    /// unblocked attacker to return is chosen with the costs.
    CastSneak(ObjId),
    /// Cast a card for its impending cost (CR 702.176a).
    CastImpending(ObjId),
    /// Cast a card for its web-slinging cost (CR 702.188a); the tapped
    /// creature to return is chosen with the costs.
    CastWebSlinging(ObjId),
    /// Cast a card from the graveyard for its harmonize cost (CR
    /// 702.180a), tapping the creature `tap` (if any) to reduce the cost
    /// by its power (chosen as the cost is announced, CR 702.180b).
    CastHarmonize {
        card: ObjId,
        tap: Option<ObjId>,
        /// The face it is cast as, by its number, if not the whole card: a
        /// split half (CR 709.3) or a modal back face (CR 712.11b).
        #[serde(default)]
        face: Option<u8>,
        /// For a harmonize cost given to it (Songcrafter Mage) though it
        /// has one of its own: the player chooses which.
        #[serde(default)]
        given: bool,
    },
    /// Cast a card with offering, sacrificing a permanent of its quality
    /// (chosen with the costs) as an additional cost (CR 702.48a), `how`:
    /// for its mana cost (`AltCast::None`), without paying it
    /// (`AltCast::Free`), or for an alternative cost a permanent gives it
    /// (`AltCast::Granted`; CR 118.9d).
    CastOffered {
        card: ObjId,
        how: crate::state::AltCast,
    },
    /// Cast a card for the alternative cost its text offers (CR 118.9):
    /// "You may sacrifice a Mountain rather than pay this spell's mana
    /// cost."
    CastAlt(ObjId),
    /// Cast a card for its bestow cost, as an Aura spell (CR 702.103a).
    CastBestow(ObjId),
    /// Cast a creature card for its mutate cost (CR 702.140a), as a
    /// mutating creature spell targeting a non-Human creature its owner
    /// owns.
    CastMutate(ObjId),
    /// Cast a card for its overload cost (CR 702.96a).
    CastOverload(ObjId),
    /// Cast a card for its awaken cost (CR 702.113a).
    CastAwaken(ObjId),
    /// Cast a card transformed from the graveyard for its disturb cost
    /// (CR 702.146a).
    CastDisturb(ObjId),
    /// Suspend a card from hand (CR 702.62a), a special action.
    Suspend(ObjId),
    /// Foretell a card from hand (CR 702.143a), a special action.
    Foretell(ObjId),
    /// Plot a card from hand (CR 702.170a), a special action.
    Plot(ObjId),
    /// Cast a card with morph or disguise face down as a 2/2 for {3}
    /// (CR 702.37c, 702.168).
    CastFaceDown(ObjId),
    /// Turn a face-down permanent face up for its morph (or disguise, or
    /// manifested creature card's mana) cost: a special action (CR 116.2b).
    TurnFaceUp(ObjId),
    /// Unlock a locked door of a Room permanent by paying its half's mana
    /// cost (CR 709.5e), a special action; `door` 0 is the left half.
    Unlock {
        obj: ObjId,
        door: u8,
    },
    /// Pay a "Players can't search libraries." source's cost to ignore it
    /// until end of turn (Leonin Arbiter: "Any player may pay {2} for that
    /// player to ignore this effect until end of turn."), or a Licid's to
    /// end the effect that made it an Aura; special actions.
    IgnoreSearchBan(ObjId),
    /// A spell's division of damage or counters (CR 601.2d): the amount
    /// for each target of its variable group, in the order chosen; each at
    /// least 1.
    Divide(Vec<u32>),
    /// Cast one of a card's other faces (`CastFace`) for an alternative
    /// cost a permanent gives it (CR 118.9; As Foretold), as `CastAlt` does
    /// the card itself. A card whose `CastAlt` is a way of its own (an
    /// alternative cost, prototype) is cast for a given one as "face"
    /// `GRANTED_WHOLE`, or `GRANTED_PROTOTYPED`.
    CastFaceAlt {
        card: ObjId,
        face: u8,
    },
    /// Cast one of a card's other faces (`CastFace`) without paying its
    /// mana cost, by a static permission, as `CastFree` does the card
    /// itself (Omniscience).
    CastFaceFree {
        card: ObjId,
        face: u8,
    },
}

impl Choice {
    /// The card a priority action plays or casts, by any way of casting
    /// it; `None` for every other choice.
    pub fn card(&self) -> Option<ObjId> {
        match *self {
            Choice::PlayLand(id)
            | Choice::Cast(id)
            | Choice::CastEvoke(id)
            | Choice::CastDash(id)
            | Choice::CastWarp(id)
            | Choice::CastPermitted(id)
            | Choice::CastFlashback(id)
            | Choice::CastEscaped(id)
            | Choice::CastOffered { card: id, .. }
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
            | Choice::CastDisturb(id)
            | Choice::CastFaceDown(id)
            | Choice::CastFace { card: id, .. }
            | Choice::CastFaceAlt { card: id, .. }
            | Choice::CastFaceFree { card: id, .. }
            | Choice::CastHarmonize { card: id, .. } => Some(id),
            _ => None,
        }
    }

    /// Human-readable form using card names from `state`.
    #[allow(clippy::too_many_lines)] // one arm per choice kind
    pub fn describe(&self, state: &GameState) -> String {
        let name = |id: &ObjId| state.name_of(*id).to_string();
        let names = |ids: &[ObjId]| -> String {
            if ids.is_empty() {
                "nothing".to_string()
            } else {
                ids.iter().map(name).collect::<Vec<_>>().join(", ")
            }
        };
        let target = |t: &Target| match t {
            Target::Player(p) => format!("player {}", p.0 + 1),
            Target::Object(id) => name(id),
        };
        match self {
            Choice::Keep => "keep".into(),
            Choice::Mulligan => "mulligan".into(),
            Choice::Bottom(id) => format!("put {} on the bottom", name(id)),
            Choice::Pass => "pass".into(),
            Choice::PlayLand(id) => format!("play {}", name(id)),
            Choice::Cast(id) => format!("cast {}", name(id)),
            Choice::Target(t) => format!("target {}", target(t)),
            Choice::Attackers(set) => format!("attack with {}", names(set)),
            Choice::AddAttacker(id) => format!("add attacker {}", name(id)),
            Choice::Blocks(set) => {
                if set.is_empty() {
                    "no blocks".into()
                } else {
                    set.iter()
                        .map(|(b, a)| format!("{} blocks {}", name(b), name(a)))
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            }
            Choice::AddBlock { blocker, attacker } => {
                format!("{} blocks {}", name(blocker), name(attacker))
            }
            Choice::Done => "done".into(),
            Choice::Division(div) => div
                .iter()
                .map(|(t, n)| format!("{n} to {}", target(t)))
                .collect::<Vec<_>>()
                .join(", "),
            Choice::Discard { def, .. } => format!("discard {}", state.pool.get(*def).name),
            Choice::ScryBottom(ids) => format!("bottom {}", names(ids)),
            Choice::SurveilGraveyard(ids) => format!("graveyard {}", names(ids)),
            Choice::Order(ids) => format!("in the order {}", names(ids)),
            Choice::Trigger(i) => {
                let source = state
                    .pending_triggers
                    .get(*i)
                    .map_or("?", |t| state.name_of_or_lki(t.ability.source));
                format!("put {source}'s trigger on the stack")
            }
            Choice::Replacement { def, .. } => {
                format!("apply {}'s effect", state.pool.get(*def).name)
            }
            Choice::Activate {
                source,
                ability,
                sacrifice,
                discard,
            } => {
                let text = match state.pool.ability(*ability) {
                    AbilityDef::Activated(a) => a.text.as_str(),
                    _ => "?",
                };
                let mut out = format!("activate {}: {text}", name(source));
                // An ability naming its granter without sacrificing it
                // ("Return Trusty Boomerang to its owner's hand").
                let granted_only = matches!(state.pool.ability(*ability),
                    AbilityDef::Activated(a) if a.cost.sacrifice.is_none())
                    && state.pool.ability_names_granter(*ability);
                // "Tap Fishing Pole", "Unattach Leonin Bola".
                let granter_verb = match state.pool.ability(*ability) {
                    AbilityDef::Activated(a)
                        if a.cost.sacrifice == Some(crate::card::SacCost::Granter) =>
                    {
                        match a.cost.chosen {
                            crate::card::ChosenCost::Tap => Some("tapping"),
                            crate::card::ChosenCost::Unattach => Some("unattaching"),
                            _ => None,
                        }
                    }
                    _ => None,
                };
                if let Some(s) = sacrifice
                    && granted_only
                {
                    out = format!("{out} (from {})", name(s));
                } else if let Some(s) = sacrifice
                    && let Some(v) = granter_verb
                {
                    out = format!("{out} ({v} {})", name(s));
                } else if let Some(s) = sacrifice {
                    out = format!("{out} (sacrificing {})", name(s));
                }
                if let Some(c) = discard {
                    out = format!("{out} (discarding {})", name(c));
                }
                out
            }
            Choice::X(n) => format!("X = {n}"),
            Choice::Divide(parts) => format!(
                "divide {}",
                parts
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Choice::CastEvoke(id) => format!("cast {} for its evoke cost", name(id)),
            Choice::CastDash(id) => format!("cast {} for its dash cost", name(id)),
            Choice::CastWarp(id) => format!("cast {} for its warp cost", name(id)),
            Choice::CastPermitted(id) => format!("cast {} by a permission", name(id)),
            Choice::CastFlashback(id) => {
                format!("cast {} for the flashback cost given to it", name(id))
            }
            Choice::CastEscaped(id) => format!("cast {} with the escape given to it", name(id)),
            Choice::CastFree(id) => format!("cast {} without paying its mana cost", name(id)),
            Choice::CastFreePrototyped(id) => {
                format!("cast {} prototyped without paying its mana cost", name(id))
            }
            Choice::CastSneak(id) => format!("cast {} for its sneak cost", name(id)),
            Choice::CastImpending(id) => format!("cast {} for its impending cost", name(id)),
            Choice::CastWebSlinging(id) => {
                format!("cast {} for its web-slinging cost", name(id))
            }
            Choice::CastHarmonize {
                card,
                tap,
                face,
                given,
            } => {
                let of = face
                    .and_then(|i| {
                        let main = state.pool.get(state.objects.get(*card)?.def);
                        main.faces.get(usize::from(i))
                    })
                    .map_or_else(|| name(card), |f| state.pool.get(*f).name.clone());
                let cost = if *given {
                    "the harmonize cost given to it"
                } else {
                    "its harmonize cost"
                };
                match tap {
                    None => format!("cast {of} for {cost}"),
                    Some(c) => format!("cast {of} for {cost}, tapping {}", name(c)),
                }
            }
            Choice::CastOffered { card, how } => {
                let how = match how {
                    crate::state::AltCast::Free => " without paying its mana cost",
                    crate::state::AltCast::Granted => " for an alternative cost",
                    _ => "",
                };
                format!("cast {} with its offering{how}", name(card))
            }
            Choice::CastAlt(id) => format!("cast {} for its alternative cost", name(id)),
            Choice::CastBestow(id) => format!("cast {} for its bestow cost", name(id)),
            Choice::CastMutate(id) => format!("cast {} for its mutate cost", name(id)),
            Choice::CastOverload(id) => format!("cast {} for its overload cost", name(id)),
            Choice::CastAwaken(id) => format!("cast {} for its awaken cost", name(id)),
            Choice::CastDisturb(id) => format!("cast {} for its disturb cost", name(id)),
            Choice::Suspend(id) => format!("suspend {}", name(id)),
            Choice::Foretell(id) => format!("foretell {}", name(id)),
            Choice::Plot(id) => format!("plot {}", name(id)),
            Choice::CastFaceDown(id) => {
                let card = state
                    .objects
                    .get(*id)
                    .map_or("?", |o| state.pool.get(o.card).name.as_str());
                format!("cast {card} face down")
            }
            Choice::TurnFaceUp(id) => {
                let card = state
                    .objects
                    .get(*id)
                    .map_or("?", |o| state.pool.get(o.card).name.as_str());
                format!("turn {card} face up")
            }
            Choice::Unlock { obj, door } => {
                let doors = state.objects.get(*obj).and_then(|o| {
                    let d = state.pool.get(o.def).doors.as_deref()?;
                    Some((d, d.unlocked(o.def)[usize::from(*door)]))
                });
                let half = doors.map_or("?", |(d, _)| state.pool.get(d.half(*door)).name.as_str());
                // "Lock or unlock a door": an open one is offered to be
                // locked.
                let verb = if doors.is_some_and(|(_, open)| open) {
                    "lock"
                } else {
                    "unlock"
                };
                format!("{verb} {half}")
            }
            Choice::IgnoreSearchBan(id) => {
                let card = state
                    .objects
                    .get(*id)
                    .map_or("?", |o| state.pool.get(o.card).name.as_str());
                format!("pay to ignore {card}")
            }
            Choice::Color(c) => format!("{c:?}").to_lowercase(),
            Choice::Colorless => "colorless".into(),
            Choice::TapForMana { source, mana } => {
                format!("tap {} for {}", name(source), mana_symbol(*mana))
            }
            Choice::SpendMana { mana, restricted } => format!(
                "spend {}{} from the mana pool",
                if *restricted { "restricted " } else { "" },
                mana_symbol(*mana)
            ),
            Choice::ActivateForMana(a) => format!("activate {} for mana", name(&a.source)),
            Choice::Subtype(s) => state.pool.subtype_name(*s).to_string(),
            Choice::CastFace { card, face } => {
                let name = state
                    .objects
                    .get(*card)
                    .and_then(|o| state.pool.get(o.def).faces.get(*face as usize))
                    .map(|f| state.pool.get(*f));
                match name {
                    // A modal double-faced card's land face (CR 712.12).
                    Some(f) if f.is_land() => format!("play {}", f.name),
                    Some(f) => format!("cast {}", f.name),
                    None => "cast ?".to_string(),
                }
            }
            Choice::CastFaceAlt {
                card,
                face: GRANTED_WHOLE,
            } => format!("cast {} for a given alternative cost", name(card)),
            Choice::CastFaceAlt {
                card,
                face: GRANTED_PROTOTYPED,
            } => format!(
                "cast {} prototyped for a given alternative cost",
                name(card)
            ),
            Choice::CastFaceAlt { card, face } => {
                let face = Choice::CastFace {
                    card: *card,
                    face: *face,
                };
                format!("{} for an alternative cost", face.describe(state))
            }
            Choice::CastFaceFree { card, face } => {
                let face = Choice::CastFace {
                    card: *card,
                    face: *face,
                };
                format!("{} without paying its mana cost", face.describe(state))
            }
            Choice::AttackTarget(t) => format!("attack {}", target(t)),
            Choice::Sacrifice(id) => format!("sacrifice {}", name(id)),
            Choice::KeepLegend { def, age, .. } => {
                let name = &state.pool.get(*def).name;
                if *age == 0 {
                    format!("keep the oldest {name}")
                } else {
                    format!("keep {name} (#{} by age)", age + 1)
                }
            }
            Choice::Mode(i) => format!("mode {}", i + 1),
            Choice::Accept => "yes".into(),
            Choice::Decline => "no".into(),
            // By its own name, which a copy may have kept ("except his name
            // is Chameleon, Master of Disguise").
            Choice::CopyOf { obj, def } => {
                let name = if state.objects.get(*obj).is_some() {
                    state.name_of(*obj)
                } else {
                    state.pool.get(*def).name.as_str()
                };
                format!("copy {name}")
            }
            Choice::NoCopy => "copy nothing".into(),
        }
    }
}

/// One mana as a symbol: `{G}`.
pub(crate) const fn mana_symbol(m: crate::mana::Mana) -> &'static str {
    use crate::mana::{Color, Mana};
    match m {
        Mana::Colored(Color::White) => "{W}",
        Mana::Colored(Color::Blue) => "{U}",
        Mana::Colored(Color::Black) => "{B}",
        Mana::Colored(Color::Red) => "{R}",
        Mana::Colored(Color::Green) => "{G}",
        _ => "{C}",
    }
}

/// A `Debug` name in words: `PlusOnePlusOne` is "plus one plus one".
pub(crate) fn words(debug: &str) -> String {
    let mut out = String::new();
    for (i, ch) in debug.chars().enumerate() {
        if ch.is_uppercase() && i > 0 {
            out.push(' ');
        }
        out.extend(ch.to_lowercase());
    }
    out
}

/// A kind of counter as a label for choosing it: "+1/+1 counter".
pub(crate) fn counter_label(k: crate::card::CounterKind) -> String {
    use crate::card::CounterKind as K;
    match k {
        K::PlusOnePlusOne => "+1/+1 counter".to_string(),
        K::MinusOneMinusOne => "-1/-1 counter".to_string(),
        k => format!("{} counter", words(&format!("{k:?}"))),
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Decision {
    pub player: PlayerId,
    pub kind: DecisionKind,
    /// Exhaustive list of legal choices. Never empty.
    pub options: Vec<Choice>,
    /// What each option means, where the choice alone doesn't say (a
    /// `Choice::Mode` that stands for "discard a card" or "a +1/+1
    /// counter"): one for each option, or empty. Read through
    /// `describe_option`.
    #[serde(default)]
    pub labels: Vec<String>,
}

impl Decision {
    /// Labels, by name, the options that are objects `before` doesn't have:
    /// what the action itself made before asking (a token created, then
    /// "populate"), as it is in `after`; and the permanents whose name the
    /// action has changed (one that stopped being a copy as Metamorphic
    /// Alteration left). `before` is the state shown while the question is
    /// open. Options labeled already keep their labels.
    pub(crate) fn label_new_objects(&mut self, before: &GameState, after: &GameState) {
        for (i, c) in self.options.iter().enumerate() {
            let Choice::Target(Target::Object(id)) = c else {
                continue;
            };
            let Some(now) = after.obj(*id) else {
                continue;
            };
            if let Some(was) = before.obj(*id)
                && (was.def == now.def
                    || was.zone != crate::state::Zone::Battlefield
                    || now.zone != crate::state::Zone::Battlefield
                    || after.pool.is_face_down(was.def)
                    || after.pool.is_face_down(now.def)
                    || before.name_of(*id) == after.name_of(*id))
            {
                continue;
            }
            if self.labels.is_empty() {
                self.labels = vec![String::new(); self.options.len()];
            }
            if let Some(l) = self.labels.get_mut(i).filter(|l| l.is_empty()) {
                *l = after.name_of(*id).to_string();
            }
        }
    }

    /// Option `i` in words a player can choose by: its label if the
    /// question gave one, a mode's own text for a modal spell or ability
    /// (the whole set, for "choose one or more"), an additional cost's
    /// text, and otherwise `Choice::describe`.
    pub fn describe_option(&self, i: usize, state: &GameState) -> String {
        if let Some(l) = self.labels.get(i).filter(|l| !l.is_empty()) {
            return l.clone();
        }
        let Some(c) = self.options.get(i) else {
            return String::new();
        };
        match (self.kind, c) {
            (DecisionKind::LoopCount, Choice::X(1)) => return "repeat the loop 1 time".into(),
            (DecisionKind::LoopCount, Choice::X(n)) => {
                return format!("repeat the loop {n} times");
            }
            (DecisionKind::LoopResponse { .. }, Choice::X(n)) => {
                return format!("get priority after {n}");
            }
            _ => {}
        }
        // The current order is the first option.
        if let (DecisionKind::ScryOrder { .. }, Choice::Order(ids), 0) = (self.kind, c, i) {
            let names: Vec<&str> = ids.iter().map(|id| state.name_of(*id)).collect();
            return format!("keep the current order: {}", names.join(", "));
        }
        if let (DecisionKind::ChooseMode { spell }, Choice::Mode(m)) = (self.kind, c)
            && let Some(mode) = state.modes_of(spell).and_then(|ms| ms.get(*m))
            && !mode.text.is_empty()
        {
            return match &mode.name {
                Some(name) => format!("{name} — {}", mode.text),
                None => mode.text.clone(),
            };
        }
        // An unlabeled numbered option: at least whose it is and that the
        // numbers follow the card's printed order.
        if let Choice::Mode(m) = c {
            let nth = ["first", "second", "third", "fourth", "fifth", "sixth"];
            let nth = nth
                .get(*m)
                .map_or_else(|| format!("#{}", m + 1), |s| (*s).to_string());
            match self.kind {
                DecisionKind::ChooseOption { def } | DecisionKind::PayOrCounter { def } => {
                    let name = &state.pool.get(def).name;
                    return format!("the {nth} option in {name}'s text");
                }
                DecisionKind::ChooseAdditionalCost { spell } => {
                    let text = state
                        .objects
                        .get(spell)
                        .and_then(|o| state.pool.get(o.def).additional_text.get(*m));
                    if let Some(text) = text.filter(|t| !t.is_empty()) {
                        return format!("pay the additional cost: {text}");
                    }
                    let name = state.name_of(spell);
                    return format!("pay the {nth} of {name}'s additional costs");
                }
                _ => {}
            }
        }
        c.describe(state)
    }

    /// The question in words, for a player who can't read `kind`: what is
    /// being decided, and for which card.
    #[allow(clippy::too_many_lines)] // one arm per kind
    pub fn question(&self, state: &GameState) -> String {
        use DecisionKind as K;
        let obj = |id: ObjId| state.name_of_or_lki(id).to_string();
        let card = |def: CardRef| state.pool.get(def).name.clone();
        match self.kind {
            K::Mulligan => "Keep your opening hand or mulligan.".into(),
            K::Bottom => "Put a card from your hand on the bottom of your library.".into(),
            K::PriorityAction => "You have priority: take an action or pass.".into(),
            K::ChooseTarget { spell, index } | K::CopyTarget { spell, index } => {
                format!("Choose target {} of {}.", index + 1, obj(spell))
            }
            K::DeclareAttackers => "Declare attackers.".into(),
            K::DeclareBlockers => "Declare blockers.".into(),
            K::AssignCombatDamage { attacker } => {
                format!(
                    "Divide {}'s combat damage (what an option leaves over is divided next).",
                    obj(attacker)
                )
            }
            K::Discard => "Discard down to your maximum hand size.".into(),
            K::OrderTriggers => "Several of your abilities triggered. Choose the one to put on \
                the stack next; the one chosen first resolves last."
                .into(),
            K::ChooseReplacement => {
                "Several replacement effects apply. Choose the one to apply first.".into()
            }
            K::LegendRule => "Legend rule: choose which permanent to keep.".into(),
            K::ChooseMode { spell } => format!("Choose what {} does.", obj(spell)),
            K::YouMay { def } => format!("{}: its effect is optional. Do it?", card(def)),
            K::ChooseCopy => "Choose what this enters as a copy of.".into(),
            K::ChooseX { spell } => format!("Choose the value of X for {}.", obj(spell)),
            K::ChooseSacrifice { spell } => {
                format!("Choose what to sacrifice as a cost of {}.", obj(spell))
            }
            K::ChooseDiscardCost { spell } => {
                format!("Choose a card to discard as a cost of {}.", obj(spell))
            }
            K::ChooseAttackTarget { attacker } => {
                format!("Choose what {} attacks.", obj(attacker))
            }
            K::Scry { count } if count > SCRY_SUBSETS_MAX => {
                format!("Scry {count}: choose a card to put on the bottom, or none for the rest.")
            }
            K::Scry { count } => format!("Scry {count}: choose the cards to put on the bottom."),
            K::Surveil { count } if count > SCRY_SUBSETS_MAX => format!(
                "Surveil {count}: choose a card to put into your graveyard, or none for the rest."
            ),
            K::Surveil { count } => {
                format!("Surveil {count}: choose the cards to put into your graveyard.")
            }
            K::ScryOrder { bottom: true } => "Choose the order of the cards going to the bottom \
                of the library, the first named nearest the top."
                .into(),
            K::ScryOrder { bottom: false } => "Choose the order of the cards going back on top \
                of the library, the first named on top."
                .into(),
            K::ChooseColor => "Choose a color.".into(),
            K::ChooseType => "Choose a type.".into(),
            K::Edict => "Choose a permanent to sacrifice.".into(),
            K::SearchLibrary => "Choose a card from those you are looking at.".into(),
            K::PayOrCounter { def } => format!("{}: choose whether to pay.", card(def)),
            K::TopOrBottom { def } => format!(
                "Put {} on top of your library (yes) or on the bottom (no)?",
                card(def)
            ),
            K::ChooseAdditionalCost { spell } => {
                format!("Choose which additional cost to pay for {}.", obj(spell))
            }
            K::Kicker { spell } => format!("Pay the kicker cost of {}?", obj(spell)),
            K::Buyback { spell } => format!("Pay the buyback cost of {}?", obj(spell)),
            K::Offspring { spell } => format!("Pay the offspring cost of {}?", obj(spell)),
            K::Bargain { spell } => format!("Bargain {}? Choose what to sacrifice.", obj(spell)),
            K::Casualty { spell } => {
                format!(
                    "Pay the casualty cost of {}? Choose what to sacrifice.",
                    obj(spell)
                )
            }
            K::Multikicker { spell } => {
                format!("Choose how many times to kick {}.", obj(spell))
            }
            // The mana paid for counters (Chorus of the Conclave).
            K::Replicate { spell } if state.replicate_is_counters(spell) => {
                format!(
                    "Choose how much mana to pay as you cast {} for that many +1/+1 counters.",
                    obj(spell)
                )
            }
            K::Replicate { spell } => {
                format!("Choose how many times to replicate {}.", obj(spell))
            }
            K::Teamwork { spell } => format!("Cast {} using teamwork?", obj(spell)),
            K::Gift { spell } => format!("Promise a gift as you cast {}?", obj(spell)),
            K::OptionalCost { spell } => {
                format!("Pay the optional additional cost of {}?", obj(spell))
            }
            K::PutFromHand => "Choose a card from your hand to put onto the battlefield.".into(),
            K::RevealHandOrTop => {
                "Choose a card to reveal from your hand or the top of your library.".into()
            }
            K::CastFromExile { card } => format!("Cast {} now?", obj(card)),
            K::Divide { spell } => {
                format!("Divide the amount of {} among its targets.", obj(spell))
            }
            K::ChooseCard => "Make a choice for the effect that is happening.".into(),
            K::ChooseOption { def } => format!("{}: choose one.", card(def)),
            K::Splice { spell } => format!("Choose a card to splice onto {}.", obj(spell)),
            K::Conspire { spell } => format!("Conspire {}?", obj(spell)),
            K::FormBand { leader } => {
                format!("Choose an attacker to join {}'s band.", obj(leader))
            }
            K::PhyrexianLife { spell } => format!(
                "Choose how many Phyrexian mana symbols of {} to pay with 2 life each.",
                obj(spell)
            ),
            K::PayMana { spell } if state.obj(spell).is_some() => {
                format!("Choose how to pay for {}.", obj(spell))
            }
            K::PayMana { .. } => "Choose how to pay the cost.".into(),
            K::LoopCount => format!(
                "You have done the same things twice and used nothing up: a loop. Choose how \
                 many more times to repeat it, up to {n} (\"repeat the loop {n} times\").",
                n = self.options.len() - 1
            ),
            K::LoopResponse { count } => format!(
                "Your opponent would repeat a loop {count} times. Accept, or get priority \
                 after a smaller number of times, from 0 (\"get priority after 0\"); you must \
                 then do something other than pass if you can."
            ),
            K::LoopPlace { .. } => "Choose when to get priority.".into(),
        }
    }

    /// A priority decision with nothing to do: besides passing, only mana
    /// abilities that tap their source and do nothing else, with no way
    /// for the mana to matter (nothing watches the tapping, and no player
    /// keeps unspent mana). Returns the pass. A harness may take it
    /// without asking the player.
    pub fn idle_pass(&self, state: &GameState) -> Option<ChoiceId> {
        if self.kind != DecisionKind::PriorityAction
            || state.mana_trigger_sources > 0
            || state.players.iter().enumerate().any(|(i, p)| {
                p.keep_red_turn || state.kept_mana(PlayerId(u8::try_from(i).unwrap_or(0))) != 0
            })
        {
            return None;
        }
        let tap_only = crate::card::Cost {
            tap: true,
            ..crate::card::Cost::default()
        };
        let idle = self.options.iter().all(|c| match c {
            Choice::Pass | Choice::TapForMana { .. } => true,
            Choice::Activate {
                ability,
                sacrifice: None,
                discard: None,
                ..
            } => matches!(
                state.pool.ability(*ability),
                AbilityDef::Activated(a)
                    if a.targets.is_empty()
                        && a.cost == tap_only
                        && !a.effects.is_empty()
                        && a.effects.iter().all(|e| {
                            e.adds_mana() && !matches!(e, crate::card::Effect::Instead { .. })
                        })
            ),
            _ => false,
        });
        if !idle {
            return None;
        }
        self.options
            .iter()
            .position(|c| *c == Choice::Pass)
            .and_then(|i| ChoiceId::try_from(i).ok())
    }

    /// How many of the options an interface lists. All of them, except
    /// for a choice among every card name (CR 201.4), whose first options
    /// are the names the chooser knows, and for a loop's numbers; any other
    /// option is still legal and can be given by its text.
    pub fn listed(&self) -> usize {
        if matches!(
            self.kind,
            DecisionKind::LoopCount | DecisionKind::LoopResponse { .. }
        ) {
            return self.options.len().min(Self::LOOP_HEAD);
        }
        if self.options.len() > Self::LONG {
            Self::HEAD
        } else {
            self.options.len()
        }
    }

    /// More options than this are not all listed.
    pub const LONG: usize = 1000;
    /// How many of a long list's options are listed.
    pub const HEAD: usize = 60;
    /// How many of a loop's options are: the answer that isn't a number,
    /// and the first ten numbers.
    pub const LOOP_HEAD: usize = 11;

    /// What to say after a list that `listed` cut short: how many options
    /// are left out and how to give one.
    pub fn unlisted_note(&self) -> Option<String> {
        let n = self.options.len() - self.listed();
        (n > 0).then(|| match self.kind {
            DecisionKind::LoopCount | DecisionKind::LoopResponse { .. } => {
                format!("... and {n} more: any larger number, written the same way.")
            }
            _ => format!(
                "... and {n} more: any other card name is legal; give it as \"name <card name>\"."
            ),
        })
    }

    /// The listed options, as `describe_option`.
    pub fn describe_listed(&self, state: &GameState) -> Vec<String> {
        (0..self.listed())
            .map(|i| self.describe_option(i, state))
            .collect()
    }

    /// The option whose text is `text` (ignoring case), for an answer
    /// given in words; a card name alone stands for "name <card>".
    pub fn option_by_text(&self, text: &str, state: &GameState) -> Option<usize> {
        let t = text.trim();
        (0..self.options.len()).find(|i| {
            let o = self.describe_option(*i, state);
            o.eq_ignore_ascii_case(t)
                || o.strip_prefix("name ")
                    .is_some_and(|n| n.eq_ignore_ascii_case(t))
        })
    }

    /// Every option, as `describe_option`.
    pub fn describe_options(&self, state: &GameState) -> Vec<String> {
        (0..self.options.len())
            .map(|i| self.describe_option(i, state))
            .collect()
    }
}

#[derive(Clone, Debug)]
pub enum StepResult {
    Decision(Decision),
    Over(GameResult),
}

impl StepResult {
    pub fn decision(&self) -> Option<&Decision> {
        match self {
            StepResult::Decision(d) => Some(d),
            StepResult::Over(_) => None,
        }
    }

    pub fn is_over(&self) -> bool {
        matches!(self, StepResult::Over(_))
    }
}
