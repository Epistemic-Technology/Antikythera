//! Conditions in the syntax tree: what a static ability, a trigger, a
//! conditional sentence or an `instead` sentence checks (`StaticCond`,
//! `TrigCond`, `InsteadCond`, `ThisWayCond`), and how the check is worded.
//! `Tally` stays in `ast.rs`: it is a count (`CountExpr::Tally`) as much
//! as a condition. Everything here is re-exported from `ast`, which is the
//! path the other modules use.

use antikythera_core::card::{Condition, CounterKind};
use serde::Serialize;

use super::{CountExpr, Filter, Tally, TargetCheck};

/// An intervening "if" (CR 603.4): one of the engine's trigger conditions,
/// or a static condition ("if you control an artifact").
#[derive(Clone, Eq, PartialEq, Debug, Serialize)]
#[allow(clippy::large_enum_variant)]
pub enum TrigCond {
    Core(Condition),
    /// `if defender most life` after `whenever this attacks`: "Whenever
    /// this creature attacks the player with the most life or tied for
    /// most life" (Preacher of the Schism).
    DefenderMostLife,
    /// `if it underpaid` after a cast trigger: "if the amount of mana spent
    /// to cast it was less than its mana value" (Tokka & Rahzar, Terrible
    /// Twos; `StaticCondition::TriggerIs` with `StatusQuals::underpaid`).
    Underpaid,
    Static(StaticCond),
    /// `while <condition>` after an attack or block trigger: judged only as
    /// the event happens ("Whenever this creature attacks while you control
    /// two or more artifacts, ...").
    While(StaticCond),
    /// `while in graveyard` after a `triggered from graveyard` ability's
    /// trigger: "while this card is in your graveyard" (Furious
    /// Forebear). Wording only: such an ability works only from there.
    InGraveyard,
    /// `if in graveyard`: ", if this card is in your graveyard, you may
    /// return this card to your hand" (Auntie's Snitch). An intervening
    /// "if", checked again as the ability resolves (CR 603.4).
    InGraveyardIf,
    /// `if this creature in graveyard`: the same, printed ", if this
    /// creature is in your graveyard" (Genesis's older wording).
    InGraveyardIfCreature,
    /// `if in graveyard or on battlefield` after a `triggered from
    /// graveyard` ability's trigger: ", if Firemane Angel is in your
    /// graveyard or on the battlefield" (the card's name). The ability
    /// works from both zones (`Condition::AlsoOnBattlefield`).
    OrBattlefield,
    /// `only if on battlefield or in graveyard and <condition>` after a
    /// `triggered from graveyard` ability's trigger: the ability works
    /// from both zones, and from the graveyard only while the condition
    /// holds, judged as it triggers. Prints "This ability triggers only if
    /// Quakebringer is on the battlefield or if Quakebringer is in your
    /// graveyard and you control a Giant." after the effects.
    OrBattlefieldOnly(StaticCond),
    /// `if suspended` / `if exiled` after a `triggered from exile` ability's
    /// trigger: ", if this card is suspended" (`StaticCondition::
    /// SourceSuspended`, CR 702.62b), ", if this card is exiled"
    /// (`SourceExiled`). With `it` (`if suspended it`), the effects name the
    /// card "it" ("remove a time counter from it", Deep-Sea Kraken).
    ExileIf {
        suspended: bool,
        it: bool,
    },
    /// `if exiled with egg counter` after a `triggered from exile`
    /// ability's trigger: ", if this card is exiled with an egg counter on
    /// it" (Darigaaz Reincarnated): exiled, with one or more counters of
    /// that kind.
    ExiledWithCounter(antikythera_core::card::CounterKind),
    /// `while exiled` after a `triggered from exile` ability's trigger:
    /// "while it's exiled" (Aeon Chronicler). Wording only: such an
    /// ability works only from there.
    InExile,
    /// `if it had counter`, `if it had one or more counters`: the core
    /// `TriggerHadCounters` ("if it had counters on it") printed "if it had
    /// a counter on it" (Leader's Talent) or "if it had one or more
    /// counters on it" (Ambitious Augmenter).
    HadCounter {
        one_or_more: bool,
    },
    /// `if its power or toughness greater than this`: the core `Evolves`
    /// printed "if its power is greater than this creature's power or its
    /// toughness is greater than this creature's toughness" (Sharp-Eyed
    /// Rookie).
    Outstats,
    /// An intervening "if" on the triggering object as it is
    /// (`StaticCondition::TriggerIs`): `if it's creature` ("if it's a
    /// creature", Trail of Mystery), `if that creature is 1/1` (Sigil
    /// Captain), `if it has one or more oil counters` ("if it has one or
    /// more oil counters on it", Ichorplate Golem).
    ItIs(ItIs),
    /// `if that creature power or toughness greater than this`: the same,
    /// printed "if that creature has greater power or toughness than this
    /// creature" (Evolving Adaptive; evolve's reminder wording).
    OutstatsThat,
    /// `if its toughness was less than 1` (also `power`, `mana value`; `N
    /// or less`, `N or greater`): the triggering object as it last existed
    /// (`StaticCondition::TriggerIs`, Massacre Girl, Known Killer).
    ItsStat {
        stat: ItStat,
        cmp: antikythera_core::card::Cmp,
        /// `less than N`: printed so, the check "N-1 or less".
        less_than: bool,
        n: i16,
        /// `if its power is 2 or less` ("is"): the triggering object as it
        /// is, an attacker (Writ of Passage); wording only.
        present: bool,
    },
}

/// What `TrigCond::ItIs` asks of the triggering object.
#[derive(Clone, Eq, PartialEq, Debug, Serialize)]
pub enum ItIs {
    /// `if it's <filter>`.
    Filter(Box<Filter>),
    /// `if that creature is 1/1`.
    Pt(i16, i16),
    /// `if it has one or more <kind> counters`.
    HasCounters(CounterKind),
    /// `if that creature entered this turn`: "Whenever a creature you
    /// control deals combat damage to a player, if that creature entered
    /// this turn, draw a card." (Samut, Vizier of Naktamun): its
    /// timestamp is from this turn (`StatusQuals::entered_this_turn`).
    EnteredThisTurn,
}

/// What `TrigCond::ItsStat` compares.
#[derive(Copy, Clone, Eq, PartialEq, Debug, Serialize)]
pub enum ItStat {
    Power,
    Toughness,
    ManaValue,
}

/// How a graveyard-card condition is worded.
#[derive(Copy, Clone, Eq, PartialEq, Debug, Serialize)]
pub enum GraveyardWording {
    /// "there are two or more creature cards in your graveyard".
    ThereAre,
    /// "you have four or more creature cards in your graveyard".
    YouHave,
    /// "there is a land card in your graveyard".
    ThereIs,
    /// "there's a Lesson card in your graveyard".
    Theres,
    /// "an artifact card is in your graveyard".
    IsIn,
    /// `8 cards are in your graveyard`: "eight or more cards are in your
    /// graveyard" (Sidequest: Card Collection).
    AreIn,
}

/// What an opponent did this turn (`StaticCond::OpponentDid`).
#[derive(Copy, Clone, Eq, PartialEq, Debug, Serialize)]
pub enum OppDid {
    /// "an opponent had two or more lands enter the battlefield under
    /// their control this turn" (with a filter).
    HadEnter,
    /// "an opponent cast a blue spell this turn" (with a filter).
    Cast,
    /// "an opponent has cast a blue or black spell this turn" (Veil of
    /// Summer; with a filter): `Cast` worded with "has" and "or".
    HasCast,
    /// "an opponent gained life this turn".
    GainedLife,
    /// "an opponent drew three or more cards this turn".
    Drew,
    /// "an opponent had three or more cards put into their graveyard from
    /// anywhere this turn".
    CardsToGraveyard,
    /// "an opponent searched their library this turn".
    Searched,
    /// "a player other than you lost life this turn" (Ludevic).
    LostLife,
}

