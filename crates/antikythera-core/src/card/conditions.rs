//! Conditions: what a conditional static ability, an activation
//! restriction or an "if" in an effect checks (`StaticCondition`, held in
//! the pool and named by index), a triggered ability's intervening "if"
//! (`Condition`, CR 603.4), and what an effect checks as it resolves
//! (`EffectCond`, `ThisWayCond`), with the types only they hold. What a
//! count holds too stays in `card.rs`: `TurnEvent`, `TurnCount`,
//! `TurnWho`, `ThisWay`, `Cmp`. Everything here is re-exported from
//! `card`, which is the path the rest of the workspace uses.

use serde::{Deserialize, Serialize};

use crate::mana::Color;

use super::{
    Cmp, CountExpr, CounterKind, ObjEvent, ObjFilter, ThisWay, TurnCount, TurnEvent, TurnWho,
};

/// What a source-history condition asks about the source
/// (`StaticCondition::SourceHistory`).
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum SourceHistory {
    /// "you've put one or more +1/+1 counters on this creature this turn"
    /// (`plus`), "you put a counter on this creature this turn".
    CountersPut { plus: bool },
    /// "it has dealt damage" (`combat`: combat damage) since it became
    /// this object, negated for "as long as it hasn't dealt damage yet".
    DealtDamage { combat: bool },
    /// "this creature entered the battlefield this turn", negated for
    /// "if this creature didn't enter the battlefield this turn".
    EnteredThisTurn,
    /// "if Tolsimir attacked this combat": declared as an attacker in the
    /// current combat.
    AttackedThisCombat,
    /// "if this creature dealt damage to an opponent this turn" (Dunerider
    /// Outlaw): to a player other than you (`GameState::
    /// damaged_players_this_turn`).
    DamagedOpponentThisTurn,
    /// "if this creature attacked or blocked this turn" (Inferno Hellion):
    /// declared as an attacker or a blocker this turn.
    AttackedOrBlockedThisTurn,
    /// "if this creature has another activated ability" (Tazri, Stalwart
    /// Survivor), asked by an activated ability of it: any other, one that
    /// can't be activated now or from the battlefield included (its ruling).
    AnotherActivated,
    /// "if this creature didn't attack this turn" (Homicidal Brute, with
    /// `Not`): declared as an attacker this turn.
    AttackedThisTurn,
    /// "if it was blocked this turn" (Fyndhorn Druid): a creature was
    /// declared blocking it this turn, or an effect had one block it.
    WasBlockedThisTurn,
    /// "this creature blocked or was blocked by a blue creature this turn"
    /// (Sea Troll): the other creature as the block was declared.
    BlockedWithColorThisTurn(Color),
}

