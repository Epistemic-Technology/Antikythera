//! Pending decisions: what the engine is waiting for. `Flow` records
//! where it is between decisions, with what has been chosen so far;
//! `MidDecision` records a question met in the middle of an action, which
//! the `Engine` answers by replaying the action. `state` re-exports
//! everything here.

use super::{Target, Zone};
use crate::decision::{ChoiceId, Decision};
use crate::ids::{ObjId, PlayerId};

/// A decision taken in the middle of applying an event (CR 616.1: which
/// of several replacement effects applies first). The engine cannot pause
/// there, so it records the question, lets a default stand, and the
/// `Engine` rolls the action back and replays it with the answer.
#[derive(Clone, Debug, Default)]
pub struct MidDecision {
    /// Answers to consume on a replay, in order.
    pub answers: Vec<ChoiceId>,
    pub next: usize,
    /// The first unanswered question met during this action.
    pub pending: Option<Decision>,
    /// The `Engine` took a snapshot before this action, so a question can
    /// be asked and the action replayed. Without one a question can't be
    /// put: the first option stands (`GameState::choose_mid`).
    pub armed: bool,
    /// The cards in libraries and hands the player asked `pending` had
    /// seen as it was asked: what the action showed them before the
    /// question ("look at the top seven cards of your library. Then you
    /// may sacrifice a creature."), kept in the state put back while it
    /// is open. Each with the zone it was seen in.
    pub seen: Vec<(crate::ids::ObjId, Zone)>,
}