/// What a conditional static ability checks.
#[derive(Clone, Eq, PartialEq, Debug, Serialize)]
#[allow(clippy::large_enum_variant)] // a syntax tree, not a hot structure
pub enum StaticCond {
    /// `7 cards in your graveyard`: "seven or more cards are in your
    /// graveyard" (threshold).
    CardsInGraveyard(u32),
    /// `7 cards in exile`: "there are seven or more cards in exile",
    /// every player's (not in a static ability's layers).
    CardsInExile(u32),
    /// `you have 7 cards in your graveyard`: `CardsInGraveyard` worded
    /// "you have seven or more cards in your graveyard" (Search for
    /// Azcanta). Wording only.
    YouHaveCardsInGraveyard(u32),
    /// `4 card types in your graveyard`: "there are four or more card
    /// types among cards in your graveyard" (delirium).
    CardTypesInGraveyard(u32),
    /// `you control 3 artifact`: "you control three or more artifacts";
    /// `you control Island`: "you control an Island".
    YouControl {
        filter: Filter,
        at_least: u32,
    },
    /// `team controls other Warrior`: "your team controls another
    /// Warrior" (Sickle Dancer). Outside a team game a player's team is
    /// that player alone (CR 810.1), so it is `you control`.
    TeamControls(Filter),
    /// `your turn`: "it's your turn"; `static during your turn, ...`
    /// prints "During your turn, ..." instead.
    YourTurn,
    /// `not your turn`: "it's not your turn"; `static during turns other
    /// than yours, ...` prints "During turns other than yours, ...".
    NotYourTurn,
    /// `not their turn`: "it's not their turn", the player the ability
    /// triggered for (Scytheclaw Raptor).
    NotTheirTurn,
    /// `target player life exactly 10` (after `if`): "target player has
    /// exactly 10 life", declaring the target (`n`); `that target 1 life
    /// 10 or less` checks a target already declared ("that player has 10
    /// or less life").
    TargetLife {
        n: usize,
        life: i32,
        cmp: antikythera_core::card::Cmp,
    },
    /// `target opponent more cards in hand than you` (after `if`): "target
    /// opponent has more cards in hand than you" (Balance of Power),
    /// declaring the target (`n`); the condition `that player more cards
    /// in hand than you` about it.
    TargetMoreHand {
        n: usize,
    },
    /// `they lost life this turn` (after `if`, with a target player
    /// declared): "they lost life this turn" (Thought-Stalker Warlock).
    TheyLostLife,
    /// `you won`: "If you won" after "Whenever you clash" (CR 701.23).
    WonClash,
    /// `you control greater mana value than that target 1 Villain`: "you
    /// control a Villain with greater mana value than that creature"
    /// (Evil's Thrall), judged as the effect resolves (`target` from 0).
    YouControlGreaterMv {
        filter: Filter,
        target: usize,
    },
    /// `you control other than that target 1 white permanent other than
    /// this`: "you control a white permanent other than that creature or
    /// Sorin" (Sorin, Ravenous Neonate), judged as the effect resolves
    /// (`target` from 0).
    YouControlOtherThanTarget {
        filter: Filter,
        target: usize,
    },
    /// `other than that target 1 creature died this turn`: "another
    /// creature died this turn" (Chain Assassination), judged as the
    /// effect resolves (`target` from 0).
    DiedOtherThanTarget {
        filter: Filter,
        target: usize,
    },
    /// `it is attached to creature you control`: "it's attached to a
    /// creature you control" (the triggering object; Stolen Uniform).
    ItAttachedTo(Filter),
    /// `most life`: "you have the most life or are tied for most life"
    /// (no opponent has more life than you).
    MostLife,
    /// `attacker Rat`: "a Rat is attacking"; `attacker creature at you`:
    /// "a creature is attacking you".
    AttackerIs {
        filter: Filter,
        you: bool,
    },
    /// `cast during main phase`: "you cast this spell during your main
    /// phase" (judged as it was cast).
    CastDuringMain,
    /// `controlled Mount as cast`: "you controlled a Mount as you cast this
    /// spell".
    ControlledAsCast(Filter),
    /// `cast as spell number 2`: "it was the second spell you cast this
    /// turn" (Codespell Cleric): judged as the source was cast (its
    /// caster had cast exactly N - 1 spells this turn before it).
    CastAsNth(u32),
    /// Written `static during your turn, <filter>: ...`.
    DuringYourTurn,
    /// `attacking`, `enchanted`, `equipped`: "it's attacking" (the source).
    Attacking,
    /// `not attacking or blocking`: "unless it's attacking or blocking"
    /// (Tromokratis).
    NotInCombat,
    Enchanted,
    Equipped,
    /// `monstrous`: "this creature is monstrous" (CR 701.37b).
    Monstrous,
    /// `renowned`: "it's renowned", "this creature is renowned" (CR
    /// 702.112b).
    Renowned,
    /// `suspected`: "it's suspected"; `not suspected`: "it's not
    /// suspected" (CR 701.60).
    Suspected(bool),
    /// `opponent life 10 or less`: "an opponent has 10 or less life".
    OpponentLifeAtMost(i32),
    /// `6 unspent mana`: "you have six or more unspent mana" (Ozai, the
    /// Phoenix King; CR 106.4).
    UnspentMana(u32),
    /// `a card exiled this turn`: `1 cards exiled this turn` worded "a
    /// card was put into exile this turn" (the Nightmare tokens of Ashiok,
    /// Wicked Manipulator). Wording only.
    ACardExiledThisTurn,
    /// `all four bent this turn`: "you've done all four this turn" after
    /// "Whenever you waterbend, earthbend, firebend, or airbend" (Avatar
    /// Aang): each of the four bending actions this turn.
    AllFourBent,
    /// `your life 30 or more`: "you have 30 or more life"; `your life
    /// total 5 or less`: "your life total is 5 or less" (The End; wording
    /// only).
    YourLife {
        n: i32,
        at_least: bool,
        total: bool,
    },
    /// `your life total less than 7`: "your life total is less than 7"
    /// (Elderscale Wurm; `YourLife` with 6 or less).
    YourLifeBelow(i32),
    /// `your life exactly 1`: "you have exactly 1 life".
    YourLifeExactly(i32),
    /// Your life total against your starting life total: `life above
    /// starting` ("your life total is greater than your starting life
    /// total"), `life at least starting` ("... greater than or equal to
    /// ..."), `life 10 above starting` ("your life total is at least 10
    /// greater than ..."), `life 7 more than starting` ("you have at least
    /// 7 life more than ..."), `life below starting` ("your life total is
    /// less than ..."). `wording` is 0 to 4 in that order.
    LifeVsStarting {
        at_least: i32,
        below: bool,
        wording: u8,
    },
    /// `life at most half starting`: "your life total is less than or
    /// equal to half your starting life total" (Cecil, Dark Knight).
    LifeAtMostHalfStarting,
    /// `player life 13 or less`: "a player has 13 or less life".
    AnyPlayerLifeAtMost(i32),
    /// `opponent poison 3 or more`: "an opponent has three or more poison
    /// counters" (corrupted).
    OpponentPoisonAtLeast(u32),
    /// `this has 4 or more oil counters`: "this creature has four or more
    /// oil counters on it"; `this has no arrowhead counters`: "there are
    /// no arrowhead counters on this artifact".
    SourceCounters {
        kind: CounterKind,
        n: u32,
        at_least: bool,
    },
    /// `this has 5 or more filibuster counters named`, `this has no hope
    /// counters named`: the same condition with the source named again
    /// after an effect that named it ("Then if this creature has five or
    /// more filibuster counters on it", Azor's Elocutors; "Then if this
    /// enchantment has no hope counters on it", Dawn of a New Age), where
    /// `SourceCounters` prints "it".
    SourceCountersNamed {
        kind: CounterKind,
        n: u32,
        at_least: bool,
    },
    /// `this has 7 or more verse counters had`: "If it had seven or more
    /// verse counters on it" (Lost Isle Calling, after the source is
    /// exiled as a cost): `SourceCounters` in the past tense, read as the
    /// source last existed (CR 608.2h).
    SourceCountersHad {
        kind: CounterKind,
        n: u32,
    },
    /// `there are 3 or more brick counters on this`: "there are three or
    /// more brick counters on this artifact" (the same condition, worded
    /// from the counters).
    /// `this has fewer than 3 +1/+1 counters`: "this creature has fewer
    /// than three +1/+1 counters on it" (Runaway Steam-Kin); `this has
    /// exactly 4 +1/+1 counters` (`exact`): "it has exactly four +1/+1
    /// counters on it" (Ayara's Oathsworn).
    SourceCountersBound {
        kind: CounterKind,
        n: u32,
        exact: bool,
    },
    /// `there are 3 or more brick counters on this`: "there are three
    /// or more brick counters on this artifact" ("on it" once the effect
    /// has named the source; `on this named` names it again: "on
    /// Malcolm", Malcolm, Alluring Scoundrel).
    SourceCountersThere {
        kind: CounterKind,
        n: u32,
        named: bool,
    },
    /// `this has one or more +1/+1 counters`: "this creature has one or
    /// more +1/+1 counters on it" (Ingenious Prodigy; `1 or more` prints
    /// "a +1/+1 counter").
    SourceCountersOneOrMore(CounterKind),
    /// `this has fewer than 3 +1/+1 counters`: "this creature has fewer
    /// than three +1/+1 counters on it" (Runaway Steam-Kin); the
    /// `SourceCounters` condition `2 or fewer`, worded so.
    SourceCountersFewerThan {
        kind: CounterKind,
        n: u32,
    },
    /// `this has no charge counters on it`: "this enchantment has no
    /// charge counters on it" (Mana Bloom; `this has no charge counters`
    /// prints "there are no charge counters on this enchantment").
    SourceHasNoCounters(CounterKind),
    /// `this doesn't have flying counter`: "this creature doesn't have a
    /// flying counter on it" (Inventive Wingsmith; the same condition as
    /// `this has no flying counters`, worded from the source).
    SourceLacksCounter(CounterKind),
    /// `this has even counters`: "it has an even number of counters on
    /// it"; `odd`: "an odd number".
    SourceCounterParity(bool),
    /// `defending player controls Island`: "defending player controls an
    /// Island"; `at_least` 0, `defending player controls no Glimmer
    /// creature`: "... controls no Glimmer creatures".
    DefenderControls {
        filter: Filter,
        at_least: u32,
    },
    /// `on battlefield Mountain`, `on battlefield 5 Island`: "there is a
    /// Mountain on the battlefield", "there are five or more Islands on the
    /// battlefield".
    OnBattlefield {
        filter: Filter,
        at_least: u32,
    },
    /// `defending player poisoned`: "defending player is poisoned".
    DefenderPoisoned,
    /// `defending player has rad counter`: "defending player has a rad
    /// counter" (Nightkin Ambusher).
    DefenderRad,
    /// `your life more than opponent`: "you have more life than an
    /// opponent".
    MoreLifeThanOpponent,
    /// `3 basic land types`: "there are three or more basic land types
    /// among lands you control" (domain, CR 305.6).
    BasicLandTypes(u32),
    /// `you don't control legendary creature`: "you don't control a
    /// legendary creature" (`YouControlNone` worded so).
    YouDontControl(Filter),
    /// `at least 2 other creatures attack` ("... block"), `black or green
    /// creature also attacks`: of "can't attack unless".
    OthersInCombat {
        filter: Filter,
        at_least: u32,
        also: bool,
        block: bool,
    },
    /// `you control more creatures than defending player` (or `attacking
    /// player`).
    MoreCreaturesThanOpponent {
        attacking: bool,
    },
    /// `you control no untapped land`.
    YouControlNone(Filter),
    /// `your opponents control no permanent with bounty counter`: "your
    /// opponents control no permanents with bounty counters on them"
    /// (Chevill, Bane of Monsters).
    OpponentsControlNone(Filter),
    /// `a player controls no creature`: "a player controls no creatures"
    /// (any player, you included; Sothera, the Supervoid).
    PlayerControlsNone(Filter),
    /// `entered 3 artifact this turn`: "three or more artifacts entered the
    /// battlefield under your control this turn" (judged as they are or
    /// last existed).
    EnteredAtLeast {
        filter: Filter,
        n: u32,
        /// `had 2 creature enter this turn`: "you had two or more creatures
        /// enter the battlefield under your control this turn" (Park
        /// Heights Pegasus); wording only.
        had: bool,
    },
    /// `you control 1 or more Egg`: "you control one or more Eggs" (the
    /// same condition as `you control Egg`).
    YouControlOneOrMore(Filter),
    /// `you control at most 2 other land`: "you control two or fewer other
    /// lands".
    YouControlAtMost {
        filter: Filter,
        n: u32,
    },
    /// `you control exactly 13 permanent`: "you control exactly thirteen
    /// permanents" (Stensia Uprising): at least and at most N.
    YouControlExactly {
        filter: Filter,
        n: u32,
    },
    /// `player discarded this turn`: "a player discarded a card this
    /// turn" (you or any one opponent).
    PlayerDiscardedThisTurn,
    /// `opponent discarded this turn`: "an opponent discarded a card this
    /// turn" (Tinybones, Trinket Thief).
    OpponentDiscardedThisTurn,
    /// `you control at least 5 other Forest`: "you control at least five
    /// other Forests" (Roiling Canopy; the same condition as `you control
    /// 5 other Forest`).
    YouControlAtLeast {
        filter: Filter,
        n: u32,
    },
    /// `you control Urza's Mine and Urza's Power-Plant`: "you control an
    /// Urza's Mine and an Urza's Power-Plant".
    YouControlEach(Vec<Filter>),
    /// `attacked this turn` (raid): "you attacked this turn".
    AttackedThisTurn,
    /// `2 unlocked doors`: "there are two or more unlocked doors among
    /// Rooms you control" (CR 709.5j).
    UnlockedDoors(u32),
    /// `8 unlocked door names`: "there are eight or more different names
    /// among unlocked doors of Rooms you control" (Promising Stairs).
    UnlockedDoorNames(u32),
    /// `you own this name in exile and hand and graveyard and
    /// battlefield`: "you own a card named Hedron Alignment in exile, in
    /// your hand, in your graveyard, and on the battlefield".
    OwnNamedEverywhere,
    /// `attacked with Spacecraft this turn`: "you attacked with a
    /// Spacecraft this turn".
    AttackedWith(Filter),
    /// `attacked this combat with Pirate and Vehicle`: "a Pirate and a
    /// Vehicle attacked this combat" (Fearless Swashbuckler): for each
    /// filter, one of your creatures declared as an attacker in the
    /// current combat matches it (one creature may match several).
    AttackedThisCombat(Vec<Filter>),
    /// `this and 2 others attacked this combat`: "Kytheon and at least
    /// two other creatures attacked this combat" (Kytheon, Hero of
    /// Akros): the source and at least N other creatures declared as
    /// attackers in the current combat, those since gone included and
    /// those put onto the battlefield attacking not (its ruling).
    ThisAndOthersAttacked(u32),
    /// `entered another Knight this turn`: "another Knight entered the
    /// battlefield under your control this turn" (judged as it is or as it
    /// last existed); `had another creature enter this turn`: "you had
    /// another creature enter the battlefield under your control this
    /// turn".
    EnteredWith {
        filter: Filter,
        had: bool,
    },
    /// `attacked a battle this turn`: "it attacked a battle this turn"
    /// (the source).
    AttackedBattleThisTurn,
    /// `life at least noted`: "your life total is greater than or equal
    /// to the last noted life total for this enchantment" (Sigarda's
    /// Splendor).
    LifeAtLeastNoted,
    /// `attacked last turn`: "it attacked during your last turn".
    AttackedLastTurn,
    /// `paired with soulbond creature`: "it's paired with a creature with
    /// soulbond" (Flowering Lumberknot).
    PairedWithSoulbond,
    /// `top card is Goblin card`, `top card is black`: "the top card of
    /// your library is a Goblin card", "... is black" (by its printed
    /// characteristics).
    TopCard(Filter),
    /// `count 5 colors among permanents`: the count is at least N ("there
    /// are five colors among permanents you control", "the number of ...
    /// plus the number of ... is three or greater").
    CountAtLeast(Box<CountExpr>, u32),
    /// `count below 5 devotion red`: the count is less than N ("your
    /// devotion to red is less than five"; `StaticCondition::Not` of
    /// `CountAtLeast`).
    CountBelow(Box<CountExpr>, u32),
    /// `creature died this turn` (morbid).
    CreatureDiedThisTurn,
    /// `oil counter lost this turn`: "an oil counter was removed from a
    /// permanent you controlled this turn or a permanent with an oil
    /// counter on it was put into a graveyard this turn" (Churning
    /// Reservoir).
    OilCounterLostThisTurn,
    /// `opponent damaged this turn`: "an opponent was dealt damage this
    /// turn".
    OpponentDamagedThisTurn,
    /// `opponent was dealt 7 damage this turn`: "an opponent was dealt 7
    /// or more damage this turn" (`TurnEvent::DamageTaken`).
    OpponentDamageThisTurn(u32),
    /// `you were dealt 4 damage this turn`: "you were dealt 4 or more
    /// damage this turn" (Boarded Window; `TurnEvent::DamageTaken`).
    YouDamageThisTurn(u32),
    /// `player was dealt 6 combat damage this turn`: "a player was dealt 6
    /// or more combat damage this turn" (any one player's total, CR
    /// 510.2; Sidequest: Play Blitzball).
    PlayerCombatDamageThisTurn(u32),
    /// `no cards in any hand`: "each player has no cards in hand".
    EachHandEmpty,
    /// `library 20 or less`: "a library has twenty or fewer cards in it".
    LibraryAtMost(u32),
    /// `opponent lost life this turn`: "an opponent lost life this turn".
    OpponentLostLifeThisTurn,
    /// `opponent cast spell this turn`: "an opponent has cast a spell this
    /// turn" (Captain Mar-Vell, Space-Born).
    OpponentCastThisTurn,
    /// Something any one opponent did, or had happen, this turn (CR
    /// 611.3a; the Trap cards' alternative-cost conditions): `opponent had
    /// 2 land enter this turn`, `opponent had green creature enter this
    /// turn`, `opponent cast blue spell this turn`, `opponent gained life
    /// this turn`, `opponent drew 3 cards this turn`, `opponent had 3
    /// cards put into graveyard this turn`.
    /// `you control ring-bearer` ("you control a Ring-bearer"; `not` for
    /// "you don't control a Ring-bearer"), `this is your ring-bearer`
    /// ("Frodo Baggins is your Ring-bearer"; `not`: "isn't").
    RingBearer {
        this: bool,
        not: bool,
    },
    /// `4 damage dealt to it this turn`: "4 or more damage was dealt to it
    /// this turn" (the Zuberas' dies triggers: the damage marked on the
    /// source, as it last existed on the battlefield).
    DamageDealtToItAtLeast(u32),
    /// `on battlefield exactly 1 attacking creature`: "exactly one
    /// creature is attacking" (Pitfall Trap): at least that many and no
    /// more.
    OnBattlefieldExactly {
        filter: Filter,
        n: u32,
    },
    /// `this was with power 3 or greater`: `Is` in the past tense, for a
    /// leaves-the-battlefield trigger ("When this creature dies, if its
    /// power was 3 or greater", Deathknell Berserker): the source as it
    /// last existed (CR 603.10a).
    Was(Filter),
    /// `opponent has 4 more cards in hand`, `opponent controls 4 more
    /// creatures`: "an opponent has at least four more cards in hand than
    /// you" (Teachings of the Archaics), "an opponent controls at least
    /// four more creatures than you" (Avatar of Might).
    OpponentHasMoreBy {
        what: antikythera_core::card::MoreWhat,
        by: u8,
    },
    /// `you control more creatures than each other player` (Advice from
    /// the Fae); `you have more life than each other player`, `you have
    /// more cards in hand than each other player`.
    MoreThanEach(antikythera_core::card::MoreWhat),
    /// `a player has more cards in hand than each other player` (Sokenzan
    /// Renegade).
    /// Its words are in the table `SeatCond`.
    Seat(antikythera_core::card::SeatCond),
    APlayerMoreThanEach(antikythera_core::card::MoreWhat),
    /// `this is only creature card in your graveyard`: "this card is the
    /// only creature card in your graveyard" (Nether Spirit, a trigger
    /// that works from the graveyard): exactly one such card there, and
    /// the source is a card in that graveyard matching the filter.
    OnlyInGraveyard(Filter),
    /// `controller of target 1 poison 3 or more`: "its controller has
    /// three or more poison counters" (Bring the Ending); `controller of
    /// target 1 poisoned`: "its controller is poisoned" (Corrupted
    /// Resolve). Only while an effect with that target resolves.
    TargetControllerPoison {
        n: u8,
        at_least: u32,
    },
    /// `you're defending player`: "you're the defending player" (Kazuul,
    /// Tyrant of the Cliffs), after an attack trigger.
    YouDefending,
    /// `enchanted or equipped`: "it's enchanted or equipped" (Warchanter
    /// Skald): either holds.
    EnchantedOrEquipped,
    /// `played land this turn`: "you played a land this turn".
    PlayedLandThisTurn,
    /// `full party`: "you have a full party" (CR 700.8: four creatures in
    /// your party). Judged where it is read; not in a static ability.
    FullParty,
    /// `you control 3 creatures that share creature type`: "you control
    /// three or more creatures that share a creature type" (Littjara
    /// Kinseekers).
    SharedCreatureType(u32),
    /// `you have less life than opponent`, `you control fewer creatures
    /// than opponent`, `you have fewer cards in hand than opponent`:
    /// `OpponentHasMore` worded from your side ("you have less life than
    /// an opponent", Timely Reinforcements).
    YouHaveLess(antikythera_core::card::MoreWhat),
    /// `you have 200 cards in your library`: "you have 200 or more cards
    /// in your library" (Battle of Wits; in digits past twenty).
    YourLibraryAtLeast(u32),
    /// `graveyard has 20 cards`: "a graveyard has twenty or more cards in
    /// it"; `10 cards in single graveyard`: "there are ten or more cards
    /// in a single graveyard" (`single`). Any one player's.
    AnyGraveyardAtLeast {
        n: u32,
        single: bool,
    },
    /// `creature card directly above this` (0), `3 creature cards above
    /// this`: "this card is in your graveyard with a creature card
    /// directly above it", "... with three or more creature cards above
    /// it" (Death Spark, Nether Shadow).
    CreatureCardsAbove(u32),
    /// `each player life 10 or less`: "each player has 10 or less life".
    EachPlayerLifeAtMost(i32),
    /// `opponent owns card in exile`: "an opponent owns a card in exile".
    OpponentOwnsCardInExile,
    /// `fewer than 6 creature cards in your graveyard`: "there are fewer
    /// than six creature cards in your graveyard" (Shadowborn Demon).
    GraveyardFewerThan {
        filter: Filter,
        n: u32,
    },
    OpponentDid {
        what: OppDid,
        filter: Option<Filter>,
        n: u32,
    },
    /// `permanent left this turn` (revolt): "a permanent left the
    /// battlefield under your control this turn"; `permanent you
    /// controlled left this turn`: "a permanent you controlled left the
    /// battlefield this turn" (Shortcut to Mushrooms; wording only).
    PermanentLeftThisTurn {
        controlled: bool,
    },
    /// Cast with escape (internal: "escapes with").
    Escaped,
    /// Cast with kicker (internal: `kicked with`).
    Kicked,
    /// `kicked named`: the same, worded by the card's name ("When Jace
    /// enters, if Jace was kicked, ...", Jace, Mirror Mage). Wording only.
    KickedNamed,
    /// `bargained`: "this spell was bargained" (an instant or sorcery),
    /// "it was bargained", "it's bargained" (a cost) (CR 702.166b).
    Bargained,
    /// `teamwork`: "this spell was cast using teamwork".
    Teamwork,
    /// `beheld`: "a Dragon was beheld" (its behold cost was paid; the
    /// filter is the card's behold cost's).
    Beheld,
    /// `evidence collected`: "evidence was collected" (the optional
    /// additional cost, `additional cost may collect evidence 6`, paid).
    EvidenceCollected,
    /// `additional cost paid`: "this spell's additional cost was paid"
    /// (the same condition, worded for blight).
    AdditionalCostPaid,
    /// `saddled`: "it's saddled"; after a trigger, `while saddled`
    /// ("Whenever this creature attacks while saddled, ...", CR 702.171b).
    Saddled,
    /// `not saddled`: "this creature isn't saddled" (Caustic Bronco).
    NotSaddled,
    /// `exploited that creature`: "it exploited that creature" (Silumgar
    /// Scavenger): the source sacrificed the triggering creature to its
    /// exploit ability.
    ExploitedThat,
    /// `land entered this turn` (landfall): "you had a land enter the
    /// battlefield under your control this turn".
    LandEnteredThisTurn,
    /// `artifact entered this turn`: "an artifact entered the battlefield
    /// under your control this turn".
    ArtifactEnteredThisTurn,
    /// `this or another artifact entered this turn`: the same, printed
    /// "this artifact or another artifact entered the battlefield under
    /// your control this turn" (Master's Manufactory, itself an artifact).
    ThisOrArtifactEnteredThisTurn,
    /// `drew 2 cards this turn`: "you've drawn two or more cards this
    /// turn".
    CardsDrawnThisTurn(u32),
    /// `hand 1 or less`: "you have one or fewer cards in hand"; `hand 0 or
    /// less`: "you have no cards in hand".
    /// `activated 4 times this turn`: "this ability has been activated
    /// four or more times this turn".
    ActivatedThisTurn(u32),
    /// `hand exactly 13 your`: "you have exactly thirteen cards in your
    /// hand".
    HandExactly(u32),
    CardsInHand {
        n: u32,
        at_most: bool,
        /// `hand 7 or more your`: "seven or more cards in your hand"
        /// (Resonating Lute); wording only.
        your: bool,
    },
    /// `hand has no land card`: "you have no land cards in hand".
    NoCardInHand(Filter),
    /// `2 instant or sorcery cards in your graveyard`: "there are two or
    /// more instant and/or sorcery cards in your graveyard"; `you have 4
    /// creature cards in your graveyard`: "you have four or more creature
    /// cards in your graveyard"; `there is land card in your graveyard`:
    /// "there is a land card in your graveyard" (`there's` prints
    /// "there's a"); `1 artifact card is in your graveyard`: "an artifact
    /// card is in your graveyard".
    GraveyardCards {
        filter: Filter,
        at_least: u32,
        wording: GraveyardWording,
    },
    /// `you control Desert or there is Desert card in your graveyard`:
    /// either holds.
    Or(Box<StaticCond>, Box<StaticCond>),
    /// The other doesn't hold: written only as a static ability's
    /// `otherwise` (`static enchanted: +2/+2 as long as attached is Vampire
    /// otherwise -2/-2`).
    Not(Box<StaticCond>),
    /// `for them you control 2 basic land` ("they control two or more
    /// basic lands", Furnace Punisher), `for that player didn't cast
    /// creature spell this turn` ("that player didn't cast a creature
    /// spell this turn", Predatory Advantage): the condition judged for
    /// the player the ability triggered for (or the targeted player) in
    /// place of you. `they` prints "they"; otherwise "that player".
    ThatPlayer {
        cond: Box<StaticCond>,
        they: bool,
    },
    /// `flash if pay {2} more`: "You may cast this spell as though it had
    /// flash if you pay {2} more to cast it." (flash, and the cost, while
    /// a sorcery couldn't be cast).
    FlashPay(u8),
    /// `flash if behold cost`: "You may cast this spell as though it had
    /// flash if you behold a Dragon as an additional cost to cast it."
    /// (Molten Exhale): the card's optional behold, paid.
    FlashBehold,
    /// `hand fewer than 10`: "you have fewer than ten cards in hand" (nine
    /// or fewer).
    HandFewerThan(u32),
    /// `if this is that entered this turn or if you control basic land`
    /// (an activation condition): either holds, printed "... or if ...".
    OrIf(Box<StaticCond>, Box<StaticCond>),
    /// `opponent graveyard 8 or more`: "an opponent has eight or more
    /// cards in their graveyard".
    OpponentGraveyard(u32),
    /// `defending player graveyard 7 or more`: "defending player has seven
    /// or more cards in their graveyard" (Vantress Gargoyle).
    DefenderGraveyard(u32),
    /// `5 mana values in your graveyard`: "there are five or more mana
    /// values among cards in your graveyard".
    ManaValuesInGraveyard(u32),
    /// `opponent controls Human`: "an opponent controls a Human".
    OpponentControls {
        filter: Filter,
        at_least: u32,
    },
    /// `this is untapped`, `this is Wall`, `this is creature`: "it's
    /// untapped", "it's a Wall", "this permanent is a creature".
    Is(Filter),
    /// `this permanent is Aura`, `this creature is Wizard`: `Is` with the
    /// source named by that noun (an index into `parse::SELF_NOUNS`), "If
    /// this permanent is an Aura" (Erebos's Emissary). Wording only.
    IsNoun(u8, Filter),
    /// `this named is with power 4 or greater`: `Is` with the source
    /// named, "Jor Kadeen's power is 4 or greater" (after "it" names it
    /// in the sentence before). Wording only.
    IsNamed(Filter),
    /// `this still on battlefield`: "if Shirei is still on the
    /// battlefield" (Shirei, Shizo's Caretaker): the source, the same
    /// object (CR 400.7), is on the battlefield.
    StillOnBattlefield,
    /// `it entered under your control`: "If it entered under your
    /// control" after a delayed return (Phelia, Exuberant Shepherd).
    EnteredUnderYourControl,
    /// `card is instant or sorcery`, an impulse permission's own
    /// condition: "you may cast it if it's an instant or sorcery spell"
    /// (Nivix, Aerie of the Firemind): the exiled card matches, judged
    /// whenever it could be cast.
    CardIs(Filter),
    /// `that creature power greater than this`: "that creature's power is
    /// greater than Yorvo's power" (Yorvo, Lord of Garenbrig): the
    /// triggering creature's power now against the source's
    /// (`StaticCondition::TriggerIs` with `SameWhat::GreaterPower`).
    TriggerPowerGreater,
    /// `that creature power greater than this short`: "that creature's
    /// power is greater than this creature's" (Pelt Collector; wording
    /// only, the same condition).
    TriggerPowerGreaterShort,
    /// `this isnt token`: "it isn't a token" (Sphinx of False
    /// Conclusions); `this is nontoken` prints "it's not a token".
    IsntToken,
    /// `this isnt creature`: "this enchantment isn't a creature" (Answered
    /// Prayers): the source has none of the filter's card types.
    Isnt(Filter),
    /// `modified`: "it's modified" (CR 700.9).
    Modified,
    /// `attacking alone`: "it's attacking alone".
    AttackingAlone,
    /// `exerted this turn`: "this creature has been exerted this turn";
    /// `not exerted this turn`, "this creature hasn't been exerted this
    /// turn" (Combat Celebrant).
    ExertedThisTurn,
    /// `attacked or blocked this combat`: "this creature attacked or
    /// blocked this combat".
    AttackedOrBlocked,
    /// `attacked total power 6`: "you attacked with creatures with total
    /// power 6 or greater this combat" (pack tactics).
    AttackedTotalPower(u16),
    /// `blocked`: "this creature is blocked".
    Blocked,
    /// `being blocked`: "at least one creature is blocking this creature".
    BeingBlocked,
    /// `attached is legendary`: "equipped creature is legendary" (or
    /// "enchanted creature").
    AttachedIs(Filter),
    /// `drew 2 this turn`: "you've drawn two or more cards this turn".
    DrawnThisTurn(u32),
    /// `drew more than 1 this turn`: "you've drawn more than one card
    /// this turn" (Proft's Eidetic Memory): `n + 1` or more.
    DrawnMoreThan(u32),
    /// `cast instant or sorcery spell this turn`: "you've cast an instant
    /// or sorcery spell this turn"; `cast 2 spell this turn` ("you've cast
    /// two or more spells this turn"), `cast another blue spell this turn`
    /// ("you've cast another blue spell this turn").
    CastThisTurn {
        filter: Filter,
        at_least: u32,
        other: bool,
    },
    /// `cast from hand` ("you cast it from your hand"), `cast from
    /// graveyard` ("this spell was cast from a graveyard").
    CastFrom(antikythera_core::state::Zone),
    /// `cast another spell named this this game`: "you've cast another
    /// spell named Approach of the Second Sun this game".
    CastSelfNamedThisGame,
    /// `your team gained life this turn` (Regna, the Redeemer): outside a
    /// team game, "you gained life this turn".
    TeamGainedLife,
    /// `you have initiative`: "you have the initiative" (CR 726.1).
    Initiative,
    /// `no permanents left this turn`: "no permanents left the battlefield
    /// this turn" (Sarevok, Deathbringer), under anyone's control.
    NoPermanentsLeftThisTurn,
    /// `gained life this turn`, `gained or lost life this turn`.
    GainedLifeThisTurn {
        or_lost: bool,
    },
    /// `lost life this turn` ("you've lost life this turn"), `gained and
    /// lost life this turn` ("you gained and lost life this turn").
    LostLifeThisTurn {
        gained: bool,
    },
    /// `descended this turn`: "you descended this turn".
    DescendedThisTurn,
    /// `played or cast not from hand this turn`: "you've played a land or
    /// cast a spell this turn from anywhere other than your hand"
    /// (`TurnEvent::PlayedNotFromHand`).
    PlayedNotFromHandThisTurn,
    /// `3 cards left your graveyard this turn`, `1 cards exiled this
    /// turn`: a turn-log count (`Tally`) of `n` or more.
    Tally {
        what: Tally,
        n: u32,
    },
    /// What the source did or had done to it (`SourceHistory`), or with
    /// `not` didn't: `this plus counters put this turn` ("you've put one
    /// or more +1/+1 counters on this creature this turn"), `this counters
    /// put this turn` ("you put a counter on this creature this turn"),
    /// `this not dealt damage` ("it hasn't dealt damage yet"), `this not
    /// dealt combat damage`, `this not entered this turn` ("this creature
    /// didn't enter the battlefield this turn"), `this attacked this
    /// combat` ("Tolsimir attacked this combat").
    SourceHistory {
        what: antikythera_core::card::SourceHistory,
        not: bool,
    },
    /// `early turn`: "it's your first, second, or third turn of the game".
    EarlyTurn,
    /// `exiled`: "this card is exiled" (Q, Stacking the Deck's granted
    /// ability: "Activate only during your turn and only if this card is
    /// exiled.").
    SourceExiled,
    /// `suspended`: "this card is suspended" (CR 702.62b; Greater
    /// Gargadon's "Activate only if this card is suspended.", Deep-Sea
    /// Kraken's "if this card is suspended").
    SourceSuspended,
    /// `this in graveyard`: "this card is in your graveyard" (CR 113.6b;
    /// Wonder's "As long as this card is in your graveyard and you
    /// control an Island, ..."): a static ability with it works from the
    /// graveyard.
    SourceInGraveyard,
    /// `this on battlefield`: "this creature is on the battlefield" (Myr
    /// Servitor's intervening "if").
    SourceOnBattlefield,
    /// `five colors six types and starting life` (Happily Ever After).
    HappilyEverAfter,
    /// `most common color green` (`StaticCondition::MostCommonColor`).
    MostCommonColor(antikythera_core::mana::Color),
    /// `a player other than this owner controls this`: "a player other
    /// than this creature's owner controls it" (Bronze Bombshell's state
    /// trigger).
    NotOwned,
    /// `opponent dealt noncombat damage last turn`: "an opponent was dealt
    /// noncombat damage last turn".
    OpponentNoncombatLastTurn,
    /// `lost life last turn` ("you lost life last turn"), `opponent lost
    /// life last turn` ("an opponent lost life last turn").
    LostLifeLastTurn {
        opponent: bool,
    },
    /// `had no cards in hand at beginning of this turn` ("you had no cards
    /// in hand at the beginning of this turn"), `had a card in hand at
    /// beginning of this turn` ("you had a card in hand", the second
    /// sentence of Mindstorm Crown).
    HandAtTurnStart {
        empty: bool,
    },
    /// `not dealt combat damage since your last turn`: "you haven't been
    /// dealt combat damage since your last turn".
    NoCombatDamageSinceLastTurn,
    /// `had another creature enter last turn`: "you had another creature
    /// enter the battlefield under your control last turn" (Ephara, God
    /// of the Polis).
    CreatureEnteredLastTurn,
    /// `lost 2 life this turn` ("you lost 2 or more life this turn"),
    /// `opponent lost 2 life this turn` ("an opponent lost ..."), `player
    /// lost 4 life this turn` ("a player lost ...": any one player's own
    /// total, not their sum).
    LifeLostAtLeast {
        who: antikythera_core::card::TurnWho,
        n: u32,
    },
    /// `spell number 2 this turn`: the spell being cast would be your
    /// second this turn ("The second spell you cast each turn costs {1}
    /// less to cast.").
    SpellNumber(u32),
    /// `surveilled this turn`: "you've surveilled this turn".
    SurveilledThisTurn,
    /// `counter put this turn`: "a +1/+1 counter was put on a permanent
    /// under your control this turn".
    CounterPutThisTurn,
    /// `face-down creature entered this turn`: "a face-down creature
    /// entered the battlefield under your control this turn".
    FaceDownEnteredThisTurn,
    /// `face-down permanent entered this turn`: "a permanent entered the
    /// battlefield face down under your control this turn" (the same turn
    /// log, worded for any permanent; CR 708.3).
    FaceDownPermanentEnteredThisTurn,
    /// `turned face up this turn`: "you turned a permanent face up this
    /// turn" (by the special action or an effect you controlled).
    TurnedFaceUpThisTurn,
    /// `creature entered this turn`, `another creature entered this turn`
    /// ("another creature entered the battlefield under your control this
    /// turn").
    CreatureEnteredThisTurn {
        other: bool,
    },
    /// `scried or surveilled this turn`: "you've scried or surveilled this
    /// turn".
    ScriedOrSurveilledThisTurn,
    /// `2 creatures entered this turn` ("two or more creatures entered the
    /// battlefield under your control this turn"), `opponent had 2
    /// creatures enter this turn` ("an opponent had two or more creatures
    /// enter the battlefield under their control this turn").
    CreaturesEnteredThisTurn {
        n: u8,
        opponent: bool,
    },
    /// `2 nonland entered this turn` (celebration): "two or more nonland
    /// permanents entered the battlefield under your control this turn".
    NonlandEnteredThisTurn(u32),
    /// `artifact or creature to graveyard this turn`: "an artifact or
    /// creature was put
    /// into a graveyard from the battlefield this turn".
    PutIntoGraveyardThisTurn(Vec<antikythera_core::card::CardType>),
    /// `enchantment to your graveyard from battlefield this turn`: "an
    /// enchantment was put into your graveyard from the battlefield this
    /// turn" (Kami of Transience): a permanent its controller owned, by
    /// whoever controlled it.
    PutIntoYourGraveyardThisTurn(Vec<antikythera_core::card::CardType>),
    /// `discarded this turn`: "you've discarded a card this turn".
    DiscardedThisTurn,
    /// `night`: "it's night".
    Night,
    /// `gained 3 life this turn`: "you've gained 3 or more life this turn".
    LifeGainedThisTurn(u32),
    /// `created token this turn`: "you created a token this turn" (Bennie
    /// Bracks, Zoologist).
    CreatedTokenThisTurn,
    /// `committed crime this turn`: "you've committed a crime this turn".
    CrimeThisTurn,
    /// `your main phase`: "it's your main phase"; `your combat phase`:
    /// "it's your combat phase"; `first combat phase`: "it's the first
    /// combat phase of the turn".
    YourMainPhase,
    YourCombatPhase,
    FirstCombatPhase,
    /// `first end step`: "it's the first end step of the turn".
    FirstEndStep,
    /// `attached blocking or blocked by Goblin or Orc`: "it's blocking or
    /// blocked by a Goblin or Orc" (Sting, the Glinting Dagger, trailing
    /// a static ability of the equipped creature; the core
    /// `AttachedInCombatWith`).
    AttachedInCombatWith(Filter),
    /// `equipped not dealt combat damage to creature this turn`: "equipped
    /// creature didn't deal combat damage to a creature this turn"
    /// (Thirsting Axe; without `not`, "dealt"; the core
    /// `HostCombatDamagedCreature`).
    HostCombatDamagedCreature {
        not: bool,
    },
    /// `this dealt 10 or more damage to that player this turn`: "it has
    /// dealt 10 or more damage to that player this turn" (Vessel of the
    /// All-Consuming).
    SourceDamagedThatPlayer(u32),
    /// `this dealt 3 or more damage this turn`: "Chandra has dealt 3 or
    /// more damage this turn", to anything.
    SourceDamagedThisTurn(u32),
    /// `this dealt damage to another creature this turn`: "Wolverine dealt
    /// damage to another creature this turn".
    SourceDamagedOtherCreature,
    /// `not being declared attacker`: "it isn't being declared as an
    /// attacker" (Verity Circle).
    NotBeingDeclaredAttacker,
    /// `first upkeep`: "it's the first upkeep of the turn"; after `at
    /// beginning of enchanted controller's upkeep` on a Curse, "At the
    /// beginning of enchanted player's first upkeep each turn" (Paradox
    /// Haze).
    FirstUpkeep,
    /// `put counter this turn`: "you've put one or more +1/+1 counters on
    /// a creature this turn".
    PutCounterThisTurn,
    /// `opponent dealt noncombat damage this turn`: "an opponent has been
    /// dealt noncombat damage this turn"; `was`: `opponent was dealt
    /// noncombat damage this turn`, "an opponent was dealt ...".
    OpponentNoncombatDamagedThisTurn {
        was: bool,
    },
    /// `resolution 2`: "this is the second time this ability has resolved
    /// this turn"; `resolution 2 again`: "it's the second time" (after the
    /// first such condition).
    NthResolution {
        n: u8,
        again: bool,
    },
    /// `card left your graveyard this turn`: "one or more cards left your
    /// graveyard this turn".
    LeftGraveyardThisTurn,
    /// `creature card to your graveyard this turn`: "a creature card was
    /// put into your graveyard from anywhere this turn".
    CardToGraveyardThisTurn(Vec<antikythera_core::card::CardType>),
    /// `sacrificed artifact this turn`: "you've sacrificed an artifact this
    /// turn".
    SacrificedThisTurn(Vec<antikythera_core::card::CardType>),
    /// `sacrificed Food this turn`: "you sacrificed a Food this turn" (any
    /// filter, as the permanents last existed); `have sacrificed Food this
    /// turn`: "you've sacrificed a Food this turn"; with a number,
    /// `sacrificed 3 Clue this turn`: "you sacrificed three or more Clues
    /// this turn" (`sacrificed 1 permanent this turn`: "one or more
    /// permanents").
    SacrificedWith {
        filter: Filter,
        n: Option<u32>,
        have: bool,
    },
    /// `more cards in hand than each opponent`.
    MoreCardsInHand,
    /// `you control fewer creatures than each opponent`: "you control
    /// fewer creatures than each opponent" (Even the Odds). With the
    /// engine's one opponent, `opponent controls more creatures` in other
    /// words.
    FewerCreaturesThanEach,
    /// `opponent poisoned` ("an opponent is poisoned"), `opponent poison 3
    /// or more` ("an opponent has three or more poison counters").
    OpponentPoison(u32),
    /// `you own card in exile`: "you own a card in exile".
    OwnCardInExile,
    /// `you own adventurer card in exile`: "you own a card in exile that
    /// has an Adventure" (`<filter> card`).
    OwnInExile(Filter),
    /// `3 cards exiled with this`: "there are three or more cards exiled
    /// with this creature" (CR 607.2a).
    ExiledWith(u32),
    /// `3 cards have been exiled with this`: "three or more cards have
    /// been exiled with this artifact" (Colfenor's Urn), counted over the
    /// game.
    EverExiledWith(u32),
    /// `cards exiled with this`: "there are cards exiled with this
    /// enchantment" (Valakut Exploration): one or more, as `1 cards
    /// exiled with this`.
    ExiledWithAny,
    /// `4 card types exiled with this`: "there are four or more card types
    /// among cards exiled with this creature".
    TypesExiledWith(u32),
    /// `5 mana values exiled with this`: "cards with five or more different
    /// mana values are exiled with Azor's Gateway".
    ManaValuesExiledWith(u32),
    /// `all cards exiled with this share a card type`: "all cards exiled
    /// with this Saga share a card type" (All Good Things...).
    ExiledWithShareType,
    /// `exiled with this has same` after `has <keyword>, has <keyword>,
    /// ...`: "This creature has flying as long as a card exiled with it has
    /// flying. The same is true for first strike, ..." (Urborg
    /// Scavengers): one static ability per keyword, each while a card
    /// exiled with the source has that keyword
    /// (`StaticCondition::ExiledWithKeyword`).
    ExiledWithSameKeyword,
    /// `delve exiled creature has same`: "If a creature card with flying
    /// was exiled with this creature's delve ability, this creature has
    /// flying. The same is true for ..." (Soulflayer;
    /// `Modification::ExiledCreatureKeywords`).
    DelveExiledSameKeyword,
    /// `graveyard creature has same`: "As long as a creature card with
    /// flying is in a graveyard, this creature has flying. The same is
    /// true for ..." (Cairn Wanderer;
    /// `Modification::GraveyardCreatureKeywords`).
    GraveyardCreatureSameKeyword,
    /// `you are monarch`: "you're the monarch" (CR 725).
    Monarch,
    /// `completed dungeon`: "you've completed a dungeon" (CR 309.7).
    CompletedDungeon,
    /// `completed Tomb of Annihilation`, `not completed Tomb of
    /// Annihilation`: "you've completed Tomb of Annihilation", "you haven't
    /// completed ..." (an index of `dungeons::DUNGEON_NAMES`).
    CompletedDungeonNamed {
        dungeon: u8,
        negated: bool,
    },
    /// `ring tempted you 4`: "the Ring has tempted you four or more times
    /// this game" (CR 701.54c).
    RingTempted(u8),
    /// `city's blessing`: "you have the city's blessing" (CR 702.131c).
    CityBlessing,
    /// `not begun extra turn this game`: "you haven't begun an extra turn
    /// this game" (H.M.S. Bounty).
    NoExtraTurnBegun,
    /// `extra turn`: this turn is an extra turn; only in `can't attack if
    /// extra turn` ("Medomai can't attack during extra turns.").
    ExtraTurn,
    /// `enduring story`: "you have an enduring story" (CR 702.195b).
    EnduringStory,
    /// `no enduring story`: "you don't have an enduring story"; after a
    /// static ability's `if`, "... unless you have an enduring story".
    NoEnduringStory,
    /// `max speed`: "you have max speed" (CR 702.179e). Usually written
    /// as the ability word `label "Max speed"` instead.
    MaxSpeed,
    /// `not cast this turn`: "you haven't cast a spell this turn"; `not
    /// cast from hand this turn`: "... a spell from your hand this turn".
    NoSpellsCastThisTurn {
        from_hand: bool,
    },
    /// `didn't cast this turn`: "you didn't cast a spell this turn" (the
    /// same condition, worded in the past).
    DidntCastThisTurn,
    /// `total power 8 or more` (formidable): "creatures you control have
    /// total power 8 or greater".
    TotalPower(u32),
    /// `3 different powers` (coven): "you control three or more creatures
    /// with different powers".
    DifferentPowers(u32),
    /// `during your upkeep`, `during opponent upkeep`, `during combat`,
    /// `before attackers`, `during your turn before attackers`, `during
    /// declare blockers`, `during end of combat` (CR 602.5b).
    During(antikythera_core::card::TurnTime),
    /// `spent {B}`: "{B} was spent to cast this spell" (an instant or
    /// sorcery) or "... to cast it"; `spent {R}{R}`; `spent 3 red`: "at
    /// least three red mana was spent ..." (adamant); `spent treasure`:
    /// "mana from a Treasure was spent ..." (CR 601.2h). `that spell
    /// spent 5 mana`: the spell that triggered the ability, "five or more
    /// mana was spent to cast that spell" (as a trigger's condition, "at
    /// least five mana was spent to cast it").
    ManaSpent {
        kind: antikythera_core::card::SpentKind,
        at_least: u8,
        that: bool,
    },
    /// `activation spent treasure`: "mana from a Treasure was spent to
    /// activate this ability"; `activation spent exactly 3 colors`:
    /// "exactly three colors of mana were spent to activate this ability"
    /// (`StaticCondition::ActivationSpent`).
    ActivationSpent {
        kind: antikythera_core::card::SpentKind,
        n: u8,
        exactly: bool,
    },
    /// `no mana spent`: "it wasn't cast or no mana was spent to cast it".
    NoManaSpent,
    /// `x 10 or more`: "X is 10 or more"; `x 2 or less`: "X is 2 or
    /// less" (X of the resolving spell or ability, CR 107.3).
    XIs {
        n: u32,
        at_least: bool,
    },
    /// `x 4 or greater`: "X is 4 or greater" (Vision Quest), the same as
    /// `x 4 or more`.
    XIsGreater(u32),
    /// `not kicked`: "this spell wasn't kicked"; on a card with gift, "the
    /// gift wasn't promised" (CR 702.174).
    NotKicked,
    /// `that spell kicked`: "if that spell was kicked", the spell that
    /// triggered the ability (Bloodstone Goblin).
    ThatKicked,
    /// `that spell teamwork`: "Whenever you cast a spell using teamwork"
    /// (Virtual Assistant), the spell that triggered the ability.
    ThatTeamwork,
    /// `sneak paid`, `his sneak paid`, `her sneak paid`: "this spell's
    /// sneak cost was paid" (an instant or sorcery), "its (his, her) sneak
    /// cost was paid" (CR 702.190). The pronoun: 0 its, 1 his, 2 her.
    SneakPaid(u8),
    /// `her sneak paid this turn`: "her sneak cost was paid this turn"
    /// (Karai, Future of the Foot); the pronoun as for `SneakPaid`.
    SneakPaidThisTurn(u8),
    /// `mayhem paid`: "this spell's mayhem cost was paid".
    MayhemPaid,
    /// `prowl paid`: "its prowl cost was paid", "this spell's prowl cost
    /// was paid" (CR 702.76a).
    ProwlPaid,
    /// `spent {U}{B}`: "{U}{B} was spent to cast this spell" (the
    /// Mythos cycle): mana of each of two colors (both `ManaSpent`).
    SpentBoth(antikythera_core::mana::Color, antikythera_core::mana::Color),
    /// `kicked first`, `kicked second`: "it was kicked with its {R}
    /// kicker"; `kicked twice`: "it was kicked twice" (CR 702.33f, a card
    /// with two kickers).
    KickedWith(u8),
    /// `no mana spent it` ("no mana was spent to cast it"), `no colored
    /// mana spent that spell` ("no colored mana was spent to cast that
    /// spell"): the triggering spell's.
    ThatNoneSpent {
        colored: bool,
        that: bool,
    },
    /// `surge paid`, `spectacle paid`, `freerunning paid`, `alt cost paid`
    /// ("the {1}{B} cost was paid"), `alternative paid`, `madness paid`,
    /// `foretold`, `escaped`; `this spectacle paid`: "this creature's
    /// spectacle cost was paid" (CR 118.9).
    AltPaid {
        kind: antikythera_core::card::PaidCost,
        this: bool,
    },
    /// `more votes for death`: "death gets more votes"; `more votes for
    /// torture or tied`: "torture gets more votes or the vote is tied"
    /// (CR 701.38), after the ability's vote.
    MoreVotes {
        word: String,
        index: u8,
        ties: bool,
    },
    /// `web slung`, `he web slung`, `she web slung`, `they web slung`:
    /// "it was (he was, she was, they were) cast using web-slinging" (CR
    /// 702.188). The pronoun: 0 it, 1 he, 2 she, 3 they.
    WebSlung(u8),
    /// `impending`: "this permanent's impending cost was paid and it has
    /// a time counter on it" (CR 702.176a).
    Impending,
    /// `<cond> and <cond>`: both hold ("there is an Elf card in your
    /// graveyard and this creature has a -1/-1 counter on it").
    And(Box<StaticCond>, Box<StaticCond>),
    /// `cast both creature spell and noncreature spell this turn`:
    /// "you've cast both a creature spell and a noncreature spell this
    /// turn" (each filter at least once).
    CastBoth(Box<(Filter, Filter)>),
    /// `2 creatures died this turn`: "two or more creatures died this
    /// turn"; `creature died under your control this turn`: "a creature
    /// died under your control this turn" (`who` you, `n` 1); `creature
    /// died under an opponent's control this turn` (`who` opponent).
    CreaturesDied {
        n: u32,
        who: antikythera_core::card::TurnWho,
    },
    /// `opponent controls more lands`: "an opponent controls more lands
    /// than you".
    OpponentMoreLands,
    /// `opponent controls more creatures`, `opponent has more life`,
    /// `opponent has more cards in hand`: "an opponent controls more
    /// creatures than you", ...
    OpponentHasMore(antikythera_core::card::MoreWhat),
    /// `that player hand 2 or less`, `defending player hand 2 or less`:
    /// "that player has two or fewer cards in hand", "defending player has
    /// two or fewer cards in hand" (`or more`: "two or more").
    PlayerHand {
        who: antikythera_core::card::HandPlayer,
        n: u32,
        at_most: bool,
    },
    /// `that player more cards in hand than you`: "that player has more
    /// cards in hand than you".
    PlayerMoreHand(antikythera_core::card::HandPlayer),
    /// `that player life 5 or less`: "that player has 5 or less life"
    /// (Razor Pendulum), the triggering player.
    ThatPlayerLife {
        life: i32,
        cmp: antikythera_core::card::Cmp,
    },
    /// `you control more creatures than that spell's controller`: "you
    /// control more creatures than that spell's controller" (Unified
    /// Will); `that player or that planeswalker's controller has more life
    /// than you` (Pulse of the Forge, `you_more` false). The player is the
    /// targeted one, else the controller of the object target.
    ThatCompared {
        what: antikythera_core::card::MoreWhat,
        you_more: bool,
    },
    /// `you control land of each basic land type and creature of each
    /// color`: the same words (Coalition Victory): five basic land types
    /// among lands you control and five colors among creatures you
    /// control (a multicolored creature counts for each of its colors).
    EachBasicTypeAndColor,
    /// `they control fewer lands than you`: the same words (Waking the
    /// Trolls, after `choose target opponent`), about "that player".
    ThatFewerLands,
    /// `the player is your opponent and has 4 or more cards in hand`: the
    /// same words (Fevered Visions): "that player" isn't you and has that
    /// many cards in hand.
    ThatOpponentHand(u32),
    /// `you control each creature on the battlefield with the greatest
    /// power`: the same words (Might Makes Right).
    EachGreatestPowerYours,
    /// `that opponent controls no other creatures`: the same words
    /// (Skulking Killer), about the target's controller.
    TargetControllerNoOtherCreatures,
    /// `an Aura you controlled was attached to it`: the same words (Dawn
    /// Evangel's dies trigger).
    TriggerHadYourAura,
    /// `library empty`: "your library has no cards in it".
    LibraryEmpty,
    /// `no cards in library`: the same, printed "there are no cards in
    /// your library" (Living Conundrum).
    NoCardsInLibrary,
    /// `void`: "a nonland permanent left the battlefield this turn or a
    /// spell was warped this turn".
    Void,
    /// `not your main phase`: "it isn't your main phase".
    NotYourMainPhase,
    /// `cast from anywhere other than hand`: "this spell was cast from
    /// anywhere other than your hand".
    NotCastFromHand,
    /// `not cast from hand`: "this spell wasn't cast from your hand" (a
    /// copy wasn't cast, so it qualifies).
    WasntCastFromHand,
    /// `you cast it`: "you cast it" (from any zone).
    WasCast,
    /// `first spell this game`: "this spell is the first spell you've
    /// cast this game" (First Contact).
    FirstSpellThisGame,
    /// `you control 5 differently named land`: "you control five or more
    /// differently named lands" (Seven of Nine, Unassimilated; the filter
    /// without its controller).
    DifferentlyNamedAtLeast(Filter, u32),
    /// `revealed 6 different mana values`: "cards with at least six
    /// different mana values are revealed this way" (Atemsis, All-Seeing),
    /// inside `if you do` after `you may you reveals hand`: the cards in
    /// your hand.
    RevealedManaValuesAtLeast(u32),
    /// `x where differently named land you control 6 or more`: "X is 6 or
    /// more", where an earlier sentence said "where X is the number of
    /// ..." (The Destruction of Praxis): the count again, as it resolves.
    XWhereAtLeast(Box<CountExpr>, u32),
    /// `x where devotion blue at least library`: "X is greater than or
    /// equal to the number of cards in your library" (Thassa's Oracle).
    XWhereAtLeastLibrary(Box<CountExpr>),
    /// `that creature entered from graveyard or you cast it from
    /// graveyard` (0), `they entered or were cast from graveyard` (1),
    /// `one or more of them entered from exile or was cast from exile`
    /// (2): the triggering object was put onto the battlefield from the
    /// zone or cast from it.
    CameFrom {
        zone: antikythera_core::state::Zone,
        wording: u8,
    },
    /// `none of them cast with mana`: "none of them were cast or no mana
    /// was spent to cast them" (Satoru, the Infiltrator; every object of a
    /// batched trigger): `NoManaSpent` in other words.
    NoneCastWithMana,
    /// `it was cast` (also `he was cast`, `she was cast`, `they were
    /// cast`): "he was cast" by the card's pronoun (Anti-Venom); the same
    /// condition as `you cast it`.
    WasCastPassive,
    /// `put any counter this turn`: "you put a counter on a creature this
    /// turn" (any kind).
    PutAnyCounterThisTurn,
    /// `attacked with 3 Merfolk this turn`: "you attacked with three or
    /// more Merfolk this turn".
    AttackedWithAtLeast(Filter, u32),
    /// `total toughness 10 or more`: "creatures you control have total
    /// toughness 10 or greater".
    TotalToughness(u32),
}