/// What a conditional static ability checks (threshold, metalcraft,
/// delirium, "during your turn", "as long as you control an Island").
#[derive(Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum StaticCondition {
    /// "if it exploited that creature" (Silumgar Scavenger, CR 702.110b):
    /// the source sacrificed the triggering creature to its exploit
    /// ability. Judged as an effect resolves only.
    ExploitedThat,
    /// "seven or more cards are in your graveyard" (threshold).
    CardsInGraveyard(u32),
    /// "there are seven or more cards in exile": every player's exile
    /// (Ketramose, the New Dawn). Judged where it is read (an attack or
    /// block restriction, a trigger's condition), not in the layers.
    CardsInExile(u32),
    /// "there are two or more unlocked doors among Rooms you control"
    /// (CR 709.5j).
    UnlockedDoors(u32),
    /// "there are eight or more different names among unlocked doors of
    /// Rooms you control" (Promising Stairs; CR 709.5: an unlocked door's
    /// name is the permanent's).
    UnlockedDoorNames(u32),
    /// "you own a card named Hedron Alignment in exile, in your hand, in
    /// your graveyard, and on the battlefield": a card with the source's
    /// name in each of the four zones (`GameState::owns_named_everywhere`).
    OwnNamedEverywhere,
    /// "there are four or more card types among cards in your graveyard"
    /// (delirium).
    CardTypesInGraveyard(u32),
    /// "you control three or more artifacts" (metalcraft); `at_least` 1 is
    /// "you control an Island".
    YouControl {
        filter: ObjFilter,
        at_least: u32,
    },
    /// "it's your turn" ("during your turn"). The turn change bumps the
    /// characteristics cache.
    YourTurn,
    /// "during turns other than yours": it isn't the controller's turn.
    /// The turn change bumps the characteristics cache, as for `YourTurn`.
    NotYourTurn,
    /// "if it's not their turn": "they" is the player the ability
    /// triggered for ("Whenever a player casts a spell, if it's not their
    /// turn, ...") or a spell's targeted player; false without one.
    NotTheirTurn,
    /// "If target player has exactly 10 life": the life total of the
    /// player the ability triggered for, else the resolving spell's first
    /// targeted player, compared with `n` (judged by `condition_about`;
    /// never in a static ability).
    ThatLife {
        n: i32,
        cmp: Cmp,
    },
    /// "If they lost life this turn" (Thought-Stalker Warlock): the
    /// resolving spell or ability's first targeted player lost life this
    /// turn (CR 119.3; judged by `Engine::if_condition_holds`, false
    /// elsewhere).
    ThatLostLife,
    /// "If you won" after "Whenever you clash" (CR 701.23): the trigger's
    /// amount is 1 for a won clash (`KeywordAction::Clash`; judged by
    /// `Engine::if_condition_holds`, false elsewhere).
    WonClash,
    /// "Whenever this creature attacks the player with the most life or
    /// tied for most life" (Preacher of the Schism): the triggering
    /// attacker attacks a player whose life total no player's exceeds
    /// (judged by `GameState::condition_for`; false elsewhere).
    DefenderMostLife,
    /// A question about players, attacks or commanders (`SeatCond`).
    Seat(super::SeatCond),
    /// "if a Rat is attacking" (any attacking creature matching), "if a
    /// creature is attacking you" (`you`: attacking the controller, not a
    /// planeswalker or battle, CR 506.3). Judged as the effect happens or
    /// the cost is determined; not in a static ability.
    Attacking {
        filter: ObjFilter,
        you: bool,
    },
    /// "if its toughness was less than 1" in "Whenever a creature an
    /// opponent controls dies, ...": the triggering object matches, as it
    /// is or as it last existed (CR 603.10a); false without one.
    TriggerIs(ObjFilter),
    /// "it's your main phase" (CR 505.1), "it's your combat phase" (CR
    /// 506.1), and "it's the first combat phase of the turn": for effects
    /// that add phases (`Effect::AdditionalPhases`), judged as they
    /// resolve.
    YourMainPhase,
    YourCombatPhase,
    FirstCombatPhase,
    /// "it's the first end step of the turn" (CR 500.10: an additional
    /// end step is the second).
    FirstEndStep,
    /// "if equipped creature didn't deal combat damage to a creature this
    /// turn" (Thirsting Axe, with `Not`): the permanent the source is
    /// attached to dealt combat damage to a creature this turn
    /// (`GameState::combat_damaged_creature_this_turn`). Judged by
    /// triggers and effects, not by a static ability.
    HostCombatDamagedCreature,
    /// "if it isn't being declared as an attacker" (Verity Circle, after
    /// "Whenever a creature ... becomes tapped"): the tapping isn't
    /// attacking's own (CR 508.1f; `GameState::declaring_attackers`, set
    /// while attackers are tapped as they're declared). Judged by
    /// triggers, not by a static ability.
    NotBeingDeclaredAttacker,
    /// "if it has dealt 10 or more damage to that player this turn"
    /// (Vessel of the All-Consuming): the damage the source dealt to the
    /// triggering player this turn, in all
    /// (`GameState::damage_to_players_this_turn`), is at least this.
    /// Judged by triggers, not by a static ability.
    SourceDamagedThatPlayer(u32),
    /// "if Chandra has dealt 3 or more damage this turn": all the damage
    /// the source dealt this turn, to anything
    /// (`GameState::damage_by_source_this_turn`), is at least this.
    SourceDamagedThisTurn(u32),
    /// "if Wolverine dealt damage to another creature this turn"
    /// (`GameState::damaged_by_this_turn`).
    SourceDamagedOtherCreature,
    /// "At the beginning of enchanted player's first upkeep each turn"
    /// (Paradox Haze): the current step is the turn's first upkeep step
    /// (an additional one, CR 500.10, is the second).
    FirstUpkeep,
    /// "this is the second time this ability has resolved this turn": the
    /// resolving ability's object has resolved it this many times this
    /// turn, counting this time.
    NthResolution(u8),
    /// "as long as it's attacking" (the source).
    SourceAttacking,
    /// "unless it's attacking or blocking" (Tromokratis): the source is
    /// neither an attacking nor a blocking creature.
    SourceNotInCombat,
    /// "as long as it attacked a battle this turn" (the source, CR
    /// 310.5).
    SourceAttackedBattle,
    /// "if your life total is greater than or equal to the last noted
    /// life total for this enchantment" (Sigarda's Splendor): the source's
    /// `Chosen::NotedLife`; false with none noted.
    LifeAtLeastNoted,
    /// "as long as it's enchanted" / "as long as it's equipped".
    SourceEnchanted,
    SourceEquipped,
    /// "as long as this creature is monstrous" (CR 701.37b).
    SourceMonstrous,
    /// "as long as this creature is renowned", "if it's renowned" (CR
    /// 702.112b).
    SourceRenowned,
    /// "this creature is suspected" (`true`) or "it's not suspected" (CR
    /// 701.60).
    SourceSuspected(bool),
    /// "as long as an opponent has 10 or less life"; "as long as you have
    /// 30 or more life" (`at_least`), "you have 5 or less life".
    OpponentLifeAtMost(i32),
    YourLife {
        n: i32,
        at_least: bool,
    },
    /// "if you have exactly 1 life" (Near-Death Experience).
    YourLifeExactly(i32),
    /// Your life total against your starting life total (CR 103.4): at
    /// least `at_least` more than it ("greater than": 1; "at least 10
    /// greater", "at least 7 life more": 10, 7; "greater than or equal
    /// to": 0), or with `below`, less than it.
    LifeVsStarting {
        at_least: i32,
        below: bool,
    },
    /// "your life total is less than or equal to half your starting life
    /// total" (CR 103.4; Cecil, Dark Knight).
    LifeAtMostHalfStarting,
    /// "a player has 13 or less life".
    AnyPlayerLifeAtMost(i32),
    /// "you have more life than an opponent".
    MoreLifeThanOpponent,
    /// "there are three or more basic land types among lands you control"
    /// (domain, CR 305.6).
    BasicLandTypes(u32),
    /// "an opponent has three or more poison counters" (corrupted).
    OpponentPoisonAtLeast(u32),
    /// "this creature has four or more oil counters on it" (`at_least`);
    /// "there are no arrowhead counters on this artifact" (`n` 0).
    SourceCounters {
        kind: CounterKind,
        n: u32,
        at_least: bool,
    },
    /// "Exile this enchantment: ... If it had seven or more verse counters
    /// on it, ..." (Lost Isle Calling): `n` or more. Like `SourceCounters`,
    /// read from the source as it last existed once it has left (CR
    /// 608.2h), an intervening "if" too (the rulings for Simic Ascendancy).
    SourceCountersHad {
        kind: CounterKind,
        n: u32,
    },
    /// "it has an even number of counters on it" (`even`; zero is even),
    /// "an odd number": of every kind together (Sab-Sunen).
    SourceCounterParity {
        even: bool,
    },
    /// "defending player controls an Island" (the opponent, judged as
    /// attackers are declared); `at_least` 0: "defending player controls
    /// no Glimmer creatures".
    DefenderControls {
        filter: ObjFilter,
        at_least: u32,
    },
    /// "there is a Mountain on the battlefield", "there are five or more
    /// Islands on the battlefield": permanents of any controller.
    OnBattlefield {
        filter: ObjFilter,
        at_least: u32,
    },
    /// "defending player is poisoned" (an opponent, judged as attackers
    /// are declared).
    DefenderPoisoned,
    /// "defending player has a rad counter" (Nightkin Ambusher).
    DefenderRad,
    /// "at least two other creatures attack" (`at_least` 2), "a black or
    /// green creature also attacks" (`also`), "... block" (`block`): of
    /// "can't attack unless" / "can't block unless", judged on the whole
    /// declaration (CR 508.1c, 509.1c).
    OthersInCombat {
        filter: ObjFilter,
        at_least: u32,
        also: bool,
        block: bool,
    },
    /// "you control more creatures than defending player" (`attacking`
    /// false) / "than attacking player": than an opponent.
    MoreCreaturesThanOpponent {
        attacking: bool,
    },
    /// "you control no untapped lands": fewer than one.
    YouControlNone(ObjFilter),
    /// "a player controls no creatures": some player in the game, you
    /// included, controls none matching (Sothera, the Supervoid).
    PlayerControlsNone(ObjFilter),
    /// "If you control a Villain with greater mana value than that
    /// creature" (Evil's Thrall): you control a permanent matching the
    /// filter whose mana value is greater than the resolution's target
    /// `target`'s (as it is, or last existed). Judged only as an effect
    /// resolves.
    YouControlGreaterMv {
        filter: ObjFilter,
        target: u8,
    },
    /// "if you control a white permanent other than that creature or
    /// Sorin" (Sorin, Ravenous Neonate): you control a permanent matching
    /// the filter other than the resolution's target `target`. Judged
    /// only as an effect resolves.
    YouControlOtherThanTarget {
        filter: ObjFilter,
        target: u8,
    },
    /// "If another creature died this turn, draw a card." (Chain
    /// Assassination): a creature matching the filter other than the
    /// resolution's target `target` died this turn. Judged only as an
    /// effect resolves.
    DiedOtherThanTarget {
        filter: ObjFilter,
        target: u8,
    },
    /// "if it's attached to a creature you control": the triggering
    /// object is attached to a permanent matching the filter (Stolen
    /// Uniform's Equipment). Judged by a triggered ability only.
    TriggerAttachedTo(ObjFilter),
    /// "you control two or fewer other lands" (the fast lands): at most
    /// `n` permanents matching the filter.
    YouControlAtMost {
        filter: ObjFilter,
        n: u32,
    },
    /// "you control an Urza's Mine and an Urza's Power-Plant": at least
    /// one permanent matching each filter.
    YouControlEach(Vec<ObjFilter>),
    /// "if it attacked during your last turn" (Giant Turtle, Goblin Rock
    /// Sled): the source was declared as an attacker during its
    /// controller's most recent turn before this one (or this one, while
    /// it is not theirs).
    AttackedLastTurn,
    /// "unless it's paired with a creature with soulbond" (Flowering
    /// Lumberknot; CR 702.95b): the source is paired with a creature that
    /// has soulbond.
    PairedWithSoulbond,
    /// The entering object was cast with escape ("escapes with").
    Escaped,
    /// Hellbent-style: "you have N or fewer cards in hand" (`at_most`) /
    /// "N or more".
    CardsInHand {
        n: u32,
        at_most: bool,
    },
    /// "you have exactly thirteen cards in your hand" (Triskaidekaphile).
    HandExactly(u32),
    /// "each player has no cards in hand" (Howltooth Hollow).
    EachHandEmpty,
    /// "a library has twenty or fewer cards in it" (Shelldock Isle): any
    /// player's.
    LibraryAtMost(u32),
    /// "if you have 200 or more cards in your library" (Battle of Wits).
    YourLibraryAtLeast(u32),
    /// "if a graveyard has twenty or more cards in it" (Visions of
    /// Beyond), "as long as there are ten or more cards in a single
    /// graveyard": any one player's.
    AnyGraveyardAtLeast(u32),
    /// "if this card is in your graveyard with a creature card directly
    /// above it" (Death Spark; `0`), "with three or more creature cards
    /// above it" (Nether Shadow): the source where it is, by the order of
    /// the graveyard (CR 404.2).
    CreatureCardsAbove(u32),
    /// "if each player has 10 or less life" (Cryptolith Fragment).
    EachPlayerLifeAtMost(i32),
    /// "as long as an opponent owns a card in exile" (Warden of the
    /// Beyond).
    OpponentOwnsCardInExile,
    /// "if you control a Ring-bearer" (`source` false, CR 701.54a), "as
    /// long as Frodo Baggins is your Ring-bearer" (`source`).
    RingBearer {
        source: bool,
    },
    /// "if you played a land this turn" (River of Tears; CR 305.1).
    PlayedLandThisTurn,
    /// "if an opponent has at least four more cards in hand than you"
    /// (Teachings of the Archaics), "controls at least four more
    /// creatures" (Avatar of Might): any one opponent's count is at least
    /// `by` more than yours. Judged where it is read, not by a static
    /// ability's layers.
    OpponentHasMoreBy {
        what: MoreWhat,
        by: u8,
    },
    /// "if you control more creatures than each other player" (Advice
    /// from the Fae): yours is greater than every other player's. Judged
    /// where it is read, not by a static ability's layers.
    MoreThanEach(MoreWhat),
    /// "if a player has more cards in hand than each other player"
    /// (Sokenzan Renegade): some player's count is greater than every
    /// other player's. Judged where it is read.
    APlayerMoreThanEach(MoreWhat),
    /// "if its controller has three or more poison counters" (Bring the
    /// Ending), "if its controller is poisoned" (Corrupted Resolve): the
    /// controller of the resolving effect's `n`th target (as it last
    /// existed once it has left) has at least `at_least` poison counters.
    /// Only while an effect resolves.
    TargetControllerPoison {
        n: u8,
        at_least: u32,
    },
    /// "if you're the defending player" (Kazuul, Tyrant of the Cliffs; CR
    /// 506.2): the triggering attacker attacks you, or a planeswalker you
    /// control or a battle you protect. Only with a triggering attacker.
    YouDefending,
    /// "If this ability has been activated four or more times this turn"
    /// (Initiates of the Ebon Hand): the source's counted abilities
    /// (`ActivatedAbility::counted`) activated at least N times this turn
    /// (`GameState::activated_once`), this activation included.
    ActivatedThisTurn(u32),
    /// The entering or resolving object was kicked (CR 702.33c): "If this
    /// creature was kicked, it enters with ..." and the abilities it then
    /// has.
    Kicked,
    /// The spell or permanent was bargained (CR 702.166b): "If this spell
    /// was bargained", "if it was bargained". A card in hand counts as
    /// bargained if it could be ("This spell costs {2} less to cast if
    /// it's bargained", judged as the spell is offered).
    Bargained,
    /// Its offspring cost was paid (CR 702.175a).
    OffspringPaid,
    /// "If this spell was cast using teamwork": its teamwork cost was paid.
    Teamwork,
    /// "If a Dragon was beheld": the spell's behold cost was paid (CR
    /// 701.69).
    Beheld,
    /// "If evidence was collected", "if this spell's additional cost was
    /// paid": its optional additional cost (`CardDef::optional_cost`) was
    /// paid. A card in hand counts as paid when the cost could be ("This
    /// spell costs {2} less to cast if evidence was collected").
    OptionalCostPaid,
    /// The source is saddled (CR 702.171b): "whenever this creature
    /// attacks while saddled".
    Saddled,
    /// "there are two or more instant and/or sorcery cards in your
    /// graveyard" (spell mastery), "three or more creature cards".
    GraveyardCards {
        filter: ObjFilter,
        at_least: u32,
    },
    /// "you have no land cards in hand": no card in your hand matches.
    NoCardInHand(ObjFilter),
    /// Either holds ("you control a Desert or there is a Desert card in
    /// your graveyard").
    Or(Box<StaticCondition>, Box<StaticCondition>),
    /// The other doesn't hold: a conditional static ability's "Otherwise,
    /// it gets -2/-2." (CR 611.3a).
    Not(Box<StaticCondition>),
    /// The condition judged for "that player" in place of you: the player
    /// the ability triggered for, else the targeted player ("unless they
    /// control two or more basic lands", Furnace Punisher; "if that player
    /// didn't cast a creature spell this turn", Predatory Advantage).
    /// Judged where it is read; without such a player it doesn't hold.
    ThatPlayer(Box<StaticCondition>),
    /// "you control three or more creatures that share a creature type"
    /// (Littjara Kinseekers; CR 205.3m, a changeling has every creature
    /// type): some creature type at least `n` of your creatures have.
    /// Judged where it is read.
    SharedCreatureType(u32),
    /// You could cast a sorcery now (CR 307.1: your main phase, the stack
    /// empty but for the source): "You may cast this spell as though it had
    /// flash if you pay {2} more to cast it" is flash and {2} more while
    /// this doesn't hold.
    SorceryTiming,
    /// The condition as the spell was cast ("If you cast this spell during
    /// your main phase", "if you controlled a Mount as you cast this
    /// spell"): judged then and remembered by the spell (the definition's
    /// `cast_snapshot`).
    AsCast(Box<StaticCondition>),
    /// "an opponent has eight or more cards in their graveyard".
    OpponentGraveyard(u32),
    /// "defending player has seven or more cards in their graveyard"
    /// (Vantress Gargoyle, in an attack restriction): judged like
    /// `DefenderPoisoned`, for the creature's opponent.
    DefenderGraveyard(u32),
    /// "there are five or more mana values among cards in your graveyard".
    ManaValuesInGraveyard(u32),
    /// "an opponent controls a Human" (judged now, unlike
    /// `DefenderControls`).
    OpponentControls {
        filter: ObjFilter,
        at_least: u32,
    },
    /// "it's untapped", "it's a Wall", "this permanent is a creature": the
    /// source matches (characteristics and status).
    SourceIs(ObjFilter),
    /// "it's modified" (CR 700.9): it has a counter, is equipped, or is
    /// enchanted by an Aura its controller controls.
    SourceModified,
    /// "if Shirei is still on the battlefield": the source, the same
    /// object (CR 400.7), is on the battlefield (no last known
    /// information).
    SourceOnBattlefield,
    /// "green is the most common color among all permanents or is tied for
    /// most common" (Sulam Djinn): each permanent counts once for each of
    /// its colors, and a color of none is never the most common.
    MostCommonColor(crate::mana::Color),
    /// "there are five colors among permanents you control, there are six
    /// or more card types among permanents you control and/or cards in your
    /// graveyard, and your life total is greater than or equal to your
    /// starting life total" (Happily Ever After). An intervening "if"
    /// only: the layers never ask it.
    HappilyEverAfter,
    /// "When a player other than this creature's owner controls it"
    /// (Bronze Bombshell, a state trigger, CR 603.8): the source's
    /// controller isn't its owner.
    SourceNotOwned,
    /// "If it entered under your control" after an effect returns a card
    /// (Phelia, Exuberant Shepherd): what this resolution returned is on
    /// the battlefield under your control. Only an `IfCondition` asks it.
    ItEnteredUnderYourControl,
    /// "it's attacking alone" (CR 506.5).
    SourceAttackingAlone,
    /// "this creature has been exerted this turn" (Combat Celebrant, CR
    /// 701.43): exerted by the active player, whose untap step ends every
    /// exert of theirs before it.
    SourceExertedThisTurn,
    /// "if this creature attacked or blocked this combat" (the Clockwork
    /// creatures): it is an attacking or blocking creature of the combat
    /// now ending.
    SourceAttackedOrBlocked,
    /// Pack tactics: "if you attacked with creatures with total power 6 or
    /// greater this combat": the creatures you declared as attackers this
    /// combat, their total power as they were declared.
    AttackedTotalPower(u16),
    /// "this creature is blocked" (CR 509.1h).
    SourceBlocked,
    /// "at least one creature is blocking this creature": blocked, by a
    /// creature still blocking it.
    SourceBeingBlocked,
    /// "equipped creature is legendary": the permanent the source is
    /// attached to matches.
    AttachedIs(ObjFilter),
    /// "as long as it's blocking or blocked by a Goblin or Orc" (Sting,
    /// the Glinting Dagger, of the equipped creature; CR 509.1g): the
    /// permanent the source is attached to is blocking, or blocked by, a
    /// creature matching the filter. Declaring blockers bumps the cache
    /// (`combat_bump`, `CardDef::combat_static`).
    AttachedInCombatWith(ObjFilter),
    /// "if you cast it from your hand", "if this spell was cast from a
    /// graveyard" (CR 601.2a): where the source was cast from; a
    /// permanent remembers it from its spell.
    CastFrom(crate::state::Zone),
    /// "you've cast another spell named <this card> this game" (Approach
    /// of the Second Sun): the source's controller cast two or more
    /// spells with the source's name this game, the source among them
    /// (`GameState::cast_this_game`).
    CastSelfNamedThisGame,
    /// "it's night" (CR 731).
    Night,
    /// "you have more cards in hand than each opponent".
    MoreCardsInHand,
    /// "an opponent is poisoned" (1), "an opponent has three or more poison
    /// counters".
    OpponentPoison(u32),
    /// "you own a card in exile".
    OwnCardInExile,
    /// "as long as you own a card in exile that has an Adventure": one of
    /// your cards in exile matches, by its printed characteristics. A
    /// static ability with it bumps the characteristics cache as cards
    /// enter or leave exile (`DefFlags::EXILE_STATIC`).
    OwnInExile(ObjFilter),
    /// "there are three or more cards exiled with this creature" (CR
    /// 607.2a: what the source's abilities exiled, still in exile).
    ExiledWith(u32),
    /// "if three or more cards have been exiled with this artifact"
    /// (Colfenor's Urn): every card the source's abilities exiled this
    /// game, those that have left exile too (its ruling).
    EverExiledWith(u32),
    /// "there are four or more card types among cards exiled with this
    /// creature".
    TypesExiledWith(u32),
    /// "Cards with five or more different mana values are exiled with
    /// Azor's Gateway." (CR 202.3, 607.2a).
    ManaValuesExiledWith(u32),
    /// "all cards exiled with this Saga share a card type" (All Good
    /// Things...): one card type common to every card exiled with the
    /// source; true with one card, and with none (vacuously, per the
    /// card's ruling).
    ExiledWithShareType,
    /// Formidable: "creatures you control have total power 8 or greater".
    TotalPower(u32),
    /// Coven: "you control three or more creatures with different powers".
    DifferentPowers(u32),
    /// A part of the turn (CR 602.5b timing restrictions): "during your
    /// upkeep", "before attackers are declared".
    During(TurnTime),
    /// "you're the monarch" (CR 725).
    Monarch,
    /// "you have the initiative" (CR 726.1).
    Initiative,
    /// "you've completed a dungeon" (CR 309.7).
    CompletedDungeon,
    /// "you've completed Tomb of Annihilation" (Acererak the Archlich, CR
    /// 309.7): the dungeon at this index of `dungeons::DUNGEON_NAMES`.
    CompletedDungeonNamed(u8),
    /// "the Ring has tempted you four or more times this game" (Frodo,
    /// Sauron's Bane; CR 701.54c).
    RingTempted(u8),
    /// "you have the city's blessing" (CR 702.131c).
    CityBlessing,
    /// "you haven't begun an extra turn this game" (H.M.S. Bounty; CR
    /// 500.7, `PlayerState::began_extra_turn`).
    NoExtraTurnBegun,
    /// "during extra turns" (Medomai the Ageless; CR 500.7): this turn
    /// is an extra turn (`GameState::extra_turn_now`).
    ExtraTurn,
    /// "you have an enduring story" (CR 702.195b).
    EnduringStory,
    /// "unless you have an enduring story": the controller doesn't have
    /// one.
    NoEnduringStory,
    /// Max speed (CR 702.179e): "you have max speed", speed 4.
    MaxSpeed,
    /// "• Khans — ...": the source's controller chose this one of its
    /// named options as it entered (`ChoiceKind::Named`; the Sieges).
    Chose(u8),
    /// "If {B} was spent to cast this spell", "if at least three red mana
    /// was spent to cast it" (adamant), "if mana from a Treasure was spent
    /// to cast it": at least `at_least` of the mana paid to cast the
    /// source (CR 601.2h) was of that kind. A spell not cast (a copy, a
    /// permanent put onto the battlefield) had no mana spent on it. With
    /// `that`, the spell is the one that triggered the ability ("Whenever
    /// you cast a noncreature spell, if at least four mana was spent to
    /// cast it"; "If five or more mana was spent to cast that spell").
    ManaSpent {
        kind: SpentKind,
        at_least: u8,
        that: bool,
    },
    /// "If mana from a Treasure was spent to activate this ability"
    /// (Jetmir's Fixer), "if exactly three colors of mana were spent to
    /// activate this ability" (Paragon of Modernity, `exactly`): of the
    /// mana paid to activate the resolving ability (CR 602.2b, 601.2h),
    /// at least (or exactly) `n` was of that kind. An activation records
    /// what it spent only when its own effects ask
    /// (`GameState::spent_mana`, read through `ThisWayLog`).
    ActivationSpent {
        kind: SpentKind,
        n: u8,
        exactly: bool,
    },
    /// "if it wasn't cast or no mana was spent to cast it": no mana was
    /// paid to cast the source (CR 601.2h; cast without paying its mana
    /// cost, plotted, or not cast at all); in a trigger with a triggering
    /// object, that object. In a batched trigger ("if none of them were
    /// cast or no mana was spent to cast them", Satoru, the Infiltrator)
    /// it must hold for every object of the batch (`detect_triggers`
    /// drops the batch's trigger once one fails).
    NoManaSpent,
    /// "Whenever a player casts a spell, if no mana was spent to cast it"
    /// (Vexing Bauble), "if no colored mana was spent to cast it" (Void
    /// Mirror, `colored`): the triggering spell had no (colored) mana
    /// spent on it (CR 601.2h). `that` is wording only ("to cast that
    /// spell"). While a card with it is in the game, every cast records
    /// what was spent.
    ThatNoneSpent {
        colored: bool,
        that: bool,
    },
    /// "If X is 10 or more", "if X is 2 or less" (`at_least` false): X of
    /// the resolving spell or ability (CR 107.3), as its other X effects
    /// read it; elsewhere (a permanent's "enters tapped" replacement), X
    /// of the source as it was cast (CR 107.3m; 0 if it wasn't).
    XIs {
        n: u32,
        at_least: bool,
    },
    /// "If the gift wasn't promised" (CR 702.174; a promised gift is the
    /// kicker flag): the source wasn't kicked.
    NotKicked,
    /// Two kickers (CR 702.33f, `CardDef::kicker2`): "if it was kicked
    /// with its {R} kicker" (0 the first, 1 the second), "if it was kicked
    /// twice" (2, both).
    KickedWith(u8),
    /// "Whenever you cast a spell, if that spell was kicked" (CR
    /// 702.33d): the spell that triggered the ability was kicked.
    ThatKicked,
    /// "if that spell was cast using teamwork": the triggering spell
    /// (Virtual Assistant).
    ThatTeamwork,
    /// "If this spell's sneak cost was paid", "if its sneak cost was
    /// paid" (CR 702.190): the source was cast for its sneak cost (kept by
    /// the permanent). The number is wording only: the pronoun for a
    /// permanent (0 "its", 1 "his", 2 "her").
    SneakPaid(u8),
    /// "If her sneak cost was paid this turn" (Karai, Future of the
    /// Foot): the source was cast for its sneak cost and entered this
    /// turn (a permanent cast with sneak enters as it resolves, and one
    /// that left and returned is a new object, CR 400.7). The pronoun as
    /// for `SneakPaid`.
    SneakPaidThisTurn(u8),
    /// "If this spell's mayhem cost was paid": the source was cast from
    /// the graveyard for its mayhem cost.
    MayhemPaid,
    /// "if its prowl cost was paid", "if this spell's prowl cost was paid"
    /// (CR 702.76a).
    ProwlPaid,
    /// "if its surge cost was paid", "If this spell's madness cost was
    /// paid", "If the {1}{B} cost was paid", "If this spell was foretold"
    /// (CR 118.9, 702.35, 702.117, 702.137, 702.143, 702.173): the
    /// source was cast for that cost (kept by the permanent). `this` is
    /// wording only: "this creature's spectacle cost".
    AltPaid {
        kind: PaidCost,
        this: bool,
    },
    /// "If death gets more votes" (CR 701.38): the resolution's vote gave
    /// its `index`th choice more votes than any other; with `ties`, "or
    /// the vote is tied", at least as many. Judged only by an
    /// `Effect::IfCondition` after the vote; elsewhere false.
    MoreVotes {
        index: u8,
        ties: bool,
    },
    /// Prowl's condition (CR 702.76a): combat damage dealt to a player
    /// this turn by a source that, at the time, was under your control and
    /// "had any of this spell's creature types", those the source has now
    /// (Arcane Adaptation, Conspiracy).
    ProwlDamage,
    /// "If it was cast using web-slinging" (CR 702.188): the source was
    /// cast for its web-slinging cost (kept by the permanent). The number
    /// is wording only: 0 "it was", 1 "he was", 2 "she was", 3 "they
    /// were".
    WebSlung(u8),
    /// "As long as this permanent's impending cost was paid and it has a
    /// time counter on it" (CR 702.176a): impending's static ability and
    /// end step trigger.
    Impending,
    /// Both hold ("if there is an Elf card in your graveyard and this
    /// creature has a -1/-1 counter on it").
    And(Box<StaticCondition>, Box<StaticCondition>),
    /// "an opponent controls more lands than you".
    OpponentMoreLands,
    /// "an opponent controls more creatures than you", "an opponent has
    /// more life than you", "an opponent has more cards in hand than you".
    OpponentHasMore(MoreWhat),
    /// "if you control more creatures than that spell's controller"
    /// (Unified Will, `you_more`), "if that player or that planeswalker's
    /// controller has more life than you" (Pulse of the Forge): compared
    /// with "that player", in a resolving spell its targeted player or else
    /// the controller of its first object target (as it last existed).
    ThatCompared {
        what: MoreWhat,
        you_more: bool,
    },
    /// "If they control fewer lands than you" (Waking the Trolls, after
    /// "Choose target opponent."): "that player" controls fewer lands than
    /// the controller.
    ThatFewerLands,
    /// "If the player is your opponent" (Fevered Visions, in an "each
    /// player's end step" trigger): "that player" isn't the controller.
    ThatIsOpponent,
    /// "if you control each creature on the battlefield with the greatest
    /// power" (Might Makes Right): every creature whose power is the
    /// greatest is the controller's (a tie with another player's creature
    /// fails).
    EachGreatestPowerYours,
    /// "if that opponent controls no other creatures" (Skulking Killer):
    /// the controller of the resolving ability's first object target
    /// controls no creature but it.
    TargetControllerNoOtherCreatures,
    /// "Whenever a creature dies, if an Aura you controlled was attached to
    /// it" (Dawn Evangel): an Aura the controller controlled was attached
    /// to the triggering object as it left, judged from the Auras still
    /// on the battlefield or as they last existed.
    TriggerHadYourAura,
    /// "if that player has two or fewer cards in hand" (Lavaborn Muse, at
    /// the beginning of each opponent's upkeep), "if defending player has
    /// two or fewer cards in hand" (Reaper of Night): another player's
    /// hand size, at most `n` (`at_most`) or at least `n`. Which player is
    /// `who`; see `HandPlayer`.
    PlayerHand {
        who: HandPlayer,
        n: u32,
        at_most: bool,
    },
    /// "if that player has more cards in hand than you" (Pulse of the
    /// Dross).
    PlayerMoreHand(HandPlayer),
    /// "if your library has no cards in it" (Stillness in Motion).
    LibraryEmpty,
    /// "it isn't your main phase" (CR 505.1).
    NotYourMainPhase,
    /// "this spell was cast from anywhere other than your hand": the
    /// source was cast (CR 601.2a), from another zone than this one.
    NotCastFrom(crate::state::Zone),
    /// "if you cast it" (CR 601.2a): the source was cast, from any zone;
    /// a permanent remembers it from its spell. In a triggered ability
    /// with a triggering object, "it" is that object ("Whenever a creature
    /// you control enters, if you cast it", `GameState::condition_for`);
    /// so for `CastFrom`.
    WasCast,
    /// "if it was cast" (Mirror of Life Trapping): `WasCast`, whoever cast
    /// the triggering object.
    ItWasCast,
    /// "If this spell is the first spell you've cast this game" (First
    /// Contact): the source is the first spell its controller cast this
    /// game (`PlayerState::first_spell`; a copy wasn't cast).
    FirstSpellThisGame,
    /// "if that creature entered from a graveyard or you cast it from a
    /// graveyard" (0), "if they entered or were cast from a graveyard"
    /// (1), "if one or more of them entered from exile or was cast from
    /// exile" (2): the triggering object (else the source) was put onto
    /// the battlefield from `zone` or cast from it (CR 400.7: remembered
    /// by the permanent, `CastInfo::entered_from`). The number is wording
    /// only; in a batched trigger each object is judged as it enters, so
    /// one that qualifies is enough. Wording 3, "if it entered from your
    /// graveyard or you cast it from your graveyard" (Prized Amalgam),
    /// also asks that the object's owner be you: a card in a graveyard is
    /// in its owner's (CR 404.2). Wording 4, "if it entered from your
    /// library or was cast from your library" (Fblthp, the Lost), the
    /// same with a library.
    CameFrom {
        zone: crate::state::Zone,
        wording: u8,
    },
    /// "creatures you control have total toughness 10 or greater".
    TotalToughness(u32),
    /// "you gained life this turn", "an opponent lost life this turn",
    /// "you've gained 3 or more life this turn": the turn's count of a kind
    /// of event compared with `n` (CR 611.3a; `GameState::turn_count`).
    Happened {
        count: TurnCount,
        cmp: Cmp,
        n: u32,
    },
    /// "As long as the top card of your library is a Goblin card", "is
    /// black": the top card of the controller's library matches, by its
    /// printed characteristics. A static ability with it bumps the
    /// characteristics cache as that card changes (`DefFlags::TOP_STATIC`).
    TopCard(ObjFilter),
    /// "as long as you have six or more unspent mana" (Ozai, the Phoenix
    /// King; CR 106.4): the mana in the controller's pool, restricted
    /// mana included. A static ability with it keys the characteristics
    /// cache on the mana pools too (`DefFlags::TOP_STATIC`,
    /// `GameState::top_key`).
    UnspentMana(u32),
    /// What the source did or had done to it (`SourceHistory`).
    SourceHistory(SourceHistory),
    /// "only if this card is exiled" (Q, Stacking the Deck's granted
    /// ability): the source is a card in exile.
    SourceExiled,
    /// "as long as this card is in your graveyard" (Wonder, Valor; CR
    /// 113.6b): the source is a card in a graveyard. A static ability
    /// with it works there (`CardDef::graveyard_statics`).
    SourceInGraveyard,
    /// "if this creature is on the battlefield" (Myr Servitor's
    /// intervening "if", CR 603.4): the source is a permanent.
    ThisOnBattlefield,
    /// "if this card is suspended" (CR 702.62b; Greater Gargadon's
    /// "Activate only if this card is suspended."): the source is a card in
    /// exile with suspend (its own or gained) and a time counter on it.
    SourceSuspended,
    /// "it's your first, second, or third turn of the game": it's your
    /// turn, and one of your first `n` (`PlayerState::turns_begun`).
    EarlyTurn(u32),
    /// "an opponent was dealt noncombat damage last turn"
    /// (`GameState::noncombat_last_turn`).
    OpponentNoncombatLastTurn,
    /// "if you lost life last turn" (`TurnWho::You`), "if an opponent lost
    /// life last turn" (`TurnWho::Opponent`): during the previous turn
    /// (`GameState::lost_life_last_turn`).
    LostLifeLastTurn(TurnWho),
    /// "if you had no cards in hand at the beginning of this turn"
    /// (`empty`), "if you had a card in hand" (Mindstorm Crown): the
    /// controller's hand as the turn began
    /// (`GameState::hand_empty_at_turn_start`).
    HandAtTurnStart {
        empty: bool,
    },
    /// "if you haven't been dealt combat damage since your last turn"
    /// (Marchesa, Resolute Monarch): not since the controller's last turn
    /// ended (`GameState::combat_damaged_since_turn`).
    NoCombatDamageSinceLastTurn,
    /// "if you had another creature enter the battlefield under your
    /// control last turn" (Ephara, God of the Polis): one did during the
    /// previous turn (`GameState::creature_entered_last_turn`), other than
    /// the source itself.
    CreatureEnteredLastTurn,
    /// A count is at least `n`: "there are five colors among permanents
    /// you control", "four or more permanent types among cards in your
    /// graveyard", "the number of other Caves you control plus the number
    /// of Cave cards in your graveyard is three or greater". Only counts a
    /// static ability can read (`CountExpr::in_static`).
    CountAtLeast(Box<CountExpr>, u32),
    /// "If X is greater than or equal to the number of cards in your
    /// library" (Thassa's Oracle): the count against the controller's
    /// library size, as it is judged.
    CountAtLeastLibrary(Box<CountExpr>),
}