/// Where the engine is between decisions.
#[derive(Clone, Debug)]
pub enum Flow {
    /// Mulligan round: each player who has not kept decides in turn order.
    Mulligan {
        /// Players who have kept (permanently).
        kept: [bool; 2],
        /// Players who chose to mulligan this round.
        mulled: [bool; 2],
        /// Players who have decided this round.
        decided: [bool; 2],
        current: PlayerId,
    },
    /// Players who mulliganed put cards on the bottom, one decision each.
    Bottoming {
        current: PlayerId,
        remaining: u8,
    },
    /// Before the first turn (CR 103.6a): each player in turn may begin the
    /// game with "If this card is in your opening hand" cards on the
    /// battlefield, one question per card; `asked` are those decided.
    OpeningHand {
        asked: Vec<ObjId>,
    },
    /// "If you do, exile a card from your hand." (Gemstone Caverns, CR
    /// 103.6a): `player` chooses the card, then the opening-hand
    /// questions go on.
    OpeningHandExile {
        asked: Vec<ObjId>,
        player: PlayerId,
    },
    /// The untap step (CR 502.3): the active player decides, one question
    /// per tapped permanent with "You may choose not to untap this
    /// creature during your untap step", whether it stays tapped; `asked`
    /// are those decided, `keep` those that stay tapped.
    ChoosingUntap {
        asked: Vec<ObjId>,
        keep: Vec<ObjId>,
    },
    /// The untap step under "each player chooses artifact, creature, or
    /// land during their untap step. That player can untap only
    /// permanents of the chosen type this step." (Storage Matrix, CR
    /// 502.3): the active player chooses once for each such ability
    /// (`PlayerStaticKind::UntapChosenType`); `chosen` are the types chosen
    /// so far, then the untap goes on with what isn't of every one kept
    /// tapped.
    ChoosingUntapType {
        chosen: Vec<crate::card::CardType>,
    },
    /// Several effects would skip the step or phase that `next` begins
    /// (`extra`: an additional step, CR 500.9): the active player chooses
    /// which does (CR 614.10, 616.1), `Choice::Replacement`.
    ChoosingSkip {
        next: crate::turn::Step,
        extra: bool,
    },
    /// Perform the turn-based actions of the current step.
    BeginStep,
    /// `priority` holds priority and must act.
    Priority,
    /// Choosing targets for a spell being cast (CR 601.2c) or an ability
    /// being activated (CR 602.2b); `sacrifice` is the permanent chosen for
    /// a "sacrifice a Goblin" cost, paid once targets are chosen.
    Casting {
        spell: ObjId,
        next_target: usize,
        sacrifice: Option<ObjId>,
        /// The card chosen for a "discard a card" cost, once chosen.
        discard: Option<ObjId>,
    },
    DeclareAttackers {
        chosen: Vec<ObjId>,
        incremental: bool,
    },
    DeclareBlockers {
        chosen: Vec<(ObjId, ObjId)>,
        incremental: bool,
    },
    /// Combat damage assignments still needing a player's division: the
    /// first of `queue` divides now. With too many divisions to list
    /// (`MAX_DIVISION_OPTIONS`) it is asked a recipient at a time; `given`
    /// is what those asked about get.
    AssignDamage {
        queue: Vec<ObjId>,
        assigned: Vec<DamageAssignment>,
        given: Vec<(Target, u32)>,
    },
    /// Cleanup discard to maximum hand size (CR 514.1).
    Discarding,
    /// `player` controls several triggered abilities waiting to go on the
    /// stack and chooses their order (CR 603.3b).
    OrderTriggers {
        player: PlayerId,
    },
    /// Choosing the mode of a modal spell being cast (CR 601.2b), before
    /// its targets.
    ChoosingMode {
        spell: ObjId,
        /// An activated ability's: what its cost chose (as `ChoosingX`).
        sacrifice: Option<ObjId>,
        discard: Option<ObjId>,
    },
    /// Choosing X for a spell being cast (CR 601.2b), after the mode and
    /// before targets, or for an activated ability with {X} in its cost
    /// (CR 602.2b), with the permanent or card its cost chose.
    ChoosingX {
        spell: ObjId,
        sacrifice: Option<ObjId>,
        discard: Option<ObjId>,
    },
    /// Turning a face-down permanent face up for a morph cost that
    /// discards a card or returns a permanent (CR 702.37e): the player
    /// chooses which.
    TurningFaceUp {
        obj: ObjId,
    },
    /// Turning a manifested or cloaked permanent with morph or disguise
    /// face up (CR 701.40c, 701.58c): the player chooses its morph cost
    /// (the first option) or its mana cost, when both can be paid.
    ChoosingFaceUpCost {
        obj: ObjId,
    },
    /// Suspending a card with "Suspend X" (CR 702.62a): the player chooses
    /// X (1 or more) before paying.
    Suspending {
        card: ObjId,
    },
    /// Choosing whether to pay a spell's kicker (CR 702.33), after the mode
    /// and before X.
    ChoosingKicker {
        spell: ObjId,
    },
    /// Choosing the creature type of a spell's targets (Selective Snare),
    /// after X and before the targets.
    ChoosingTargetType {
        spell: ObjId,
        sacrifice: Option<ObjId>,
        discard: Option<ObjId>,
    },
    /// Choosing whether to promise a gift (CR 702.174a), after the kicker.
    ChoosingGift {
        spell: ObjId,
    },
    /// Choosing which of a spell's two additional costs to pay
    /// ("sacrifice a creature or pay {3}", CR 601.2b), after the mode.
    ChoosingAdditional {
        spell: ObjId,
    },
    /// Choosing whether to pay a spell's buyback cost (CR 702.27), after
    /// kicker and before X.
    ChoosingBuyback {
        spell: ObjId,
    },
    /// Choosing whether to pay a spell's offspring cost (CR 702.175a),
    /// after buyback and before X.
    ChoosingOffspring {
        spell: ObjId,
    },
    /// Choosing whether to bargain a spell, and what to sacrifice (CR
    /// 702.166a), after offspring and before X.
    ChoosingBargain {
        spell: ObjId,
    },
    /// Choosing whether to pay a spell's casualty cost, and what to
    /// sacrifice (CR 702.153a), after bargain: once for each instance (CR
    /// 702.153b), this one `Engine::spell_casualties`' `instance`.
    ChoosingCasualty {
        spell: ObjId,
        instance: u8,
    },
    /// "Casualty X" (Ob Nixilis, the Adversary; CR 702.153a): X chosen,
    /// up to `max`, the power of the creature sacrificed for it.
    ChoosingCasualtyX {
        spell: ObjId,
        instance: u8,
        max: u32,
    },
    /// Choosing how many times to pay a spell's multikicker cost (CR
    /// 702.33c), where a kicker is chosen.
    ChoosingMultikicker {
        spell: ObjId,
    },
    /// Choosing how many times to pay a spell's replicate cost (CR
    /// 702.56a), after offspring: that of the `instance`th of its
    /// instances, each paid on its own (702.56b).
    ChoosingReplicate {
        spell: ObjId,
        instance: u8,
    },
    /// Choosing whether to cast a spell using teamwork, after casualty.
    ChoosingTeamwork {
        spell: ObjId,
    },
    /// Choosing whether to pay a spell's optional additional cost, after
    /// teamwork.
    ChoosingOptionalCost {
        spell: ObjId,
    },
    /// Choosing whether to conspire a spell (CR 702.78a), after bargain:
    /// once for each instance (CR 702.78b), `asked` of them so far, then
    /// (`picking`) the `left` creatures still to choose, two for each
    /// instance taken.
    ChoosingConspire {
        spell: ObjId,
        asked: u8,
        left: u8,
        picking: bool,
    },
    /// Choosing how many Phyrexian mana symbols of a spell to pay with
    /// life (CR 601.2b), as its total cost is paid, with the permanent or
    /// card its additional cost chose.
    ChoosingPhyrexian {
        spell: ObjId,
        sacrifice: Option<ObjId>,
        discard: Option<ObjId>,
    },
    /// Choosing whether the mana of `source` that makes the spell
    /// uncounterable (Cavern of Souls) pays for it, as its total cost is
    /// paid (CR 601.2g-h), when other mana could pay instead.
    ChoosingUncounterable {
        spell: ObjId,
        source: ObjId,
        sacrifice: Option<ObjId>,
        discard: Option<ObjId>,
    },
    /// Choosing cards to splice onto an Arcane spell (CR 702.47a), one at
    /// a time, after bargain and before X.
    ChoosingSplice {
        spell: ObjId,
    },
    /// Choosing hand cards for "you may exile any number of white cards
    /// from your hand" (`CardDef::hand_exile_less`), one at a time, after
    /// splice and before X.
    ChoosingHandExile {
        spell: ObjId,
    },
    /// Attackers declared; each chooses the player or planeswalker it
    /// attacks (CR 508.1a) when the defender controls a planeswalker.
    AttackTargets {
        chosen: Vec<(ObjId, Target)>,
        remaining: Vec<ObjId>,
    },
    /// Attackers declared; the attacking player forms bands (CR 702.22c):
    /// `band` is the one being formed, its leader (with banding) first;
    /// `led` the attackers that have led one.
    FormBands {
        band: Vec<ObjId>,
        led: Vec<ObjId>,
    },
    /// All players passed with an empty stack: the step ends.
    EndStep,
    GameOver,
}

#[derive(Clone, Debug)]
pub struct DamageAssignment {
    pub source: ObjId,
    pub target: Target,
    pub amount: u32,
}