/// What an `instead` sentence checks.
#[derive(Clone, Eq, PartialEq, Debug, Serialize)]
pub enum InsteadCond {
    /// `kicked`: "this spell was kicked".
    Kicked,
    /// `if it was kicked, ... instead`: the same, printed "If it was
    /// kicked" (Desolation Giant's enters trigger, Cinderclasm).
    KickedIt,
    /// `clash ...; if you win, ... instead`: "If you win, ... instead."
    /// (Whirlpool Whelm, CR 701.23): the clash before it was won.
    WonClash,
    Static(StaticCond),
    /// `target 1 is Human` ("it's a Human"), `that target 1 is Human`
    /// ("that creature is a Human"): the target as it resolves.
    Target {
        n: usize,
        that: bool,
        filter: Filter,
    },
    /// `the sacrificed creature was legendary`: "If the sacrificed
    /// creature was legendary, draw three cards instead."
    ThisWay(ThisWayCond),
    /// `if that land is Mountain, deal 2 damage instead` ("If that land
    /// is a Mountain, this creature deals 2 damage instead.", Akoum
    /// Hellkite): the triggering object (`IT_TRIGGER`), as it is or as it
    /// last existed (CR 608.2h). The check's `noun` and `tense` are the
    /// wording; `negated` is not allowed.
    It {
        filter: Filter,
        check: TargetCheck,
    },
}