impl StaticCondition {
    /// The conditions and the count this condition is made from: every
    /// variant that holds a condition or a count is here, and only here
    /// (`any` and the classifiers below go through it). A new variant
    /// that holds one must be added, or a static ability reading through
    /// it is not refreshed.
    #[must_use]
    pub fn held(&self) -> ([Option<&StaticCondition>; 2], Option<&CountExpr>) {
        match self {
            StaticCondition::And(a, b) | StaticCondition::Or(a, b) => ([Some(a), Some(b)], None),
            StaticCondition::Not(a)
            | StaticCondition::AsCast(a)
            | StaticCondition::ThatPlayer(a) => ([Some(a), None], None),
            StaticCondition::CountAtLeast(c, _) | StaticCondition::CountAtLeastLibrary(c) => {
                ([None, None], Some(c))
            }
            _ => ([None, None], None),
        }
    }

    /// Whether this is about permanents "of the chosen color" (or type, or
    /// name): undefined for a source nothing was chosen for (Lurebound
    /// Scarecrow's ruling).
    #[must_use]
    pub fn asks_chosen(&self) -> bool {
        self.any(
            &|c| {
                matches!(c, StaticCondition::YouControlNone(f)
                    | StaticCondition::YouControl { filter: f, .. } if f.chosen)
            },
            &|_| false,
        )
    }