/// How a conditional sentence prints its condition.
#[derive(Copy, Clone, Eq, PartialEq, Debug, Default, Serialize)]
pub enum IfWording {
    /// "If <condition>, <effect>."
    #[default]
    Lead,
    /// "If <condition>, it also <effect>."
    Also,
    /// "<Effect> if <condition>."
    After,
    /// `<sentence> also if <condition>`: "It also gets +1/+0 until end of
    /// turn if you control a Mouse." (Might of the Meek).
    AlsoAfter,
    /// `<clause> unless <condition>`: "<Effect> unless <condition>." (the
    /// effect happens only if the condition doesn't hold).
    Unless,
    /// `when resolution 3, <sentence>`: "When this ability resolves for
    /// the third time this turn, Gimli fights up to one target creature
    /// you don't control." (Gimli, Mournful Avenger): a reflexive trigger
    /// (CR 603.12, its own targets) on the `NthResolution` condition; the
    /// one sentence is a `WhenYouDo`.
    Reflexive,
    /// `<sentence> if target 1 is <filter> or if <condition>`: "Destroy
    /// target nonland permanent if it's a creature or if {G}{W} was spent
    /// to cast this spell." (Mythos of Nethroi): the one sentence is a
    /// trailing `IfTarget` check, and the sentence happens if either
    /// holds as it resolves.
    OrAfter,
}