    /// Whether `cond` holds of this condition or of one inside it ("and",
    /// "or", "not", ...), or `count` of a count one of them compares
    /// (searched through `CountExpr::any`).
    pub fn any(
        &self,
        cond: &dyn Fn(&StaticCondition) -> bool,
        count: &dyn Fn(&CountExpr) -> bool,
    ) -> bool {
        if cond(self) {
            return true;
        }
        let (conds, c) = self.held();
        c.is_some_and(|c| c.any(count)) || conds.into_iter().flatten().any(|s| s.any(cond, count))
    }

    /// Whether the condition asks that the source be in a graveyard,
    /// alone or inside another condition (`SourceInGraveyard`).
    #[must_use]
    pub fn asks_graveyard(&self) -> bool {
        self.any(
            &|s| matches!(s, StaticCondition::SourceInGraveyard),
            &|_| false,
        )
    }

    /// Whether the condition may count the cards in a graveyard, alone or
    /// inside another condition: any condition with a count is taken to.
    #[must_use]
    pub fn counts_graveyard(&self) -> bool {
        self.any(
            &|s| {
                matches!(
                    s,
                    StaticCondition::CardsInGraveyard(_)
                        | StaticCondition::CardTypesInGraveyard(_)
                        | StaticCondition::AnyGraveyardAtLeast(_)
                        | StaticCondition::GraveyardCards { .. }
                        | StaticCondition::ManaValuesInGraveyard(_)
                )
            },
            &|_| true,
        )
    }