/// `<filter> was exiled this way`, `you discarded card this way`, `the
/// sacrificed creature was Human`.
#[derive(Clone, Eq, PartialEq, Debug, Serialize)]
pub struct ThisWayCond {
    pub verb: antikythera_core::card::ThisWay,
    pub filter: Option<Filter>,
    /// The filter names cards ("a creature card"), not permanents.
    pub card: bool,
    /// "wasn't".
    pub negated: bool,
    pub wording: ThisWayWording,
}

/// How a `ThisWay` is written and printed: "exiled", "sacrificed", ...;
/// a card put into a hand was "returned".
pub fn this_way_word(v: antikythera_core::card::ThisWay) -> &'static str {
    use antikythera_core::card::ThisWay;
    match v {
        ThisWay::Exiled => "exiled",
        ThisWay::Sacrificed => "sacrificed",
        ThisWay::Destroyed => "destroyed",
        ThisWay::Discarded => "discarded",
        ThisWay::Milled => "milled",
        ThisWay::PutInHand | ThisWay::Returned => "returned",
        ThisWay::Tapped => "tapped",
        ThisWay::Shuffled => "shuffled",
        ThisWay::Revealed => "revealed",
        ThisWay::PutInGraveyard => "graveyarded",
        ThisWay::Damaged | ThisWay::DamagedPlayer => "damaged",
        ThisWay::PutOntoBattlefield => "put",
        ThisWay::Searched => "searched",
        ThisWay::ExcessDamaged => "excess damaged",
        ThisWay::Countered => "countered",
        ThisWay::Drawn => "drawn",
        ThisWay::PutOnTop => "topped",
        ThisWay::Attached => "attached",
    }
}

/// Whether `StaticCond::ThatPlayer` can hold `c`: a condition whose
/// wording starts "you control", "you have exactly", "you didn't cast" or
/// "you had another", so that it prints for "they" or "that player".
pub fn that_player_cond(c: &StaticCond) -> bool {
    match c {
        StaticCond::YouControl { .. } | StaticCond::HandExactly(_) => true,
        StaticCond::Or(a, b) => {
            matches!(
                (&**a, &**b),
                (StaticCond::HandExactly(_), StaticCond::HandExactly(_))
            )
        }
        StaticCond::Not(a) => matches!(
            &**a,
            StaticCond::CastThisTurn {
                at_least: 1,
                other: false,
                ..
            }
        ),
        // "that player had another land enter the battlefield under their
        // control this turn" (Tunnel Ignus).
        StaticCond::EnteredWith { filter, had: true } => {
            filter.relation == antikythera_core::card::Relation::Other
        }
        _ => false,
    }
}

/// The `ThisWay` a word names. Not `tapped`: "the tapped creature's
/// power" is station's count only, which the engine reads as toughness
/// for a creature that "stations permanents using its toughness"
/// (Tapestry Warden, CR 702.184a); written by hand it would too.
pub fn this_way_verb(w: &str) -> Option<antikythera_core::card::ThisWay> {
    use antikythera_core::card::ThisWay;
    [
        ThisWay::Exiled,
        ThisWay::Sacrificed,
        ThisWay::Destroyed,
        ThisWay::Discarded,
        ThisWay::Milled,
        ThisWay::PutInHand,
        ThisWay::Shuffled,
        ThisWay::Revealed,
        ThisWay::PutInGraveyard,
        ThisWay::Damaged,
        ThisWay::Drawn,
        ThisWay::PutOnTop,
    ]
    .into_iter()
    .find(|v| this_way_word(*v) == w)
}