    /// Whether the condition reads a life total or poison count, alone or
    /// inside "and", "or" or "not" ("as long as you have 30 or more life
    /// and an opponent has 10 or less life", Blood Baron of Vizkopa): a
    /// life change must then invalidate the characteristics cache
    /// (`DefFlags::LIFE_CDA`).
    #[must_use]
    pub fn reads_life(&self) -> bool {
        self.any(
            &|s| {
                matches!(
                    s,
                    StaticCondition::OpponentLifeAtMost(_)
                        | StaticCondition::YourLife { .. }
                        | StaticCondition::YourLifeExactly(_)
                        | StaticCondition::LifeVsStarting { .. }
                        | StaticCondition::LifeAtMostHalfStarting
                        | StaticCondition::MoreLifeThanOpponent
                        | StaticCondition::AnyPlayerLifeAtMost(_)
                        | StaticCondition::EachPlayerLifeAtMost(_)
                        | StaticCondition::OpponentPoison(_)
                )
            },
            &CountExpr::is_life,
        )
    }

    /// Whether the condition reads cards in exile, alone or inside "and",
    /// "or" or "not": a card entering or leaving exile must then
    /// invalidate the characteristics cache (`DefFlags::EXILE_STATIC`).
    #[must_use]
    pub fn reads_exile(&self) -> bool {
        self.any(
            &|s| {
                matches!(
                    s,
                    StaticCondition::OwnCardInExile
                        | StaticCondition::OpponentOwnsCardInExile
                        | StaticCondition::OwnInExile(_)
                        | StaticCondition::ExiledWith(_)
                        | StaticCondition::EverExiledWith(_)
                        | StaticCondition::TypesExiledWith(_)
                        | StaticCondition::ManaValuesExiledWith(_)
                        | StaticCondition::ExiledWithShareType
                )
            },
            &CountExpr::is_exile,
        )
    }

    /// Whether the condition reads the number of cards in a library ("as
    /// long as a library has twenty or fewer cards in it", Isleback
    /// Spawn), alone or inside "and", "or" or "not": a card entering or
    /// leaving a library must then invalidate the characteristics cache
    /// (`DefFlags::LIBRARY_STATIC`). No count reads a library.
    #[must_use]
    pub fn reads_library(&self) -> bool {
        self.any(
            &|s| {
                matches!(
                    s,
                    StaticCondition::LibraryAtMost(_)
                        | StaticCondition::YourLibraryAtLeast(_)
                        | StaticCondition::LibraryEmpty
                        | StaticCondition::CountAtLeastLibrary(_)
                )
            },
            &|_| false,
        )
    }

    /// "One or more events of this kind this turn".
    #[must_use]
    pub const fn happened(kind: TurnEvent, who: TurnWho) -> Self {
        StaticCondition::Happened {
            count: TurnCount::of(kind, who),
            cmp: Cmp::AtLeast,
            n: 1,
        }
    }

    /// Whether a static ability with this condition must be refreshed as
    /// the turn log counts an event (`CardDef::history_static`).
    #[must_use]
    pub fn refreshes_with_turn_log(&self) -> bool {
        self.any(
            &|s| matches!(s, StaticCondition::Happened { count, .. } if count.kind.refreshes()),
            &CountExpr::is_history,
        )
    }
}

/// The cost a `StaticCondition::AltPaid` asks about. The first five are
/// the card's alternative cost (`CardDef::alt_cost`, CR 118.9), named
/// as its keyword or its mana; the others their own ways of casting.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum PaidCost {
    Surge,
    Spectacle,
    Freerunning,
    /// "If the {1}{B} cost was paid" (the Masteries).
    Mana,
    /// "If the alternative cost was paid".
    Alternative,
    Madness,
    /// "If this spell was foretold" (cast for its foretell cost).
    Foretold,
    /// "if it escaped" (CR 702.138c).
    Escaped,
}