#[derive(Clone, Eq, PartialEq, Debug, Serialize)]
pub enum ThisWayWording {
    /// "If a creature card was exiled this way".
    Was,
    /// `at least one creature card was exiled this way`: "If at least one
    /// creature card was exiled this way" (Soul-Shackled Zombie).
    AtLeastOne,
    /// `at least one creature card was exiled this way late`: `AtLeastOne`
    /// printed after the sentence it governs, "You gain 2 life if at
    /// least one creature card was exiled this way." (Kaya, Orzhov
    /// Usurper).
    AtLeastOneLate,
    /// `at least one Angel card is milled this way`: "If at least one
    /// Angel card is milled this way" (Renegade Reaper), the present
    /// tense.
    AtLeastOneIs,
    /// "If an artifact is destroyed this way".
    Is,
    /// `card is put into exile this way`: "If a card is put into exile
    /// this way" (Corpse Appraiser): `Is` of an exile.
    IsPutIntoExile,
    /// `when creature is put onto battlefield this way`: "When a creature
    /// is put onto the battlefield this way" (Vivien's Invocation).
    IsPutOntoBattlefield,
    /// `... is milled this way late`: `Is` printed after the sentence it
    /// governs, "You gain 2 life if a Lesson card is milled this way."
    /// (Sparring Dummy).
    IsLate,
    /// "If you discarded a card this way", "If you put an artifact card
    /// into your hand this way".
    You,
    /// `you discard land card this way`: the present tense, "If you
    /// discard a land card this way" (Silvan Reveler).
    YouNow,
    /// `that player discards artifact card this way`: "If that player
    /// discards an artifact card this way" (Lumengrid Augur): the
    /// discarding player is the target; any card this resolution
    /// discarded counts.
    ThatPlayerNow,
    /// `you returned Squirrel card to hand this way`: "returned a
    /// Squirrel card to your hand this way" (Cache Grab), put into the
    /// hand.
    Returned,
    /// `you return nonland card to hand this way`: the present tense, "If
    /// you return a nonland card to your hand this way" (Vengeful Rebirth).
    ReturnedNow,
    /// `you drew cards this way`: "If you draw one or more cards this way"
    /// (Transcendent Archaic): a card put into the hand, from the library.
    Drew,
    /// `you drew 3 or more cards this way`: "If you draw three or more
    /// cards this way" (Sarek, Federation Ambassador).
    DrewAtLeast(u8),
    /// "If the sacrificed creature was a Human": the noun.
    The(String),
    /// `the sacrificed creature was red late`: `The` printed after the
    /// sentence it governs, "Lyzolda deals 2 damage to any target if the
    /// sacrificed creature was red." (Lyzolda, the Blood Witch).
    TheLate(String),
    /// `the exiled card is mana value 1 or less`: "If the card's mana
    /// value is 1 or less" (Soul Search): the noun; the filter is the
    /// mana value alone.
    TheMv(String),
    /// `that card put is enchantment card`: "If that card is an enchantment
    /// card" (Summoner's Grimoire), about the card just put onto the
    /// battlefield.
    ThatCardIs,
    /// `that creature put is Bird`: "If that creature is a Bird" (Splash
    /// Portal), the same check of the permanent as it is on the
    /// battlefield.
    ThatCreatureIs,
    /// `it put is Equipment`: "If it's an Equipment" (The Invincible Iron
    /// Man), the same check printed with "it".
    ItIs,
    /// `that artifact is graveyarded this way`: "If that artifact is put
    /// into a graveyard this way" (Tuktuk Scrapper, after "destroy target
    /// artifact"): any card the resolution moved so, the target being
    /// the only one; the noun as written.
    ThatIs(String),
    /// `that creature dies this way`: "If that creature dies this way"
    /// (Kalitas, Bloodchief of Ghet, after "Destroy target creature"):
    /// put into a graveyard from the battlefield by the resolution.
    ThatDies(String),
    /// `creature an opponent controls is excess damaged this way`: "If
    /// the creature the opponent controls is dealt excess damage this
    /// way" (The Last Agni Kai, CR 120.4a): `that much` inside is the
    /// excess dealt to the matching permanents.
    IsDealtExcess,
    /// `it deals excess damage this way`: "When it deals excess damage
    /// this way" (Unleash the Inferno): the spell's damage, to any
    /// permanent.
    ItDealsExcess,
    /// `you exiled 4 or more cards this way [late]`: "if you exiled four
    /// or more cards this way" (Portent of Calamity): at least that many
    /// (no filter); `late` prints it after the sentence it governs.
    YouAtLeast { n: u8, late: bool },
    /// `two cards that share card type were milled this way`: "If two
    /// cards that share a card type were milled this way" (The Tale of
    /// Tamiyo; `ThisWayCond::shared_type`); no filter.
    TwoShareType,
    /// `two cards that share card type are discarded this way`: the
    /// present tense, "If two cards that share a card type are discarded
    /// this way" (Rowdy Crew).
    TwoShareTypeAre,
    /// `two nonland cards that share a color were milled this way`: "If
    /// two nonland cards that share a color were milled this way"
    /// (Sphinx's Tutelage; `ThisWayCond::shared_color`): two of the
    /// objects moved so, each matching the filter, share a color.
    TwoShareColor,
    /// `two or more of those exiled cards have same name`: "If two or more
    /// of those cards have the same name" (Scalpelexis;
    /// `ThisWayCond::shared_name`); no filter.
    SameName,
    /// `the last exiled card isn't land card`: "If the last card exiled
    /// isn't a land card" (Rally the Horde; `ThisWayCond::last`): the
    /// noun.
    TheLast(String),
    /// `when many Equipment attached this way, ...`: "When one or more
    /// Equipment become attached to that creature this way, ..." (Thorin,
    /// Mountain-king), after `attach ... to target creature`.
    BecomeAttached,
    /// `when many card milled this way, ...`: "When one or more cards are
    /// milled this way, ..." (Saruman of Many Colors).
    ManyAre,
}