/// What a "mana spent to cast" condition or count looks at (CR 601.2h).
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum SpentKind {
    /// Mana of this color.
    Color(Color),
    /// Mana a Treasure made (CR 111.10a): its mana ability was activated
    /// while the spell was being paid for.
    Treasure,
    /// Any mana.
    Total,
    /// Mana a snow permanent made ("If {S} was spent to cast this
    /// spell", CR 107.4h): its mana ability was activated while the spell
    /// was being paid for.
    Snow,
    /// Colors of mana: "unless two or more colors of mana were spent to
    /// cast it" (Steel Exemplar), the count of `SpentMana::colors`.
    Colors,
    /// Colorless mana ("if {C} was spent to cast it", CR 106.1b).
    Colorless,
    /// Mana of any one color: the most of one color spent ("if at least
    /// three mana of the same color was spent", adamant on an artifact).
    SameColor,
    /// Mana creatures made ("if three or more mana from creatures was
    /// spent to cast it", Inga and Esika): their mana abilities were
    /// activated while the spell was being paid for.
    Creature,
    /// Mana a snow permanent made of one of the spell's own colors ("if
    /// {S} of any of that spell's colors was spent to cast it", Boreal
    /// Outrider; with `that` only).
    SnowOfItsColors,
}

/// The player whose hand a `StaticCondition::PlayerHand` reads.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum HandPlayer {
    /// "that player": the player the ability triggered for ("At the
    /// beginning of each opponent's upkeep"), else the resolving spell's
    /// first targeted player ("Target player reveals ... Then if that
    /// player has more cards in hand than you").
    That,
    /// "defending player" (CR 506.2): the player the source is attacking,
    /// or the controller of the planeswalker (the protector of the battle)
    /// it is attacking.
    Defending,
    /// "an opponent has no cards in hand" (Rekindled Flame): any one
    /// opponent.
    Opponent,
    /// "a player has no cards in hand" (Lupine Prototype): any one player.
    Anyone,
}

/// What `StaticCondition::OpponentHasMore` compares.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum MoreWhat {
    Creatures,
    Life,
    CardsInHand,
}

/// A part of the turn an activation restriction names (CR 602.5b).
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum TurnTime {
    /// "during your upkeep".
    YourUpkeep,
    /// "during an opponent's upkeep".
    OpponentUpkeep,
    /// "during any upkeep step" (Armageddon Clock, Infinite Hourglass).
    AnyUpkeep,
    /// "during combat" (CR 506.1: the combat phase's steps).
    Combat,
    /// "before attackers are declared": before the declare attackers step
    /// (of the turn's first combat).
    BeforeAttackers,
    /// "during your turn, before attackers are declared".
    YourTurnBeforeAttackers,
    /// "during the declare blockers step".
    DeclareBlockers,
    /// "during the end of combat step".
    EndOfCombat,
    /// "during your main phase" (CR 505.1).
    YourMain,
    /// "during your end step" (CR 513.1).
    YourEnd,
    /// "during the declare attackers step".
    DeclareAttackers,
    /// "during combat before blockers are declared".
    BeforeBlockers,
    /// "during combat after blockers are declared".
    AfterBlockers,
    /// "during the declare attackers step and only if you've been attacked
    /// this step": a creature attacks you (judged by the game state).
    AttackedThisStep,
    /// "during an opponent's turn after their upkeep step" (Reset).
    OpponentAfterUpkeep,
    /// "during each opponent's end step" (Final-Word Phantom).
    OpponentEnd,
    /// "before the combat damage step" (Berserk, Blood Frenzy): of the
    /// turn's first combat, first-strike damage step included (CR 510.4).
    BeforeCombatDamage,
    /// "after combat" (Jabari's Influence, Glyph of Reincarnation).
    AfterCombat,
    /// "during an opponent's turn, before attackers are declared" (Siren's
    /// Call).
    OpponentBeforeAttackers,
    /// "during an opponent's turn and only before combat" (Maddening Imp).
    OpponentBeforeCombat,
}

impl TurnTime {
    /// Whether it is that part of the turn, for `you`.
    pub fn now(
        self,
        step: crate::turn::Step,
        active: crate::ids::PlayerId,
        you: crate::ids::PlayerId,
    ) -> bool {
        use crate::turn::Step;
        let before = matches!(
            step,
            Step::Untap | Step::Upkeep | Step::Draw | Step::PrecombatMain | Step::BeginningOfCombat
        );
        match self {
            TurnTime::YourUpkeep => step == Step::Upkeep && active == you,
            TurnTime::AnyUpkeep => step == Step::Upkeep,
            TurnTime::YourMain => step.is_main() && active == you,
            TurnTime::YourEnd => step == Step::End && active == you,
            TurnTime::OpponentAfterUpkeep => {
                active != you && !matches!(step, Step::Untap | Step::Upkeep)
            }
            TurnTime::OpponentEnd => step == Step::End && active != you,
            TurnTime::OpponentUpkeep => step == Step::Upkeep && active != you,
            TurnTime::Combat => matches!(
                step,
                Step::BeginningOfCombat
                    | Step::DeclareAttackers
                    | Step::DeclareBlockers
                    | Step::FirstStrikeDamage
                    | Step::CombatDamage
                    | Step::EndOfCombat
            ),
            TurnTime::BeforeAttackers => before,
            TurnTime::BeforeCombatDamage => {
                before || matches!(step, Step::DeclareAttackers | Step::DeclareBlockers)
            }
            TurnTime::AfterCombat => {
                matches!(step, Step::PostcombatMain | Step::End | Step::Cleanup)
            }
            TurnTime::OpponentBeforeAttackers => before && active != you,
            TurnTime::OpponentBeforeCombat => {
                before && step != Step::BeginningOfCombat && active != you
            }
            TurnTime::YourTurnBeforeAttackers => before && active == you,
            TurnTime::DeclareBlockers => step == Step::DeclareBlockers,
            TurnTime::EndOfCombat => step == Step::EndOfCombat,
            TurnTime::DeclareAttackers | TurnTime::AttackedThisStep => {
                step == Step::DeclareAttackers
            }
            TurnTime::BeforeBlockers => {
                matches!(step, Step::BeginningOfCombat | Step::DeclareAttackers)
            }
            TurnTime::AfterBlockers => matches!(
                step,
                Step::DeclareBlockers
                    | Step::FirstStrikeDamage
                    | Step::CombatDamage
                    | Step::EndOfCombat
            ),
        }
    }
}

/// What an `Effect::Instead` checks as it resolves.
#[derive(Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum EffectCond {
    /// "If this spell was kicked" (CR 702.33c).
    Kicked,
    /// The pool's `n`th static condition, judged for the controller.
    Static(u16),
    /// "If it's a Human": the `n`th target, or as it last existed if it
    /// has left (CR 608.2h).
    Target { n: u8, filter: Box<ObjFilter> },
    /// "If the sacrificed creature was legendary": what the spell or
    /// ability did, or paid, this way.
    ThisWay(ThisWayCond),
    /// "If you do": the optional action before happened (the
    /// resolution's `did`, CR 608.2c); only in `Effect::IfAny`.
    Did,
    /// "If you win, ... instead" right after a clash (Whirlpool Whelm, CR
    /// 701.23): the resolution's `did`, which `Effect::Clash` sets.
    WonClash,
    /// "If damage from a red source is prevented this way" (Honorable
    /// Passage; CR 615.5): in what a damage prevention does as it applies,
    /// the damage's source (`EffectCtx::trigger_other`) matches, as it is
    /// or last existed.
    DamageSource(Box<ObjFilter>),
}

/// "If a creature card was exiled this way", "If you discarded a card this
/// way", "If the discarded card wasn't a land card": some object the
/// resolution moved `verb`'s way matches `filter` (judged as it last
/// existed, CR 608.2h), or with `negated` some such object doesn't; with
/// `by_you`, only cards the controller owned.
#[derive(Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)] // independent parts of the check
pub struct ThisWayCond {
    pub verb: ThisWay,
    pub filter: Option<Box<ObjFilter>>,
    pub negated: bool,
    pub by_you: bool,
    /// "If you exiled four or more cards this way" (Portent of Calamity):
    /// at least this many objects so (0 or 1: any).
    #[serde(default)]
    pub at_least: u8,
    /// "If two cards that share a card type were milled this way" (The
    /// Tale of Tamiyo): two of the objects moved so share a card type
    /// (CR 205.2a), judged as they are where they went.
    #[serde(default)]
    pub shared_type: bool,
    /// "If two nonland cards that share a color were milled this way"
    /// (Sphinx's Tutelage): two of the objects moved so, each matching
    /// `filter`, share a color, judged as they are where they went.
    #[serde(default)]
    pub shared_color: bool,
    /// "If two or more of those cards have the same name" (Scalpelexis):
    /// two of the objects moved so have the same name (CR 201.2), judged
    /// as they are where they went.
    #[serde(default)]
    pub shared_name: bool,
    /// "If the last card exiled isn't a land card" (Rally the Horde): only
    /// the last object moved so is judged.
    #[serde(default)]
    pub last: bool,
    /// "Return target creature card from your graveyard to the
    /// battlefield. If it's an Elf, ..." (Return Upon the Tide): judged as
    /// the permanent it became, not as the card it was ("if that card is an
    /// enchantment card", Summoner's Grimoire).
    #[serde(default)]
    pub as_put: bool,
}

/// An intervening "if" clause (CR 603.4), checked when the ability would
/// trigger and again on resolution.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum Condition {
    /// A triggered ability whose effects are one check printed right after
    /// the trigger (CR 603.4), judged with the ability's context as it would
    /// trigger (`leading_if_holds`); on resolution the effect judges it
    /// again. A delayed or reflexive ability's `IfCondition` ("At the
    /// beginning of the next end step, if any of those cards remain exiled,
    /// ...", Glimpse the Impossible; "When you do, if it has four or more
    /// quest counters on it, ...", Earthbender Ascension, CR 603.12), or any
    /// ability's `IfTarget` about the triggering object ("if it was a
    /// Human, ...", Avacyn's Collar), or Grinning Totem's procedure ("if
    /// you haven't played it").
    LeadingIf,
    /// A triggered ability that works from the graveyard
    /// (`TriggeredAbility::from_graveyard`) and on the battlefield both:
    /// "At the beginning of your upkeep, if Firemane Angel is in your
    /// graveyard or on the battlefield, ..." (`None`: wording, it holds
    /// wherever the ability can trigger), "This ability triggers only if
    /// Quakebringer is on the battlefield or if Quakebringer is in your
    /// graveyard and you control a Giant." (`Some`: a pooled condition
    /// judged as it triggers only, and only from the graveyard).
    AlsoOnBattlefield(Option<u16>),
    SourceUntapped,
    /// "if this creature is tapped" (survival).
    SourceTapped,
    /// "if no creatures are on the battlefield" (Pestilence).
    NoCreatures,
    /// "if it was kicked" (CR 702.33c): the source was cast with its kicker
    /// paid.
    Kicked,
    /// "if it had no -1/-1 counters on it" (persist), judged from the
    /// source as it last existed on the battlefield.
    HadNoCounters(CounterKind),
    /// "if it had a +1/+1 counter on it" (Promising Duskmage), judged the
    /// same way.
    HadCounters(CounterKind),
    /// "if it had counters on it" of the triggering object, any kind, as
    /// it last existed (Buzzard-Wasp Colony's "Whenever another creature
    /// you control dies, if it had counters on it, ...").
    TriggerHadCounters,
    /// "if no spells were cast last turn" (werewolves).
    NoSpellsLastTurn,
    /// "if a player cast two or more spells last turn".
    TwoSpellsLastTurn,
    /// Echo (CR 702.30a): the source came under its controller's control
    /// since their last upkeep.
    EchoDue,
    /// "if it isn't renowned" (renown, CR 702.112a).
    NotRenowned,
    /// "if you chose a creature other than Aragorn as your Ring-bearer"
    /// after "Whenever the Ring tempts you" (CR 701.54a): the triggering
    /// object (the chosen Ring-bearer) is there and isn't the source.
    ChoseOtherRingBearer,
    /// "if it was blocking" (`true`), "if it wasn't blocking" (`false`) in
    /// a leaves-the-battlefield trigger: the source as it last existed on
    /// the battlefield (CR 603.10a).
    WasBlocking(bool),
    /// "if this creature isn't prepared" (CR 722.3a).
    NotPrepared,
    /// The source's owner controls the ability: with a dies trigger, "When
    /// this creature is put into your graveyard from the battlefield"
    /// (Enigma Sphinx; a card goes to its owner's graveyard, CR 400.3).
    YouOwnThis,
    /// "if it's the first time that creature has become tapped this turn"
    /// (Captain America, Living Legend), "if it's the first time counters
    /// have been put on that creature this turn" (Stalwart Successor): the
    /// triggering event is the first of its kind this turn for the
    /// triggering object (`GameState::object_events`, kept while a
    /// permanent with `DefFlags::has_object_firsts` is on the
    /// battlefield). A fact about the event, so it still holds as the
    /// ability resolves. `your_turn`: the trigger condition "during your
    /// turn" before it too (CR 603.2).
    FirstTime {
        what: ObjEvent,
        your_turn: bool,
    },
    /// An ∞ ability ("∞ — At the beginning of your end step, ..."): it
    /// triggers only while the source is harnessed (`OBJ_HARNESSED`).
    /// Printed as the label, not as an "if".
    Harnessed,
    /// Evolve (CR 702.100a): the triggering creature's power is greater
    /// than the source's, or its toughness is greater than the source's.
    Evolves,
    /// Increment (CR 702.191a): the source is a creature and the amount of
    /// mana spent to cast the triggering spell is greater than its power or
    /// its toughness.
    Increments,
    /// "if the amount of mana spent to cast that spell is greater than
    /// Liberator's power" (Liberator, Urza's Battlethopter): increment's
    /// comparison with power alone.
    SpentOverPower,
    /// The pool's `n`th static condition ("if you control an artifact",
    /// "if you have 5 or less life").
    Static(u16),
    /// "if it was evoked" (CR 702.74a).
    Evoked,
    /// The pool's `n`th static condition as a trigger condition, not an
    /// intervening "if": "Whenever this creature attacks while you control
    /// two or more artifacts" is judged only as the event happens, so the
    /// ability resolves even if the condition no longer holds (CR 603.2,
    /// unlike CR 603.4).
    While(u16),
    /// `While` on the second of two trigger events joined by "and" ("When
    /// this creature enters and whenever it attacks while saddled"): the
    /// first event triggers it regardless (CR 603.2).
    WhileSecond(u16),
    /// Training (CR 702.149a): "Whenever this creature and at least one
    /// other creature with power greater than this creature's power
    /// attack": judged only as attackers are declared (another attacking
    /// creature its controller controls has greater power).
    Trains,
    /// Dethrone (CR 702.105a): "Whenever this creature attacks the player
    /// with the most life or tied for most life": judged only as it
    /// attacks; attacking a planeswalker or battle doesn't count.
    Dethrones,
    /// Blitz (CR 702.152a): "When this creature dies, draw a card." is
    /// the source's only while its blitz cost was paid (as it last
    /// existed).
    Blitzed,
    /// Tribute (CR 702.104b): "if tribute wasn't paid", judged as the
    /// ability resolves (the permanent as it is, or last existed).
    TributeNotPaid,
    /// Melee (CR 702.121a) in a two-player game: an opponent was attacked
    /// with a creature this combat (a planeswalker doesn't count), so the
    /// bonus "for each opponent you attacked" is one. Judged only as the
    /// ability triggers: attackers are declared once each combat.
    AttackedOpponent,
    /// Meld's intervening "if" (CR 603.4, 701.42a): "if you both own and
    /// control this creature and a creature named <its pair>", the pair
    /// named by the ability's `Effect::Meld`. Set by the compiler on a
    /// triggered ability that melds; the effect prints the words.
    MeldPair,
    /// `Static` and `MeldPair` both: "if there are four or more land cards
    /// in your graveyard and you both own and control Titania, Voice of
    /// Gaea and a land named Argoth, Sanctum of Nature" (CR 603.4).
    StaticAndMeldPair(u16),
}
