//! Procedures: instructions one or two cards print, that run as a whole
//! (`Effect::Procedure`).
//!
//! Each is one line of the table below: the words the card language has for
//! it, and its Oracle text. `{who}` in the text is the effect's subject or
//! object (`target opponent`); a procedure without it acts for its
//! controller. What each does is in
//! `engine/casting/resolution/effects/procedures.rs`.

use super::one_off::{land_in, with_land_in};
use crate::mana::Color;
use serde::{Deserialize, Serialize};

macro_rules! procedures {
    ($($(#[$doc:meta])* $name:ident: $words:literal => $text:literal;)*) => {
        /// An instruction that runs as a whole (`Effect::Procedure`).
        #[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
        pub enum Procedure {
            $($(#[$doc])* $name,)*
        }

        impl Procedure {
            pub const ALL: &'static [Procedure] = &[$(Procedure::$name),*];

            /// The card language's words, after `procedure`.
            pub const fn words(self) -> &'static str {
                match self {
                    $(Procedure::$name => $words,)*
                }
            }

            /// The Oracle text, without its final period.
            pub const fn text(self) -> &'static str {
                match self {
                    $(Procedure::$name => $text,)*
                }
            }
        }
    };
}

procedures! {
    /// Lightning Storm: counters on a spell, which nothing that asks about
    /// counters put on permanents sees.
    ChargeSpell: "charge this spell" => "put two charge counters on {this}. You may choose a new target for it";
    /// Olag, Ludevic's Hubris, as it transforms, after it has become a
    /// copy.
    CountersPerExiledCreature: "counters per exiled creature card" => "put a number of +1/+1 counters on {this} equal to the number of creature cards exiled with it";
    /// Curse of Leeches, as it transforms: no target (its ruling).
    AttachToAPlayer: "attach this to a player" => "attach it to a player";
    /// Domri, Chaos Bringer: in a spent-on rider, applied as the spell
    /// becomes cast (`GameState::fire_mana_riders`), not a trigger.
    SpellGainsRiot: "that spell gains riot" => "it gains riot";
    /// Ratonhnhaké꞉ton: the token the trigger before created.
    ReturnOntoToken: "returns then attaches to that token" => "return {who} to the battlefield, then attach it to that token";
    /// Ascent of the Worthy: chosen as the ability resolves.
    ChosenTakesDamage: "chosen creature takes all damage until your next turn" => "choose a creature you control. Until your next turn, all damage that would be dealt to creatures you control is dealt to that creature instead";
    /// Spellweaver Volute: the exile and the new host wait until the copy
    /// has been cast (`ExileCasts::then_move_aura`).
    CopyEnchantedCard: "copy the enchanted card" => "copy the enchanted instant card. You may cast the copy without paying its mana cost. If you do, exile the enchanted card and attach this Aura to another instant card in a graveyard";
    /// The second part of training, for "whenever this creature trains";
    /// prints nothing of its own.
    NoteTrained: "note trained" => "";
    /// Marks a backup ability (CR 702.165a) as one, for "the target of a
    /// backup ability"; does and prints nothing.
    BackupMark: "note backup" => "";
    /// Savior of Ollenbock: whatever this permanent exiled, as many as it
    /// has trained for.
    ExiledOntoBattlefield: "put the exiled cards onto battlefield" => "put the exiled cards onto the battlefield under their owners' control";
    /// Sokrates, Athenian Teacher: the replaced damage's, prevented or not
    /// (its ruling).
    BothDrawHalf: "controller and that player draw half" => "this creature's controller and that player each draw half that many cards, rounded down";
    /// Volcano Hellion.
    ChosenDamageToBoth: "takes chosen damage with you" => "it deals an amount of damage of your choice to you and {who}. The damage can't be prevented";
    /// Path of Mettle.
    DamageNotKeen: "damage each without the four" => "it deals 1 damage to each creature that doesn't have first strike, double strike, vigilance, or haste";
    /// Metzali, Tower of Triumph.
    DestroyRandomAttacker: "destroy random attacker of this turn" => "choose a creature at random that attacked this turn. Destroy that creature";
    /// Nicol Bolas, Dragon-God.
    OpponentsExileOne: "opponents exile from hand or permanent" => "each opponent exiles a card from their hand or a permanent they control";
    /// Quicksilver Elemental.
    GainsActivatedOf: "lends its activated abilities" => "this creature gains all activated abilities of {who} until end of turn";
    /// Kianne, Dean of Substance.
    StudyTop: "study top card" => "exile the top card of your library. If it's a land card, put it into your hand. Otherwise, put a study counter on it";
    /// Kianne, Dean of Substance: about the token just created.
    CountersPerStudied: "counters per studied mana value" => "put a +1/+1 counter on it for each different mana value among nonland cards you own in exile with study counters on them";
    /// Imbraham, Dean of Theory.
    StudyTopX: "study top X then take one" => "exile the top X cards of your library and put a study counter on each of them. Then you may put a card you own in exile with a study counter on it into your hand";
    /// Aura swap (CR 702.65a): printed as the keyword.
    AuraSwap: "exchange this with an Aura in hand" => "you may exchange this Aura with an Aura card in your hand";
    /// Zareth San, the Trickster: from the hand, the player it attacks
    /// chosen as it enters.
    EnterAttackingAnyone: "put this from hand attacking" => "put this card from your hand onto the battlefield tapped and attacking";
    /// Kotose, the Silent Spider: about the card just exiled.
    NamesakesPlayOne: "exile namesakes play one" => "search that player's graveyard, hand, and library for any number of cards with the same name as that card and exile them. Then that player shuffles. For as long as you control {this}, you may play one of the exiled cards, and you may spend mana as though it were mana of any color to cast it";
    /// Ajani's Chosen: about the enchantment that entered and the token.
    AttachItToToken: "attach that Aura to the token" => "if that enchantment is an Aura, you may attach it to the token";
    /// Biomancer's Familiar.
    AdaptsAnew: "adapts anew next time" => "the next time {who} adapts this turn, it adapts as though it had no +1/+1 counters on it";
    /// Eye of the Storm: the triggering player's.
    StormCopies: "exile it then that player copies all exiled" => "exile it. Then that player copies each instant or sorcery card exiled with this enchantment. For each copy, the player may cast the copy without paying its mana cost";
    /// Spellweaver Helix.
    CopyTheOther: "may copy the other cast free" => "you may copy the other. If you do, you may cast the copy without paying its mana cost";
    /// Wizard's Spellbook: the card the ability exiled.
    CopyCastForOne: "copy that card cast for one" => "copy that card. You may cast the copy by paying {1} rather than paying its mana cost";
    /// Wizard's Spellbook.
    CopyAllExiled: "copy all exiled with this cast free" => "copy each card exiled with this artifact. You may cast any number of the copies without paying their mana costs";
    /// Arna Kennerüd, Skycaptain: about the attacking creature.
    DoubleAndCopyAttached: "double counters then copy attached" => "double the number of each kind of counter on it. Then for each nontoken permanent attached to it, create a token that's a copy of that permanent attached to that creature";
    /// Uba Mask, instead of a draw: the player whose draw it was.
    ExileTheDraw: "that player exiles the draw" => "that player exiles that card face up";
    /// Shared Fate, the same.
    ExileOpponentsTop: "that player exiles an opponent's top" => "that player exiles the top card of one of their opponents' libraries face down";
    /// Soulfire Grand Master.
    NextSpellReturns: "next spell from hand returns" => "the next time you cast an instant or sorcery spell from your hand this turn, put that card into your hand instead of into your graveyard as it resolves";
    /// Crafty Cutpurse.
    TakeTheirTokens: "take tokens this turn" => "each token that would be created under an opponent's control this turn is created under your control instead";
    /// The first part of learning, with Retriever Phoenix in the graveyard;
    /// prints nothing of its own.
    LearnReturn: "learn return" => "";
    /// Balduvian Fallen.
    BoostPerBlackRed: "boost per black or red spent" => "it gets +1/+0 until end of turn for each {B} or {R} spent this way";
    /// Erdwal Illuminator.
    InvestigateAgain: "investigate again" => "investigate an additional time";
    /// Orvar, the All-Form: chosen as it resolves, among those the spell
    /// still targets.
    CopyOneTargeted: "copy one of those targets" => "create a token that's a copy of one of those permanents";
    /// Shay Cormac.
    OpponentsLoseShields: "opponents lose shields" => "permanents your opponents control lose hexproof, indestructible, protection, shroud, and ward until end of turn";
    /// Ochre Jelly, a delayed trigger's (`tail`).
    HalfCounteredCopy: "half countered copy" => "create a token that's a copy of it";
    /// Helm of Kaldra: every Equipment of those names (CR 201.4).
    CreateKaldra: "create kaldra" => "if you control Equipment named Helm of Kaldra, Sword of Kaldra, and Shield of Kaldra, create Kaldra, a legendary 4/4 colorless Avatar creature token. Attach those Equipment to it";
    /// The Book of Vile Darkness: the exiled cards are this card and those
    /// its cost exiled.
    CreateVecna: "create Vecna of exiled" => "create Vecna, a legendary 8/8 black Zombie God creature token with indestructible and all triggered abilities of the exiled cards";
    /// Xanathar, Guild Kingpin (`OneOffLists::shared_tops`).
    PlayTheirTop: "play their top any mana this turn" => "until end of turn, that player can't cast spells, you may look at the top card of their library any time, you may play the top card of their library, and you may spend mana as though it were mana of any color to cast spells this way";
    /// Garth One-Eye: the names are `GARTH` (`effects/procedures/one_offs`).
    CopyNamedCard: "copy unchosen Garth card" => "choose a card name that hasn't been chosen from among Disenchant, Braingeyser, Terror, Shivan Dragon, Regrowth, and Black Lotus. Create a copy of the card with the chosen name. You may cast the copy";
    /// God-Eternal Kefnet: the card revealed.
    CopyCastForLess: "copy that card cast for two less" => "copy that card and you may cast the copy. That copy costs {2} less to cast";
    /// Heliod's Punishment, about the Aura that granted the ability.
    DestroyWithoutTasks: "destroyed without task counters" => "if it has no task counters on it, destroy {who}";
    /// Multiple Choice, line by line: each knows of the last.
    MultipleChoiceOne: "multiple choice one" => "if X is 1, scry 1, then draw a card";
    MultipleChoiceTwo: "multiple choice two" => "if X is 2, you may choose a player. They return a creature they control to its owner's hand";
    MultipleChoiceThree: "multiple choice three" => "if X is 3, create a 4/4 blue and red Elemental creature token";
    MultipleChoiceAll: "multiple choice all" => "if X is 4 or more, do all of the above";
    /// Shadow of the Second Sun.
    BeginningPhase: "beginning phase" => "there is an additional beginning phase after this phase";
    /// Rocco, Street Chef.
    EachPlaysOwnExiled: "each may play own exiled" => "until your next end step, each player may play the card they exiled this way";
    /// Havengul Lich.
    GainsActivatedOfCast: "gains its activated abilities" => "this creature gains all activated abilities of that card until end of turn";
    /// Dancing Sword.
    IsntEquipment: "isnt equipment" => "it isn't an Equipment";
    /// Quenchable Fire, a delayed trigger's (`tail`).
    ThreeMoreThen: "three more" => "it deals an additional 3 damage to that player or planeswalker";
    /// Shuriken: "that creature" is the ability's target, "it" the
    /// Equipment the cost unattached.
    TakesUnlessNinja: "that controller takes unless ninja" => "that creature's controller gains control of {who} unless it was unattached from a Ninja";
    /// Glass Asp, a delayed trigger's (`tail`).
    LosesTwoThen: "loses two" => "{who} loses 2 life";
    /// Grenzo's Ruffians, Super State: relative to the player just dealt
    /// combat damage.
    ThatMuchToOthers: "that much to each other opponent" => "it deals that much damage to each other opponent";
    /// Parapet Thrasher.
    FourToOthers: "four to each other opponent" => "this creature deals 4 damage to each other opponent";
    /// Namor, Atlantean King.
    OthersAtThatPlayer: "others attacking that player boosted" => "other creatures you control attacking that player get +2/+0 until end of turn";
    /// Ordruun Mentor. Its target is a creature attacking an opponent: with
    /// two players, the one attacked.
    FirstStrikeAtThatPlayer: "first strike attacking that player" => "target creature that's attacking that player gains first strike until end of turn";
    /// Minsc & Boo, Timeless Heroes, once its creature is sacrificed.
    ThrowSacrificed: "throw the sacrificed" => "{this} deals X damage to {who}, where X is that creature's power. If the sacrificed creature was a Hamster, draw X cards";
    /// Command Beacon, Netherborn Altar: the game has no commanders.
    CommanderToHand: "commander to hand" => "put your commander into your hand from the command zone";
    /// Campfire: the same.
    CommandersToHand: "commanders to hand" => "put all commanders you own from the command zone and from your graveyard into your hand";
    /// Forge of Heroes: a commander is a target it never has.
    CommanderCounter: "counter by its type" => "put a +1/+1 counter on it if it's a creature and a loyalty counter on it if it's a planeswalker";
    /// Aeon Engine.
    ReverseTurnOrder: "reverse turn order" => "reverse the game's turn order";
    /// Aminatou, the Fateshifter.
    PermanentsPassed: "permanents passed left or right" => "choose left or right. Each player gains control of all nonland permanents other than {this} controlled by the next player in the chosen direction";
    /// Inniaz, the Gale Force.
    OnePassedEach: "one permanent passed each" => "each player gains control of a nonland permanent of your choice controlled by the player to their right";
    /// Unbound Flourishing: the triggering spell, while it is on the stack.
    DoubleItsX: "double its X" => "double the value of X";
    /// Ghazbán Ogre, Wild Dogs.
    RichestTakesThis: "player with most life takes this" => "the player with the most life gains control of this creature";
    /// Celestial Convergence, after it removes a counter.
    RichestWins: "highest life wins without omens" => "if there are no omen counters on {this}, the player with the highest life total wins the game. If two or more players are tied for highest life total, the game is a draw";
    /// Drain Life.
    DrainCapped: "drained of X" => "{this} deals X damage to {who}. You gain life equal to the damage dealt, but not more life than the player's life total before the damage was dealt, the planeswalker's loyalty before the damage was dealt, or the creature's toughness";
    /// Curse of Verbosity.
    AttackersDrawToo: "attackers draw too" => "you draw a card. Each opponent attacking that player does the same";
    /// Azra Bladeseeker: the game has no teams, so yours is you.
    TeamRummages: "team rummages" => "each player on your team may discard a card, then each player who discarded a card this way draws a card";
    /// Curse of Chaos.
    AttackerRummages: "attacking player rummages" => "that attacking player may discard a card. If the player does, they draw a card";
    /// Mirkwood Trapper.
    AttackerBoosted: "that player boosts an attacker" => "that player chooses an attacking creature. It gets +2/+0 until end of turn";
    /// Shredder, Shadow Master.
    CopiesAtOthers: "copies attack each other opponent" => "for each other opponent, create a token that's a copy of {this} tapped and attacking that player, except it isn't legendary. Sacrifice those tokens at end of combat";
    /// The Black Gate.
    EvadesRichest: "evades player with most life" => "choose a player with the most life or tied for most life. Target creature can't be blocked by creatures that player controls this turn";
    /// Out of Time.
    CreaturesOutOfTime: "creatures out of time" => "untap all creatures, then those creatures phase out until {this} leaves the battlefield. Put a time counter on {this} for each creature that phased out this way";
    /// Oubliette.
    PhaseOutUntilLeaves: "phases out until this leaves" => "{who} phases out until {this} leaves the battlefield. Tap that creature as it phases in this way";
    /// Spatial Binding.
    CantPhaseOut: "can't phase out until your next upkeep" => "until your next upkeep, {who} can't phase out";
    /// Time and Tide.
    PhasingSwapped: "phasing swapped" => "simultaneously, all phased-out creatures phase in and all creatures with phasing phase out";
    /// Teferi's Realm.
    ChosenTypePhasesOut: "chosen type phases out" => "{who} chooses artifact, creature, land, or non-Aura enchantment. All nontoken permanents of that type phase out";
    /// Equipoise.
    ExcessPhasesOut: "excess phases out" => "for each land {who} controls in excess of the number you control, choose a land that player controls, then the chosen permanents phase out. Repeat this process for artifacts and creatures";
    /// Breaking Wave.
    CreaturesTappedSwapped: "creatures tapped swapped" => "simultaneously untap all tapped creatures and tap all untapped creatures";
    /// World at War.
    LateCombat: "late combat" => "after the second main phase this turn, there's an additional combat phase followed by an additional main phase";
    /// Keldon Firebombers.
    LandsButThree: "lands but three" => "each player sacrifices all lands they control except for three";
    /// Legate Lanius, Caesar's Ace.
    SacrificeTenth: "each opponent a tenth" => "each opponent sacrifices a tenth of the creatures they control of their choice, rounded up";
    /// Seeds of Innocence.
    ArtifactsForLife: "artifacts for life" => "destroy all artifacts. They can't be regenerated. The controller of each of those artifacts gains life equal to its mana value";
    /// Soulgorger Orgg, as it enters.
    LoseAllButOne: "lose all but one life" => "you lose all but 1 life";
    /// Soulgorger Orgg, as it leaves.
    RegainLifeLost: "regain life lost" => "you gain life equal to the life you lost when it entered";
    /// Walking Sponge.
    LosesOneOfThree: "loses flying first strike or trample" => "{who} loses your choice of flying, first strike, or trample until end of turn";
    /// Obeka, Brute Chronologist.
    ActiveMayEndTurn: "active player may end turn" => "the player whose turn it is may end the turn";
    /// Power Surge.
    UntappedLandsAtStart: "untapped lands damage" => "{this} deals X damage to {who}, where X is the number of untapped lands they controlled at the beginning of this turn";
    /// Barrin's Unmaking.
    ReturnIfCommonColor: "returned if common color" => "return {who} to its owner's hand if that permanent shares a color with the most common color among all permanents or a color tied for most common";
    /// Tsabo's Assassin.
    DestroyIfCommonColor: "destroyed if common color" => "destroy {who} if it shares a color with the most common color among all permanents or a color tied for most common. A creature destroyed this way can't be regenerated";
    /// Kaito, Dancing Shadow.
    LoyaltyTwiceThis: "loyalty twice this turn" => "you may activate loyalty abilities of {this} twice this turn rather than only once";
    /// Kaito, Dancing Shadow.
    MayReturnOneOfThem: "may return one of them" => "you may return one of them to its owner's hand";
    /// The Great Aurora.
    HandAndPermanentsRedrawn: "hand and permanents redrawn" => "each player shuffles all cards from their hand and all permanents they own into their library, then draws that many cards. Each player may put any number of land cards from their hand onto the battlefield";
    /// Warp World.
    PermanentsRerevealed: "permanents rerevealed" => "each player shuffles all permanents they own into their library, then reveals that many cards from the top of their library. Each player puts all artifact, creature, and land cards revealed this way onto the battlefield, then does the same for enchantment cards, then puts all cards revealed this way that weren't put onto the battlefield on the bottom of their library";
    /// Over the Top.
    RevealPerNonland: "reveal per nonland permanent" => "each player reveals a number of cards from the top of their library equal to the number of nonland permanents they control, puts all permanent cards they revealed this way onto the battlefield, and puts the rest into their graveyard";
    /// Conundrum Sphinx.
    NameThenReveal: "each name then reveal" => "each player chooses a card name. Then each player reveals the top card of their library. If the card a player revealed has the name they chose, that player puts it into their hand. If it doesn't, that player puts it on the bottom of their library";
    /// Head Games.
    HandReplacedThe: "hand replaced by the player" => "{who} puts the cards from their hand on top of their library. Search that player's library for that many cards. The player puts those cards into their hand, then shuffles";
    /// Jester's Mask: `HandReplacedThe` in other words.
    HandReplaced: "hand replaced" => "{who} puts the cards from their hand on top of their library. Search that player's library for that many cards. That player puts those cards into their hand, then shuffles";
    /// Mirror of Fate.
    LibraryFromExile: "library from seven exiled" => "choose up to seven face-up exiled cards you own. Exile all the cards from your library, then put the chosen cards on top of your library";
    /// Timesifter.
    ExtraTurnContest: "extra turn contest" => "each player exiles the top card of their library. The player who exiled the card with the greatest mana value takes an extra turn after this one. If two or more players' cards are tied for greatest, the tied players repeat this process until the tie is broken";
    /// Explore the Vastlands.
    EachDigsLandAndSpell: "each digs land and spell" => "each player looks at the top five cards of their library and may reveal a land card and/or an instant or sorcery card from among them. Each player puts the cards they revealed this way into their hand and the rest on the bottom of their library in a random order";
    /// The Three Seasons.
    GraveyardsShuffleThree: "graveyards shuffle three" => "choose three cards in each graveyard. Their owners shuffle those cards into their libraries";
    /// Clarion Ultimatum.
    SearchSameNamesFive: "search same names as five permanents" => "choose five permanents you control. For each of those permanents, you may search your library for a card with the same name as that permanent. Put those cards onto the battlefield tapped, then shuffle";
    /// Doubling Chant.
    SearchSameNamesCreatures: "search same names as your creatures" => "for each creature you control, you may search your library for a creature card with the same name as that creature. Put those cards onto the battlefield, then shuffle";
    /// Dichotomancy.
    SearchSameNamesTheirs: "search same names as their tapped" => "for each tapped nonland permanent {who} controls, search that player's library for a card with the same name as that permanent. Put those cards onto the battlefield under your control, then that player shuffles";
    /// Niv-Mizzet Reborn.
    DigColorPairs: "dig ten color pairs" => "reveal the top ten cards of your library. For each color pair, choose a card that's exactly those colors from among them. Put the chosen cards into your hand and the rest on the bottom of your library in a random order";
    /// Mindblaze.
    NameAndNumber: "name and number" => "choose a nonland card name and a number greater than 0. {Who} reveals their library. If that library contains exactly the chosen number of cards with the chosen name, {this} deals 8 damage to that player. Then that player shuffles";
    /// Lonis, Cryptozoologist.
    TakeFromTheirTopX: "take from their top X" => "{who} reveals the top X cards of their library. You may put a nonland permanent card with mana value X or less from among them onto the battlefield under your control. That player puts the rest on the bottom of their library in a random order";
    /// Struggle for Sanity.
    HandExiledInTurns: "hand exiled in turns" => "{who} reveals their hand. That player exiles a card from it, then you exile a card from it. Repeat this process until all cards in that hand have been exiled. That player returns the cards they exiled this way to their hand and puts the rest into their graveyard";
    /// Queen Kayla bin-Kroog.
    DiscardHandReturnThree: "discard hand return one two three" => "discard all the cards in your hand, then draw that many cards. You may choose an artifact or creature card with mana value 1 you discarded this way, then do the same for artifact or creature cards with mana values 2 and 3. Return those cards to the battlefield";
    /// Creeping Dread.
    DiscardSharedType: "discard shared type" => "each player discards a card. Each opponent who discarded a card that shares a card type with the card you discarded loses 3 life";
    /// Chaotic Transformation.
    ExiledRevealShared: "exiled reveal shared type" => "for each permanent exiled this way, its controller reveals cards from the top of their library until they reveal a card that shares a card type with it, puts that card onto the battlefield, then shuffles";
    /// Thought Dissector.
    RevealUntilArtifactOrX: "reveal until artifact or X" => "{who} reveals cards from the top of their library until an artifact card or X cards are revealed, whichever comes first. If an artifact card is revealed this way, put it onto the battlefield under your control and sacrifice this artifact. Put the rest of the revealed cards into that player's graveyard";
    /// Tunnel Vision.
    NameThenRevealUntil: "name then reveal until" => "choose a card name. {Who} reveals cards from the top of their library until a card with that name is revealed. If it is, that player puts the rest of the revealed cards into their graveyard and puts the card with the chosen name on top of their library. Otherwise, the player shuffles";
    /// Psychotic Episode.
    HandOrTopToBottom: "hand or top to bottom" => "{who} reveals their hand and the top card of their library. You choose a card revealed this way. That player puts the chosen card on the bottom of their library";
    /// Dimir Machinations.
    TheirTopThreeExileAny: "their top three exile any" => "look at the top three cards of {who}'s library. Exile any number of those cards, then put the rest back in any order";
    /// Ransack.
    TheirTopFiveBottomAny: "their top five bottom any" => "look at the top five cards of {who}'s library. Put any number of them on the bottom of that library in any order and the rest on top of the library in any order";
    /// Ashnod's Cylix.
    TopThreeKeepOne: "top three keep one" => "{who} looks at the top three cards of their library, puts one of them back on top of their library, then exiles the rest";
    /// Linessa, Zephyr Mage.
    ReturnOneOfEach: "return one of each" => "{who} returns a creature they control to its owner's hand, then repeats this process for an artifact, an enchantment, and a land";
    /// Magus of the Jar.
    JarExile: "jar exile" => "each player exiles all cards from their hand face down and draws seven cards";
    /// Magus of the Jar, at the next end step.
    JarReturn: "jar return" => "each player discards their hand and returns to their hand each card they exiled this way";
    /// Kozilek, the Broken Reality.
    ManifestTwoFromHands: "manifest two from hands" => "{who} each manifest two cards from their hands. For each card manifested this way, you draw a card";
    /// Bound.
    ReturnPerSacrificedColor: "return per sacrificed color" => "return up to X cards from your graveyard to your hand, where X is the number of colors that creature was";
    /// Isildur's Fateful Strike, after `destroy target creature`.
    ControllerHandDownToFour: "its controller exiles hand down to four" => "if its controller has more than four cards in hand, they exile cards from their hand equal to the difference";
    /// Sword of Hearth and Home.
    ExileWithBasicReturn: "exile with basic land both enter" => "exile {who}, then search your library for a basic land card. Put both cards onto the battlefield under your control, then shuffle";
    /// Hew the Entwood.
    SacrificeLandsDig: "sacrifice lands dig that many" => "sacrifice any number of lands. Reveal the top X cards of your library, where X is the number of lands sacrificed this way. Choose any number of artifact and/or land cards revealed this way. Put all nonland cards chosen this way onto the battlefield, then put all land cards chosen this way onto the battlefield tapped, then put the rest on the bottom of your library in a random order";
    /// Hurkyl, Master Wizard.
    DigCastTypes: "dig five types cast" => "reveal the top five cards of your library. For each card type among noncreature spells you've cast this turn, you may put a card of that type from among the revealed cards into your hand. Put the rest on the bottom of your library in a random order";
    /// Lich's Mastery.
    ExilePerLifeLost: "exile per life lost" => "for each 1 life you lost, exile a permanent you control or a card from your hand or graveyard";
    /// The Aesir Escape Valhalla, chapter I: the card is linked to the Saga.
    AesirExile: "exile linked permanent card gain mana value" => "exile a permanent card from your graveyard. You gain life equal to its mana value";
    /// The Aesir Escape Valhalla, chapter III.
    AesirReturn: "return this Saga and exiled card" => "return this Saga and the exiled card to their owner's hand";
    /// The Creation of Avacyn, chapter II.
    TurnExiledUpLoseLife: "turn exiled card up lose life" => "turn the exiled card face up. If it's a creature card, you lose life equal to its mana value";
    /// The Creation of Avacyn, chapter III.
    ExiledCreatureOrHand: "exiled card to battlefield or hand" => "you may put the exiled card onto the battlefield if it's a creature card. If you don't put it onto the battlefield, put it into its owner's hand";
    /// Amplifire.
    RevealUntilDoubleBase: "reveal until creature double base" => "reveal cards from the top of your library until you reveal a creature card. Until your next turn, this creature's base power becomes twice that card's power and its base toughness becomes twice that card's toughness. Put the revealed cards on the bottom of your library in a random order";
    /// Nezumi Graverobber.
    /// Tyvar the Bellicose: what `Event::ManaAbilityResolved` counted.
    CountersForMana: "put plus counters equal to mana produced" => "put a number of +1/+1 counters on it equal to the amount of mana {this} produced";
    /// Sasaya, Orochi Ascendant.
    FlipIfSevenLands: "flip if seven land cards in hand" => "if you have seven or more land cards in your hand, flip {this}";
    FlipIfGraveyardEmpty: "flip if that graveyard is empty" => "if no cards are in that graveyard, flip this creature";
    /// Strongarm Tactics.
    DiscardCreatureOrLose: "discard creature or lose life" => "each player discards a card. Then each player who didn't discard a creature card this way loses 4 life";
    /// Scythe Specter.
    DiscardGreatestLoses: "discard greatest loses life" => "each opponent discards a card. Each player who discarded a card with the greatest mana value among cards discarded this way loses life equal to that mana value";
    /// Flux.
    EachDiscardsAnyDraws: "each discards any and redraws" => "each player discards any number of cards, then draws that many cards";
    /// Nature's Resurgence.
    EachDrawsPerCreatureCard: "each draws per creature card in graveyard" => "each player draws a card for each creature card in their graveyard";
    /// Breakthrough.
    DrawFourKeepX: "draw four keep X" => "draw four cards, then choose X cards in your hand and discard the rest";
    /// Dream Cache.
    DrawThreePutTwoSameEnd: "draw three put two on one end" => "draw three cards, then put two cards from your hand both on top of your library or both on the bottom of your library";
    /// Doomsday.
    KeepFiveOfLibrary: "library becomes five" => "search your library and graveyard for five cards and exile the rest. Put the chosen cards on top of your library in any order. You lose half your life, rounded up";
    /// Gaea's Balance.
    SearchEachBasicType: "search each basic land type" => "search your library for a land card of each basic land type, put those cards onto the battlefield, then shuffle";
    /// Rites of Spring.
    DiscardAnySearchBasics: "discard any search that many basics" => "discard any number of cards. Search your library for up to that many basic land cards, reveal them, put them into your hand, then shuffle";
    /// Last Rites.
    DiscardAnyStripHand: "discard any strip hand" => "discard any number of cards. {Who} reveals their hand, then you choose a nonland card from it for each card discarded this way. That player discards those cards";
    /// Eye of Yawgmoth.
    RevealPowerKeepOne: "reveal sacrificed power keep one" => "reveal a number of cards from the top of your library equal to the sacrificed creature's power. Put one into your hand and exile the rest";
    /// Harper Recruiter.
    DigParty: "dig four party" => "look at the top four cards of your library. You may reveal a Cleric card, a Rogue card, a Warrior card, and/or a Wizard card from among them and put those cards into your hand. Put the rest on the bottom of your library in a random order";
    /// Bounty of Skemfar.
    DigLandAndElf: "dig six land and Elf" => "reveal the top six cards of your library. You may put up to one land card from among them onto the battlefield tapped and up to one Elf card from among them into your hand. Put the rest on the bottom of your library in a random order";
    /// Wakanda Forever!
    DigPermanentTwoWays: "dig six permanent two ways" => "reveal the top six cards of your library. You may put a permanent card from among them onto the battlefield with an indestructible counter on it. You may put a permanent card from among them into your hand. Put the rest into your graveyard";
    /// Manabond.
    HandLandsThenDiscard: "hand lands then discard" => "you may reveal your hand and put all land cards from it onto the battlefield. If you do, discard your hand";
    /// Grindstone.
    MillTwoRepeatColor: "mill two repeat on color" => "{who} mills two cards. If two cards that share a color were milled this way, repeat this process";
    /// Helm of Obedience.
    MillUntilCreatureOrX: "mill until creature or X" => "{who} mills a card, then repeats this process until a creature card or X cards have been put into their graveyard this way, whichever comes first. If one or more creature cards were put into that graveyard this way, sacrifice this artifact and put one of them onto the battlefield under your control";
    /// Collision of Realms.
    CreaturesReplaced: "creatures shuffled and replaced" => "each player shuffles all creatures they own into their library. Each player who shuffled a nontoken creature into their library this way reveals cards from the top of their library until they reveal a creature card, then puts that card onto the battlefield and the rest on the bottom of their library in a random order";
    /// Decree of Annihilation.
    ExileNearlyAll: "exile permanents graveyards and hands" => "exile all artifacts, creatures, and lands from the battlefield, all cards from all graveyards, and all cards from all hands";
    /// Infernal Caretaker.
    ReturnAllZombieCards: "return all Zombie cards" => "return all Zombie cards from all graveyards to their owners' hands";
    /// Saprazzan Bailiff.
    ExileAllRelicCards: "exile all artifact and enchantment cards" => "exile all artifact and enchantment cards from all graveyards";
    /// Saprazzan Bailiff.
    ReturnAllRelicCards: "return all artifact and enchantment cards" => "return all artifact and enchantment cards from all graveyards to their owners' hands";
    /// Indentured Djinn.
    OthersMayDrawThree: "others may draw three" => "each other player may draw up to three cards";
    /// Mind Extraction.
    DiscardSacrificedColors: "discard sacrificed colors" => "{who} reveals their hand and discards all cards of each of the sacrificed creature's colors";
    /// Abandon Hope.
    StripXFromHand: "strip X from hand" => "look at {who}'s hand and choose X cards from it. That player discards those cards";
    /// Discordant Dirge.
    StripVersesFromHand: "strip verse counters from hand" => "look at {who}'s hand and choose up to X cards from it, where X is the number of verse counters on this enchantment. That player discards those cards";
    /// Guiding Spirit.
    TopGraveyardCreatureToLibrary: "top graveyard creature to library" => "if the top card of {who}'s graveyard is a creature card, put that card on top of that player's library";
    /// Bison Whistle.
    TopBisonCreatureOrElse: "top card Bison creature or else" => "look at the top card of your library. If it's a Bison card, you may put it onto the battlefield. If it's a creature card, you may reveal it and put it into your hand. Otherwise, you may put it into your graveyard";
    /// Smelting Vat.
    DigSmelted: "dig eight smelted artifacts" => "reveal the top eight cards of your library. Put up to two noncreature artifact cards with total mana value less than or equal to the sacrificed artifact's mana value from among them onto the battlefield and the rest on the bottom of your library in a random order";
    /// Selvala, Heart of the Wilds.
    DrawIfPowerUnmatched: "controller may draw if power is greatest" => "its controller may draw a card if its power is greater than each other creature's power";
    /// Denying Wind.
    ExileSevenFromLibrary: "exile seven from library" => "search {who}'s library for up to seven cards and exile them. Then that player shuffles";
    /// Tombfire.
    ExileFlashbackCards: "exiles flashback cards" => "{who} exiles all cards with flashback from their graveyard";
    /// Pack Hunt.
    SearchThreeSameName: "search three with same name" => "search your library for up to three cards with the same name as {who}, reveal them, put them into your hand, then shuffle";
    /// Verdant Succession.
    ControllerSearchesSameName: "controller may search same name" => "that creature's controller may search their library for a card with the same name as that creature, put it onto the battlefield, then shuffle";
    /// Captain Kirk, Boldly Going.
    SearchBasicOrEnterprise: "search basic or Starship Enterprise" => "search your library and/or graveyard for a basic land card or a card named Starship Enterprise, reveal it, and put it into your hand. If you search your library this way, shuffle";
    /// Wasp, Shrinking Savior.
    DrawPerNegativePower: "draw per negative power" => "draw a card for each creature with power less than 0 on the battlefield";
    /// Corpse Augur.
    DrawLosePerCreatureCard: "draw and lose per creature card" => "you draw X cards and you lose X life, where X is the number of creature cards in {who}'s graveyard";
    /// Dance with Calamity.
    DanceWithCalamity: "exile until thirteen then cast" => "shuffle your library. As many times as you choose, you may exile the top card of your library. If the total mana value of the cards exiled this way is 13 or less, you may cast any number of spells from among those cards without paying their mana costs";
    /// Codie, Vociferous Codex, as the next spell is cast.
    ExileUntilLesserSpell: "exile until lesser instant or sorcery" => "exile cards from the top of your library until you exile an instant or sorcery card with lesser mana value. Until end of turn, you may cast that card without paying its mana cost. Put each other card exiled this way on the bottom of your library in a random order";
    /// Chandra, Heart of Fire.
    SearchRedSpellsAddSix: "search red spells add six" => "search your graveyard and library for any number of red instant and/or sorcery cards, exile them, then shuffle. You may cast them this turn. Add six {R}";
    /// Determined.
    OtherSpellsUncounterable: "other spells uncounterable" => "other spells you control can't be countered this turn";
    /// Conspiracy Theorist.
    ExileOneDiscardedCast: "exile one of them may cast" => "you may exile one of them from your graveyard. If you do, you may cast it this turn";
    /// Grimoire Thief.
    TurnExiledUpCounterNames: "turn exiled up counter names" => "turn all cards exiled with this creature face up. Counter all spells with those names";
    /// Druidic Ritual.
    ReturnCreatureAndLand: "return a creature and a land" => "return up to one creature card and up to one land card from your graveyard to your hand";
    /// Tinybones, Trinket Thief.
    EmptyHandsLoseTen: "empty hands lose ten" => "each opponent with no cards in hand loses 10 life";
    /// Intellect Devourer.
    OpponentsExileFromHand: "each opponent exiles from hand" => "each opponent exiles a card from their hand until {this} leaves the battlefield";
    /// Kynaios and Tiro of Meletis.
    EachLandOrDraw: "each may put land else opponents draw" => "each player may put a land card from their hand onto the battlefield, then each opponent who didn't draws a card";
    /// Grenzo, Dungeon Warden.
    BottomCardEnters: "bottom card to graveyard enters" => "put the bottom card of your library into your graveyard. If it's a creature card with power less than or equal to {this}'s power, put it onto the battlefield";
    /// Currency Converter.
    ExiledToGraveyard: "exiled card to graveyard" => "put a card exiled with {this} into its owner's graveyard";
    /// The Temporal Anchor, after its scrying trigger.
    ExileThatManyFromBottom: "exile that many from bottom" => "exile that many cards from the bottom of your library";
    /// Arbiter of the Ideal.
    TopEntersManifestation: "top card enters with manifestation" => "reveal the top card of your library. If it's an artifact, creature, or land card, you may put it onto the battlefield with a manifestation counter on it. That permanent is an enchantment in addition to its other types";
    /// Grinning Totem.
    SearchTheirsPlayUntilUpkeep: "search library exile card play until next upkeep" => "search {who}'s library for a card and exile it. Then that player shuffles. Until the beginning of your next upkeep, you may play that card";
    /// Grinning Totem, as its controller's next upkeep begins.
    UnplayedToGraveyard: "unplayed card to graveyard" => "if you haven't played it, put it into its owner's graveyard";
    /// Chandra, Heart of Fire.
    DiscardHandExileThree: "discard hand exile three play" => "discard your hand, then exile the top three cards of your library. Until end of turn, you may play cards exiled this way";
    /// The inherent ability of rad counters (CR 728.1); on no card.
    Radiation: "radiation" => "{who} mills a number of cards equal to the number of rad counters they have. For each nonland card milled this way, that player loses 1 life and removes one rad counter from themselves";
    /// Bribe Taker.
    KindsOntoThis: "each kind may choose onto this" => "for each kind of counter on permanents you control, you may put your choice of a +1/+1 counter or a counter of that kind on this creature";
    /// Exotic Pets, after its tokens.
    KindsOntoEither: "each kind onto either token" => "for each kind of counter among creatures you control, put a counter of that kind on either of those tokens";
    /// Goldberry, River-Daughter.
    MoveMissingKinds: "move each kind not on this from" => "move a counter of each kind not on {this} from {who} onto {this}";
    /// Goldberry, River-Daughter.
    MoveSomeOnto: "move one or more counters from this onto" => "move one or more counters from {this} onto {who}";
    /// Contractual Safeguard.
    ChosenKindOntoOthers: "chosen kind onto each other" => "choose a kind of counter on a creature you control. Put a counter of that kind on each other creature you control";
    /// Clockspinning.
    RemoveOrAddChosen: "remove or add chosen counter" => "choose a counter on {who}. Remove that counter from that permanent or card or put another of those counters on it";
    /// The Caves of Androzani.
    AnotherOnEachNonSaga: "another counter on each non-Saga" => "for each non-Saga permanent, choose a counter on it. You may put an additional counter of that kind on that permanent";
    /// Spike Cannibal.
    MoveAllPlusOnesHere: "move all plus counters here" => "move all +1/+1 counters from all creatures onto it";
    /// Forgotten Ancient, after `you may`.
    ShareOutPlusOnes: "move any plus counters onto others" => "move any number of +1/+1 counters from this creature onto other creatures";
    /// Etrata, the Silencer.
    EtrataHit: "exile with hit counter and shuffle away" => "exile {who} and put a hit counter on that card. That player loses the game if they own three or more exiled cards with hit counters on them. {this}'s owner shuffles {this} into their library";
    /// Descent into Madness.
    ExilePerDespair: "each exiles per despair counter" => "each player exiles X permanents they control and/or cards from their hand, where X is the number of despair counters on this enchantment";
    /// Wheel of Potential, after `you may pay any energy`.
    WheelOfPotential: "each may exile hand and draw energy paid" => "each player may exile their hand and draw a number of cards equal to the amount of {E} paid this way. If seven or more {E} was paid this way, you may play cards you own exiled this way until the end of your next turn";
    /// Kang Prime.
    ExileUntilNonlandSuspend: "exile until nonland suspended" => "exile cards from the top of your library until you exile a nonland card. Put two time counters on that card. If it doesn't have suspend, it gains suspend";
    /// Sibylline Soothsayer.
    RevealUntilThreeSuspend: "reveal until three suspended" => "reveal cards from the top of your library until you reveal a nonland card with mana value 3 or greater. Exile that card with three time counters on it. If it doesn't have suspend, it gains suspend. Put the rest of the revealed cards on the bottom of your library in a random order";
    /// Bound.
    ExileThisCard: "exile this card" => "exile this card";
    /// Auratouched Mage.
    SearchAuraOntoIt: "search Aura onto this" => "search your library for an Aura card that could enchant it. If {this} is still on the battlefield, put that Aura card onto the battlefield attached to it. Otherwise, reveal the Aura card and put it into your hand. Then shuffle";
    /// Bruna, Light of Alabaster.
    GatherAuras: "gather Auras" => "you may attach to it any number of Auras on the battlefield and you may put onto the battlefield attached to it any number of Aura cards that could enchant it from your graveyard and/or hand";
    /// Curse of Misfortunes.
    SearchOtherCurse: "search differently named Curse" => "search your library for a Curse card that doesn't have the same name as a Curse attached to enchanted player, put it onto the battlefield attached to that player, then shuffle";
    /// Storm Herald.
    ReturnAurasToCreatures: "return Auras to your creatures" => "return any number of Aura cards from your graveyard to the battlefield attached to creatures you control";
    /// Reckless Crew.
    TokensEquipped: "equip each of those tokens" => "for each of those tokens, you may attach an Equipment you control to it";
    /// Liberated Livestock.
    TokensEnchanted: "enchant each of those tokens" => "for each of those tokens, you may put an Aura card from your hand and/or graveyard onto the battlefield attached to it";
    /// Inventory Management.
    EachAttachmentMoves: "attach each Aura and Equipment" => "for each Aura and Equipment you control, you may attach it to a creature you control";
    /// Fumble, after returning the creature to its owner's hand.
    TakeWhatWasAttached: "take what was attached" => "gain control of all Auras and Equipment that were attached to it, then attach them to another creature";
    /// Enchantment Alteration.
    AttachToSameType: "attached to another of that type" => "attach {who} to another permanent of that type";
    /// Yuffie, Materia Hunter.
    EquipThis: "attach Equipment to this" => "then you may attach an Equipment you control to {this}";
    /// Nettlevine Blight.
    AttachToCreatureOrLand: "attached to creature or land you control" => "attach {who} to a creature or land you control";
    /// Flickerform.
    ExileWithAuras: "exile enchanted creature with Auras" => "exile enchanted creature and all Auras attached to it";
    /// Flickerform, at the next end step.
    ReturnWithAuras: "return it with Auras" => "return that card to the battlefield under its owner's control. If you do, return the other cards exiled this way to the battlefield under their owners' control attached to that creature";
    /// Remove Enchantments.
    RemoveEnchantments: "remove enchantments" => "return to your hand all enchantments you both own and control, all Auras you own attached to permanents you control, and all Auras you own attached to attacking creatures your opponents control. Then destroy all other enchantments you control, all other Auras attached to permanents you control, and all other Auras attached to attacking creatures your opponents control";
    /// Sunforger.
    SearchInstantCast: "search red or white instant cast free" => "search your library for a red or white instant card with mana value 4 or less and cast that card without paying its mana cost. Then shuffle";
    /// Rhuk, Hexgold Nabber.
    TakeItsEquipment: "attach its Equipment to this" => "attach all Equipment attached to that creature to {this}";
    /// Jester's Scepter: the card the cost put into a graveyard.
    CounterIfNamedAsCard: "counter if named as that card" => "counter {who} if it has the same name as that card";
    /// Charmed Pendant.
    AddManaOfMilled: "add mana of milled card" => "for each colored mana symbol in the milled card's mana cost, add one mana of that color";
    /// Baba Lysaga, Night Witch.
    ThreeTypesSacrificed: "if three card types sacrificed drain and draw" => "if there were three or more card types among the sacrificed permanents, each opponent loses 3 life, you gain 3 life, and you draw three cards";
    /// Enchanter's Bane.
    DamageUnlessSacrificed: "deals its mana value unless sacrificed" => "{who} deals damage equal to its mana value to its controller unless that player sacrifices it";
    /// Essence Vortex.
    DestroyUnlessLife: "destroyed unless life equal to toughness" => "destroy {who} unless its controller pays life equal to its toughness. A creature destroyed this way can't be regenerated";
    /// Fade Away.
    SacrificePerCreatureUnlessPaid: "sacrifice per creature unless paid" => "for each creature, its controller sacrifices a permanent of their choice unless they pay {1}";
    /// Read the Runes.
    DiscardPerDrawnUnlessSacrifice: "discard per drawn unless sacrifice" => "for each card drawn this way, discard a card unless you sacrifice a permanent";
    /// Oath of Lim-Dûl.
    SacrificePerLifeUnlessDiscard: "sacrifice per life lost unless discard" => "for each 1 life you lost, sacrifice a permanent other than {this} unless you discard a card";
    /// Archfiend of Spite.
    LosesUnlessSacrificesThatMany: "loses that much unless sacrifices that many" => "{who} loses that much life unless they sacrifice that many permanents of their choice";
    /// Tainted Pact.
    TaintedPact: "exile top until taken or same name" => "exile the top card of your library. You may put that card into your hand unless it has the same name as another card exiled this way. Repeat this process until you put a card into your hand or you exile two cards with the same name, whichever comes first";
    /// Dead Ringers.
    DestroyUnlessColorsDiffer: "destroyed unless colors differ" => "destroy {who} unless either one is a color the other isn't. They can't be regenerated";
    /// Sylvan Library.
    SylvanLibrary: "draw two pay or put back two" => "you may draw two additional cards. If you do, choose two cards in your hand drawn this turn. For each of those cards, pay 4 life or put the card on top of your library";
    /// Sanity Grinding.
    SanityGrinding: "mill per blue symbol of top ten" => "reveal the top ten cards of your library. For each blue mana symbol in the mana costs of the revealed cards, {who} mills a card. Then put the cards you revealed this way on the bottom of your library in any order";
    /// Verdant Mastery.
    VerdantMastery: "search four basics split" => "search your library for up to four basic land cards and reveal them. Put one of them onto the battlefield tapped under an opponent's control if the {3}{G} cost was paid. Put two of them onto the battlefield tapped under your control and the rest into your hand. Then shuffle";
    /// Rhystic Scrying.
    DiscardThreeIfAnyPays: "any player pays two discard three" => "if any player pays {2}, discard three cards";
    /// Grip of Amnesia.
    CounterUnlessGraveyardExiled: "countered unless controller exiles graveyard" => "counter {who} unless its controller exiles all cards from their graveyard";
    /// Cryptic Gateway.
    PutCreatureSharingTapped: "put creature sharing type with tapped" => "you may put a creature card from your hand that shares a creature type with each creature tapped this way onto the battlefield";
    /// The Five Doctors.
    SearchFiveDoctors: "search five Doctors" => "search your library and/or graveyard for up to five Doctor cards, reveal them, and put them into your hand. If you search your library this way, shuffle. If this spell was kicked, put those cards onto the battlefield instead of putting them into your hand";
    /// Cephalid Shrine.
    CounterUnlessPaysPerNamesake: "counter that spell unless pays per namesake" => "counter that spell unless that player pays {X}, where X is the number of cards in all graveyards with the same name as the spell";
    /// Holistic Wisdom.
    ReturnIfSharesTypeWithExiled: "return if shares type with exiled" => "return {who} to your hand if it shares a card type with the card exiled this way";
    /// Niv-Mizzet, Ghost Counsel.
    PayThatMuchDrawThatMany: "may pay that much life draw that many" => "you may pay that much life. If you do, draw that many cards";
    /// The First Tyrannic War.
    PutCreatureCountersIfX: "put creature counters per land if X cost" => "you may put a creature card from your hand onto the battlefield. If its mana cost contains {X}, it enters with a number of +1/+1 counters on it equal to the number of lands you control";
    /// Minamo's Meddling.
    CounterDiscardSpliced: "counter and discard spliced names" => "counter {who}. That spell's controller reveals their hand, then discards each card with the same name as a card spliced onto that spell";
    /// Body Snatcher.
    ExileUnlessDiscardCreature: "exile this unless discard creature card" => "exile it unless you discard a creature card";
    /// Phyrexian Devourer.
    CountersPerExiledManaValue: "counters per exiled mana value" => "put X +1/+1 counters on {this}, where X is the exiled card's mana value";
    /// Living Breakthrough.
    BanThatManaValue: "opponents can't cast spells of that mana value until your next turn" => "your opponents can't cast spells with the same mana value as that spell until your next turn";
    /// Mechtitan Core: the Core itself isn't linked to itself.
    ReturnExiledWithTapped: "return cards exiled with it tapped" => "return all cards exiled with {this} except this card to the battlefield tapped under their owners' control";
    /// Radiate.
    CopyForEachOther: "copy for each other target" => "choose {who}. Copy that spell for each other permanent or player the spell could target. Each copy targets a different one of those permanents and players";
    /// Radiant Performer.
    CopyEitherForEachOther: "copy either for each other target" => "choose {who}. Copy that spell or ability for each other permanent or player the spell or ability could target. Each copy targets a different one of those permanents and players";
    /// Frontline Heroism, after it creates the token.
    CopyThatOntoToken: "copy that spell onto token" => "copy that spell. The copy targets that token";
    /// Shiko and Narset, Unified.
    CopyThatIfItTargets: "copy that spell if it targets else draw" => "copy that spell if it targets a permanent or player, and you may choose new targets for the copy. If you don't copy a spell this way, draw a card";
    /// Battle for Bretagard, chapter III.
    CopyDifferentTokens: "copy tokens with different names" => "choose any number of artifact tokens and/or creature tokens you control with different names. For each of them, create a token that's a copy of it";
    /// Red Sun's Twilight.
    CopyDestroyedArtifacts: "copy destroyed artifacts" => "for each artifact destroyed this way, create a token that's a copy of it. Those tokens gain haste";
    /// Fractured Identity, after `exile target nonland permanent`.
    OthersCopyIt: "others copy it" => "each player other than its controller creates a token that's a copy of it";
    /// Parallel Evolution.
    EachCreatureTokenCopied: "each creature token copied" => "for each creature token on the battlefield, its controller creates a token that's a copy of that creature";
    /// Haunting Imitation, whose `except` block says the exceptions.
    CopyRevealedCreatures: "copy revealed creatures" => "each player reveals the top card of their library. For each creature card revealed this way, create a token that's a copy of that card, except it's 1/1, it's a Spirit in addition to its other types, and it has flying. If no creature cards were revealed this way, return {this} to its owner's hand";
    /// Grist, the Plague Swarm, whose `except` block says the exceptions.
    CopyGraveyardCreatures: "copy graveyard creatures" => "for each creature card in your graveyard, create a token that's a copy of it, except it's a 1/1 black and green Insect";
    /// Awaken the Maelstrom.
    CopyOneOfYours: "copy a permanent you control" => "create a token that's a copy of a permanent you control";
    /// Awaken the Maelstrom.
    DistributeThree: "distribute three counters among yours" => "distribute three +1/+1 counters among one, two, or three creatures you control";
    /// Invasion of Alara.
    ExileTwoCastOne: "exile until two cast one keep one" => "exile cards from the top of your library until you exile two nonland cards with mana value 4 or less. You may cast one of those two cards without paying its mana cost. Put one of them into your hand. Then put the other cards exiled this way on the bottom of your library in a random order";
    /// Brudiclad, Telchor Engineer.
    TokensBecomeCopies: "other tokens become chosen token" => "then you may choose a token you control. If you do, each other token you control becomes a copy of that token";
    /// March from Velis Vel.
    LandsBecomeCopies: "lands of a type become copies" => "choose a nonbasic land type. Each land you control of that type becomes a copy of {who} until end of turn and gains haste until end of turn";
    /// Vision Charm.
    LandTypeBecomesBasic: "land type becomes basic type" => "choose a land type and a basic land type. Each land of the first chosen type becomes the second chosen type until end of turn";
    /// Celestial Judgment.
    KeepOnePerPower: "keep one creature per power" => "for each different power among creatures on the battlefield, choose a creature with that power. Destroy each creature not chosen this way";
    /// Fell the Mighty.
    DestroyPowerGreater: "destroy creatures with greater power" => "destroy all creatures with power greater than {who}'s power";
    /// Winnow.
    DestroyIfNamesake: "destroy if namesake" => "destroy {who} if another permanent with the same name is on the battlefield";
    /// Sigardian Zealot.
    PumpDifferentPowers: "pump creatures with different powers" => "choose any number of creatures with different powers. Each of them gets +X/+X and gains vigilance until end of turn, where X is this creature's power";
    /// Blood Lust.
    BloodLust: "plus four minus up to four" => "if {who} has toughness 5 or greater, it gets +4/-4 until end of turn. Otherwise, it gets +4/-X until end of turn, where X is its toughness minus 1";
    /// Conformer Shuriken, granted to a creature.
    CountersForDifference: "counters for difference in power" => "if that creature has greater power than this creature, put a number of +1/+1 counters on this creature equal to the difference";
    /// Sentinel.
    BaseToughnessFromPower: "base toughness from power" => "this creature's base toughness becomes equal to 1 plus the power of {who}";
    /// Wall of Tombstones.
    BaseToughnessFromGraveyard: "base toughness from graveyard" => "this creature's base toughness becomes equal to 1 plus the number of creature cards in your graveyard";
    /// Halfdane.
    BaseSizeOfTarget: "base size of target until next upkeep" => "{this}'s base power and toughness become equal to the power and toughness of {who} until the end of your next upkeep";
    /// Shyft.
    BecomesColorsOfChoice: "may become colors of choice" => "you may have this creature become the color or colors of your choice";
    /// Xathrid Gorgon.
    Petrified: "petrified" => "it gains defender and becomes a colorless artifact in addition to its other types. Its activated abilities can't be activated";
    /// Interdict, after countering the ability.
    StopActivated: "stop its other activations" => "that permanent's activated abilities can't be activated this turn";
    /// Stick Together.
    KeepParty: "keep a party" => "each player chooses a party from among creatures they control, then sacrifices the rest";
    /// Braids, Arisen Nightmare.
    SacrificeSharedType: "sacrifice shared type" => "you may sacrifice an artifact, creature, enchantment, land, or planeswalker. If you do, each opponent may sacrifice a permanent of their choice that shares a card type with it. For each opponent who doesn't, that player loses 2 life and you draw a card";
    /// Twist Allegiance.
    SwapCreatures: "swap creatures" => "you and {who} each gain control of all creatures the other controls until end of turn. Untap those creatures. Those creatures gain haste until end of turn";
    /// Reins of Power, whose target is named already.
    SwapCreaturesThat: "swap creatures with that opponent" => "you and that opponent each gain control of all creatures the other controls until end of turn";
    /// Perplexing Chimera.
    ExchangeWithSpell: "exchange with that spell" => "exchange control of this creature and that spell. If you do, you may choose new targets for the spell";
    /// Blim, Comedic Genius.
    LoseForUnowned: "lose for permanents not owned" => "each player loses life and discards cards equal to the number of permanents they control but don't own";
    /// Hofri Ghostforge, whose `except` block says the exceptions: the token
    /// is linked to the card this exiled (CR 607.2).
    ExileAndCopySpirit: "exile it and copy as Spirit" => "exile it. If you do, create a token that's a copy of that creature, except it's a Spirit in addition to its other types and it has \"When this token leaves the battlefield, return the exiled card to its owner's graveyard.\"";
    /// Ral and the Implicit Maze, chapter II.
    ExileTwoPlayNextTurn: "exile two play them until next turn ends" => "exile the top two cards of your library. You may play them until the end of your next turn";
    /// Grist, the Plague Swarm: the token its ability just created.
    DeathtouchCounterOnToken: "deathtouch counter on the token" => "put a deathtouch counter on the token if a black card was milled this way";
    /// Angel's Trumpet.
    TapIdle: "tap idle and damage" => "tap all untapped creatures {who} controls that didn't attack this turn. {This} deals damage to the player equal to the number of creatures tapped this way";
    /// Siren's Call.
    ActivePlayerAttacks: "active player's creatures attack" => "creatures the active player controls attack this turn if able";
    /// Siren's Call, at the end step.
    DestroyIdle: "destroy idle creatures" => "destroy all non-Wall creatures that player controls that didn't attack this turn. Ignore this effect for each creature the player didn't control continuously since the beginning of the turn";
    /// Maddening Imp.
    NonWallsAttack: "active player's non-walls attack" => "non-Wall creatures the active player controls attack this turn if able";
    /// Maddening Imp, at the end step.
    DestroyIdleOfThose: "destroy those idle" => "destroy each of those creatures that didn't attack this turn";
    /// Total War.
    DestroyUnattacking: "destroy those not attacking" => "destroy all untapped non-Wall creatures {who} controls that didn't attack, except for creatures the player hasn't controlled continuously since the beginning of the turn";
    /// Heat Stroke.
    DestroyBlockersAndBlocked: "destroy blockers and blocked" => "destroy each creature that blocked or was blocked this turn";
    /// Joven's Ferrets.
    TapItsBlockers: "tap and freeze its blockers" => "tap all creatures that blocked {this} this turn. They don't untap during their controller's next untap step";
    /// Erg Raiders.
    DamageUnlessNew: "damage two unless new" => "it deals 2 damage to you unless it came under your control this turn";
    /// Portal Mage (its rulings: no restriction, requirement or cost of
    /// attacking applies, and nothing "attacks").
    MayReselectAttacked: "may reselect attacked" => "you may reselect which player or permanent {who} is attacking";
    /// Windshaper Planetar.
    MayReselectEach: "may reselect attacked for each" => "for each attacking creature, you may reselect which player or permanent that creature is attacking";
    /// Witch-king of Angmar.
    SacrificeDamager: "sacrifice damager" => "each opponent sacrifices a creature of their choice that dealt combat damage to you this turn";
    /// Zurgo and Ojutai: one of the creatures that dealt the damage.
    MayReturnOneOfThoseDragons: "may return one of those dragons" => "you may return one of those Dragons to its owner's hand";
    /// Neyith of the Dire Hunt.
    MustBeBlockedThisCombat: "must be blocked this combat" => "that creature must be blocked this combat if able";
    /// Raphael, Tag Team Tough.
    CombatAfterThisCombat: "another combat after this combat" => "after this combat phase, there is an additional combat phase";
    /// Air Nomad Student.
    PlusCounterOnIt: "plus counter on it" => "put a +1/+1 counter on it";
    /// Coveted Jewel.
    DrawThreeAndTakeThis: "draw three and take this" => "{who} draws three cards and gains control of {this}. Untap it";
    /// Kwain, Itinerant Meddler.
    DrawForLife: "each may draw for life" => "each player may draw a card, then each player who drew a card this way gains 1 life";
    /// Liliana's Talent.
    DestroyDamager: "destroy damaging creature" => "destroy that creature";
    /// Vulture, Feathered Fiend.
    CounterEachOfBatchDraw: "counter on each of the batch and draw" => "put a +1/+1 counter on each of those creatures and draw a card";
    /// Fall of the Impostor.
    ExileGreatestOf: "exile their greatest creature" => "exile a creature with the greatest power among creatures {who} controls";
    /// Full Flowering.
    PopulateX: "populate X times" => "populate X times";
    /// Keen Duelist.
    RevealTopDuel: "reveal top cards against you" => "you and {who} each reveal the top card of your library. You each lose life equal to the mana value of the card revealed by the other player. You each put the card you revealed into your hand";
    /// Inspirit, Flagship Vessel.
    PlusOneOrTwoCharge: "gets plus one or two charge counters" => "put your choice of a +1/+1 counter or two charge counters on {who}";
    /// Dance of the Manse, after the return.
    ReturnedAreFourFours: "returned permanents become four fours" => "those permanents are 4/4 creatures in addition to their other types";
    /// Druid of Purification.
    EachMayChooseDestroyed: "each may choose artifact or enchantment destroyed" => "starting with you, each player may choose an artifact or enchantment you don't control. Destroy each permanent chosen this way";
    /// Papalymo Totolymo.
    LosersSacrificeGreatest: "opponents who lost life sacrifice greatest" => "each opponent who lost life this turn sacrifices a creature with the greatest power among creatures they control";
    /// Mutational Advantage.
    ShieldCountered: "shield permanents with counters" => "permanents you control with counters on them gain hexproof and indestructible until end of turn. Prevent all damage that would be dealt to those permanents this turn";
    /// Arcane Denial.
    MayDrawUpToTwo: "may draw up to two" => "{who} may draw up to two cards";
    /// Tezzeret, Cruel Machinist.
    HandFaceDownArtifacts: "put hand face down as artifact creatures" => "put any number of cards from your hand onto the battlefield face down. They're 5/5 artifact creatures";
    /// Valki, God of Lies.
    ExileRevealedCreatures: "opponents reveal hands and lose creature cards" => "each opponent reveals their hand. For each opponent, exile a creature card they revealed this way until {this} leaves the battlefield";
    /// Valki, God of Lies.
    BecomeExiledWithX: "become exiled creature card with mana value X" => "choose a creature card exiled with {this} with mana value X. {This} becomes a copy of that card";
    /// Donnie & April, Adorkable Duo.
    ReturnArtifactInstantSorcery: "returns artifact instant or sorcery card to hand" => "{who} returns an artifact, instant, or sorcery card from their graveyard to their hand";
    /// Mikey & Mona, Mutant Sitters.
    ReturnCreatureOrLand: "returns creature or land card to hand" => "{who} returns a creature or land card from their graveyard to their hand";
    /// Mikey & Mona, Mutant Sitters.
    TwoCountersOnTheirs: "puts two plus counters on a creature of theirs" => "{who} chooses a creature they control and puts two +1/+1 counters on it";
    /// Shadrix Silverquill.
    CounterOnEachOfTheirs: "puts a plus counter on each creature of theirs" => "{who} puts a +1/+1 counter on each creature they control";
    /// Casey & Raph, Hotheads.
    ExileTopPlayFree: "exiles top card and may play it free" => "{who} exiles the top card of their library. Until that player's next end step, they may play that card without paying its mana cost";
    /// Lotus Vale, Scorched Ruins. This and the next six stand in `as this
    /// enters:` and print as sentences of their own (`Procedure::instead`).
    EnterForTwoLands: "enters for two untapped lands" => "If {this} would enter, sacrifice two untapped lands instead. If you do, put {this} onto the battlefield. If you don't, put it into its owner's graveyard";
    /// Kjeldoran Outpost.
    EnterForPlains: "enters for a Plains" => "If {this} would enter, sacrifice a Plains instead. If you do, put {this} onto the battlefield. If you don't, put it into its owner's graveyard";
    /// Soldevi Excavations.
    EnterForIsland: "enters for an untapped Island" => "If {this} would enter, sacrifice an untapped Island instead. If you do, put {this} onto the battlefield. If you don't, put it into its owner's graveyard";
    /// Lake of the Dead.
    EnterForSwamp: "enters for a Swamp" => "If {this} would enter, sacrifice a Swamp instead. If you do, put {this} onto the battlefield. If you don't, put it into its owner's graveyard";
    /// Balduvian Trading Post.
    EnterForMountain: "enters for an untapped Mountain" => "If {this} would enter, sacrifice an untapped Mountain instead. If you do, put {this} onto the battlefield. If you don't, put it into its owner's graveyard";
    /// Heart of Yavimaya.
    EnterForForest: "enters for a Forest" => "If {this} would enter, sacrifice a Forest instead. If you do, put {this} onto the battlefield. If you don't, put it into its owner's graveyard";
    /// Mox Diamond.
    EnterForDiscardedLand: "enters for a discarded land" => "If {this} would enter, you may discard a land card instead. If you do, put {this} onto the battlefield. If you don't, put it into its owner's graveyard";
    /// Phyrexian Processor, as it enters: the amount is
    /// `CountExpr::NotedNumber`.
    PayAnyLife: "pay any life" => "pay any amount of life";
    /// Nameless Race, as it enters.
    PayLifeForWhite: "pay life up to their white" => "pay any amount of life. The amount you pay can't be more than the total number of white nontoken permanents your opponents control plus the total number of white cards in their graveyards";
    /// Wood Elemental, as it enters.
    SacrificeForests: "sacrifice untapped Forests" => "sacrifice any number of untapped Forests";
    /// Indominus Rex, Alpha, as it enters.
    DiscardForKeywords: "discard creatures for keyword counters" => "discard any number of creature cards. It enters with a flying counter on it if a card discarded this way has flying. The same is true for first strike, double strike, deathtouch, hexproof, haste, indestructible, lifelink, menace, reach, trample, and vigilance";
    /// Builder's Bane, once the artifacts are destroyed.
    DamagePerOwnArtifact: "damage for own destroyed artifacts" => "{this} deals damage to each player equal to the number of artifacts they controlled that were put into a graveyard this way";
    /// Incite Rebellion.
    DamagePerOwnCreature: "damage for own creatures" => "for each player, {this} deals damage to that player and each creature that player controls equal to the number of creatures they control";
    /// Spiteful Repossession.
    DamageForMoreLands: "damage for more lands" => "{this} deals damage to each opponent who controls more lands than you equal to the difference";
    /// Inquisition.
    DamageForWhiteInHand: "damage for white in hand" => "{who} reveals their hand. {this} deals damage to that player equal to the number of white cards in their hand";
    /// Reverse Polarity.
    TwiceArtifactDamage: "twice artifact damage as life" => "you gain X life, where X is twice the damage dealt to you so far this turn by artifacts";
    /// Tainted Specter.
    DiscardUnlessTopped: "discards unless a card on top" => "{who} discards a card unless they put a card from their hand on top of their library. If that player discards a card this way, {this} deals 1 damage to each creature and each player";
    /// Omen Machine.
    TopCardForced: "exiles top and plays it" => "{who} exiles the top card of their library. If it's a land card, the player puts it onto the battlefield. Otherwise, the player casts it without paying its mana cost if able";
    /// Brine Hag. The creatures that dealt it damage this turn.
    DamagersZeroTwo: "shrink damaging creatures" => "the base power and toughness of each creature that dealt damage to it this turn become 0/2";
    /// Giant Albatross.
    DestroyDamagersUnlessLife: "destroy damaging creatures unless life" => "for each creature that dealt damage to {this} this turn, destroy that creature unless its controller pays 2 life. A creature destroyed this way can't be regenerated";
    /// Curse of the Pierced Heart.
    OneToPlayerOrPlaneswalker: "one damage to player or planeswalker" => "{this} deals 1 damage to {who} or a planeswalker that player controls";
    /// Spirit-Sister's Call.
    SacrificeSharedReturn: "sacrifice sharing a type to return" => "you may sacrifice a permanent that shares a card type with the chosen card. If you do, return the chosen card from your graveyard to the battlefield and it gains \"If this permanent would leave the battlefield, exile it instead of putting it anywhere else.\"";
    /// Transcendent Dragon.
    CounterThenCast: "counter to exile then cast" => "counter {who}. If that spell is countered this way, exile it instead of putting it into its owner's graveyard, then you may cast it without paying its mana cost";
    /// Desertion.
    CounterAndTake: "counter and take" => "counter {who}. If an artifact or creature spell is countered this way, put that card onto the battlefield under your control instead of into its owner's graveyard";
    /// Gruesome Menagerie.
    ReturnOneTwoThree: "return one two three" => "choose a creature card with mana value 1 in your graveyard, then do the same for creature cards with mana value 2 and 3. Return those cards to the battlefield";
    /// Moratorium Stone.
    ExileEveryNamesake: "exiled with every namesake" => "exile {who}, all other cards from graveyards with the same name as that card, and all permanents with that name";
    /// Realmbreaker, the Invasion Tree: "their" is the targeted player's.
    TakeLandFromGraveyard: "take land from their graveyard" => "put a land card from their graveyard onto the battlefield tapped under your control. It gains \"If this land would leave the battlefield, exile it instead of putting it anywhere else.\"";
    /// Sphere of Annihilation.
    Annihilation: "exile this and all it can hold" => "exile {this}, all creatures and planeswalkers with mana value less than or equal to the number of void counters on it, and all creature and planeswalker cards in graveyards with mana value less than or equal to the number of void counters on it";
    /// Evolving Door.
    SearchOneMoreColor: "search one more color" => "count the colors of the sacrificed creature, then search your library for a creature card that's exactly that many colors plus one. Exile that card, then shuffle. You may cast the exiled card";
    /// Grim Reminder.
    SearchPunishCasters: "search punish casters" => "search your library for a nonland card and reveal it. Each opponent who cast a spell this turn with the same name as that card loses 6 life. Then shuffle";
    /// Thieves' Auction.
    ThievesAuction: "exile and draft permanents" => "exile all nontoken permanents. Starting with you, each player chooses one of the exiled cards and puts it onto the battlefield tapped under their control. Repeat this process until all cards exiled this way have been chosen";
    /// Invasion of Arcavios.
    SearchThreeZones: "search three zones" => "search your library, graveyard, and/or outside the game for an instant or sorcery card you own, reveal it, and put it into your hand. If you search your library this way, shuffle";
    /// Enslaved Horror.
    MayReturnCreatureCard: "may return a creature card" => "{who} may return a creature card from their graveyard to the battlefield";
    /// Mist of Stagnation.
    UntapPerGraveyardCard: "untaps per card in graveyard" => "{who} chooses a permanent for each card in their graveyard, then untaps those permanents";
    /// Reincarnation: its trigger's creature.
    ReturnForItsOwner: "return a creature card for its owner" => "return a creature card from its owner's graveyard to the battlefield under the control of that creature's owner";
    /// Gandalf, Westward Voyager.
    RevealTopsCopy: "opponents reveal tops copy that spell" => "each opponent reveals the top card of their library. If any of those cards shares a card type with that spell, copy that spell, you may choose new targets for the copy, and each opponent draws a card. Otherwise, you draw a card";
    /// Bone Dancer.
    TakeTopCreatureCard: "take their top creature card" => "put the top creature card of defending player's graveyard onto the battlefield under your control";
    /// Spellshift.
    RevealUntilCastsShuffles: "reveals until instant or sorcery casts shuffles" => "{who} reveals cards from the top of their library until they reveal an instant or sorcery card. That player may cast that card without paying its mana cost. Then the player shuffles";
    /// Talent of the Telepath: with spell mastery, two.
    CastFromTheirSeven: "cast from their top seven" => "{who} reveals the top seven cards of their library. You may cast an instant or sorcery spell from among them without paying its mana cost. Then that player puts the rest into their graveyard";
    /// Talent of the Telepath's second line: `CastFromTheirSeven` has
    /// already allowed for it, so there is nothing left to do.
    TwoFromTheirSeven: "two instead of one with mastery" => "if there are two or more instant and/or sorcery cards in your graveyard, you may cast up to two instant and/or sorcery spells from among the revealed cards instead of one";
    /// King Narfi's Betrayal, chapter I: the cards are linked to the Saga.
    ExileOneFromEach: "may exile one from each graveyard" => "you may exile a creature or planeswalker card from each graveyard";
    /// King Narfi's Betrayal, chapters II and III.
    CastExiledAnyColor: "cast exiled with this any color this turn" => "until end of turn, you may cast spells from among cards exiled with {this}, and you may spend mana as though it were mana of any color to cast those spells";
    /// Knowledge Pool: the triggering spell.
    PoolSpell: "exiles it to cast another" => "{who} exiles it. If the player does, they may cast a spell from among other cards exiled with {this} without paying its mana cost";
    /// Possibility Storm: the triggering spell.
    StormSpell: "exiles it to cast its like" => "{who} exiles it, then exiles cards from the top of their library until they exile a card that shares a card type with it. That player may cast that card without paying its mana cost. Then they put all cards exiled with {this} on the bottom of their library in a random order";
    /// Unpredictable Cyclone, instead of a draw: the card whose cycling
    /// ability is resolving.
    CastLikeCycled: "exile until like cycled then may cast" => "exile cards from the top of your library until you exile a card that shares a card type with the cycled card. You may cast that card without paying its mana cost. Then put the exiled cards that weren't cast this way on the bottom of your library in a random order";
    /// Quicksilver Fountain: the player whose upkeep it is chooses the land.
    FloodThatLand: "is flooded into Island" => "that player puts a flood counter on {who}. That land is an Island for as long as it has a flood counter on it";
    /// The same with its land type word changed (CR 612.1;
    /// `Procedure::with_land`).
    FloodIntoPlains: "is flooded into Plains" => "that player puts a flood counter on {who}. That land is a Plains for as long as it has a flood counter on it";
    FloodIntoSwamp: "is flooded into Swamp" => "that player puts a flood counter on {who}. That land is a Swamp for as long as it has a flood counter on it";
    FloodIntoMountain: "is flooded into Mountain" => "that player puts a flood counter on {who}. That land is a Mountain for as long as it has a flood counter on it";
    FloodIntoForest: "is flooded into Forest" => "that player puts a flood counter on {who}. That land is a Forest for as long as it has a flood counter on it";
    /// Quicksilver Fountain (`OneOffTrigger::AllLandsIslands`).
    DrainFloods: "drain the floods" => "remove all flood counters from them";
    /// The same once all lands are of the type its changed text names.
    DrainFloodsPlains: "drain the floods of Plains" => "remove all flood counters from them";
    DrainFloodsSwamps: "drain the floods of Swamps" => "remove all flood counters from them";
    DrainFloodsMountains: "drain the floods of Mountains" => "remove all flood counters from them";
    DrainFloodsForests: "drain the floods of Forests" => "remove all flood counters from them";
    /// Uvilda, Dean of Perfection.
    RefineFromHand: "refine from hand" => "you may exile an instant or sorcery card from your hand and put three refine counters on it. It gains \"At the beginning of your upkeep, if this card is exiled, remove a refine counter from it\" and \"When the last refine counter is removed from this card, if it's exiled, you may cast it. It costs {4} less to cast this way.\"";
    /// Nassari, Dean of Expression.
    CastOpponentsTops: "exile opponents' tops to cast" => "exile the top card of each opponent's library. Until end of turn, you may cast spells from among those exiled cards, and you may spend mana as though it were mana of any color to cast those spells";
    /// The abilities that gives the card (`Builtin::RefineUpkeep`,
    /// `Builtin::RefineCast`); they print nothing.
    RefineTurn: "refine turn" => "";
    RefinedCast: "refined cast" => "";
    /// Locke, Treasure Hunter, after a mill.
    CastOneMilled: "cast one of the milled this turn" => "until end of turn, you may cast a spell from among those cards";
    /// Candlekeep Inspiration.
    BaseSpellsYouOwn: "base size of your spent spells" => "until end of turn, creatures you control have base power and toughness X/X, where X is the number of cards you own in exile and in your graveyard that are instant cards, are sorcery cards, and/or have an Adventure";
    /// The Promise of Kahless: other than the creature just sacrificed.
    ReturnOtherWarriors: "return other Klingons and Warriors" => "return all other Klingon and Warrior creature cards from your graveyard to the battlefield";
    /// Eye of Doom.
    EachDoomCounter: "each puts doom counter" => "each player chooses a nonland permanent and puts a doom counter on it";
    /// Rakdos Augermage.
    DiscardsOfOthersChoice: "discards of each other's choice" => "reveal your hand and discard a card of {who}'s choice. Then that player reveals their hand and discards a card of your choice";
    /// Sphinx Ambassador.
    SearchThenTheyName: "search library then they name" => "search {who}'s library for a card, then that player chooses a card name. If you searched for a creature card that doesn't have that name, you may put it onto the battlefield under your control. Then that player shuffles";
    /// Burning of Xinye.
    EachDestroysFourLands: "each destroys four lands" => "you destroy four lands you control, then {who} destroys four lands they control";
    /// Kudzu.
    LandsControllerMovesAura: "land's controller moves this" => "that land's controller may attach {this} to a land of their choice";
    /// Sculpted Sunburst.
    ExileUnchosenCreatures: "creatures chosen by power exile the rest" => "choose a creature you control, then each opponent chooses a creature they control with equal or lesser power. If you chose a creature this way, exile each creature not chosen by any player this way";
    /// Nebuchadnezzar.
    RevealRandomDiscardNamed: "reveal X at random discard named" => "{who} reveals X cards at random from their hand. Then that player discards all cards with that name revealed this way";
    /// Wand of Ith.
    RandomDiscardUnlessLife: "reveal at random discard unless life" => "{who} reveals a card at random from their hand. If it's a land card, that player discards it unless they pay 1 life. If it isn't a land card, the player discards it unless they pay life equal to its mana value";
    /// Boreas Charger.
    PlainsForDifference: "search Plains for difference" => "choose an opponent who controls more lands than you. Search your library for a number of Plains cards equal to the difference, reveal those cards, put one of them onto the battlefield tapped and the rest into your hand, then shuffle";
    /// Demonic Hordes.
    TapAndLoseLandUnlessPaid: "tap and lose land unless paid" => "unless you pay {B}{B}{B}, tap {this} and sacrifice a land of an opponent's choice";
    /// Infectious Rage.
    RandomHost: "return attached at random" => "choose a creature at random {this} can enchant. Return this card to the battlefield attached to that creature";
    /// Necrotic Plague.
    ReturnAttachedToFoes: "its controller chooses return attached" => "its controller chooses {who}. Return this card from its owner's graveyard to the battlefield attached to that creature";
    /// Maddening Hex.
    CurseMovesOn: "attach to another opponent at random" => "attach {this} to another one of your opponents chosen at random";
    /// Split the Spoils.
    TwoPilesOpponentChooses: "exile in piles opponent chooses" => "exile {who} and separate them into two piles. An opponent chooses one of those piles. Put that pile into your hand and the other into your graveyard";
    /// Yusri, Fortune's Flame.
    FlipChosenNumber: "flip chosen number of coins" => "choose a number between 1 and 5. Flip that many coins. For each flip you win, draw a card. For each flip you lose, {this} deals 2 damage to you. If you won five flips this way, you may cast spells from your hand this turn without paying their mana costs";
    /// Chef's Kiss, after it gains control of the target spell.
    CopyThenReselectAtRandom: "copy then reselect at random" => "copy {who}, then reselect the targets at random for the spell and the copy. The new targets can't be you or a permanent you control";
    /// Infernal Denizen.
    OpponentMayTakeCreature: "tap and opponent may take creature" => "tap {this}, and an opponent may gain control of a creature you control of their choice for as long as {this} remains on the battlefield";
    /// Raiding Party.
    PlainsSparedByTapping: "Plains spared by tapping" => "each player may tap any number of untapped white creatures they control. For each creature tapped this way, that player chooses up to two Plains. Then destroy all Plains that weren't chosen this way by any player";
    /// Orzhov Advokist.
    EachMayCounterThenPeace: "each may counter then not attack you" => "each player may put two +1/+1 counters on a creature they control. If a player does, creatures that player controls can't attack you or planeswalkers you control until your next turn";
    /// Faramir, Prince of Ithilien, at the chosen player's end step.
    DrawUnlessAttacked: "draw if they didn't attack you" => "you draw a card if they didn't attack you that turn";
    /// Hand of Vecna: which of the two is chosen as the ability resolves,
    /// and X is fixed then (its rulings).
    EquippedOrVecna: "equipped creature or Vecna gets hand size" => "equipped creature or a creature you control named Vecna gets +X/+X until end of turn, where X is the number of cards in your hand";
    /// The Great Work, chapter III.
    CastFromAnyGraveyard: "cast instants and sorceries from any graveyard" => "until end of turn, you may cast instant and sorcery spells from any graveyard. If a spell cast this way would be put into a graveyard, exile it instead";
    /// Karn, Living Legacy.
    PayThenDig: "pay any mana then look at that many" => "pay any amount of mana. Look at that many cards from the top of your library, then put one of those cards into your hand and the rest on the bottom of your library in a random order";
    /// Baral and Kari Zev.
    CastLesserSharingType: "cast lesser spell sharing type from hand" => "you may cast a spell with lesser mana value that shares a card type with it from your hand without paying its mana cost";
    /// Gix, Yawgmoth Praetor.
    PlayExiledFree: "play lands and cast exiled free" => "you may play lands and cast spells from among cards exiled this way without paying their mana costs";
    /// Ziatora's Envoy.
    PlayTopWithinDamage: "play top card within damage or take it" => "look at the top card of your library. You may play a land from the top of your library or cast a spell with mana value less than or equal to the damage dealt from the top of your library without paying its mana cost. If you don't, put that card into your hand";
    /// Research.
    ShuffleInOutside: "shuffle in up to four from outside" => "shuffle up to four cards you own from outside the game into your library";
    /// Finale of Promise: the spells the resolution has cast, copied once
    /// they are on the stack.
    CopyThoseTwice: "copy each cast this way twice" => "copy each of those spells twice. You may choose new targets for the copies";
    /// Endless Whispers, at the next end step.
    TakesThisCard: "puts this card onto battlefield" => "{who} puts this card from its owner's graveyard onto the battlefield under their control";
    /// Detection Tower.
    ExposeOpponents: "opponents lose hexproof to you" => "until end of turn, your opponents and creatures your opponents control with hexproof can be the targets of spells and abilities you control as though they didn't have hexproof";
    /// Devastating Mastery.
    OpponentReturnsTwo: "opponent returns up to two" => "an opponent chooses up to two nonland permanents they control and returns them to their owner's hand";
    /// Dust of Moments, its first mode.
    TwoTimeCountersOff: "two time counters off everything" => "remove two time counters from each permanent and each suspended card";
    /// Dust of Moments, its second mode.
    TwoTimeCountersOn: "two time counters on everything timed" => "put two time counters on each permanent with a time counter on it and each suspended card";
    /// Etched Slith: a permanent, or an opponent.
    MayRemoveCounter: "may lose a counter" => "you may remove a counter from {who}";
    /// Triton Tactics, at end of combat.
    UntapThoseCreatures: "untapped by name" => "untap those creatures";
    TapThoseItBlocked: "freeze creatures they blocked" => "tap each creature that was blocked by one of those creatures this turn and it doesn't untap during its controller's next untap step";
    /// Vaevictis Asmadi, the Dire: the permanents chosen.
    SacrificeForTopCard: "sacrificed for top cards" => "those players sacrifice those permanents. Each player who sacrificed a permanent this way reveals the top card of their library, then puts it onto the battlefield if it's a permanent card";
    /// Moraug, Fury of Akoum: `at beginning of that combat` may follow.
    CombatAfterMain: "combat after this main phase" => "if it's your main phase, there's an additional combat phase after this phase";
    /// Shape of the Wiitigo.
    CounterIfFought: "counter if it fought else one off" => "put a +1/+1 counter on enchanted creature if it attacked or blocked since your last upkeep. Otherwise, remove a +1/+1 counter from it";
    /// Alexios, Deimos of Kosmos.
    PassesAlong: "takes this untapped with a counter" => "{who} gains control of {this}, untaps it, and puts a +1/+1 counter on it. It gains haste until end of turn";
    /// Éowyn, Fearless Knight, after the exile: the colors the first target
    /// last had on the battlefield.
    LegendsProtected: "legends protected from its colors" => "legendary creatures you control gain protection from each of that creature's colors until end of turn";
    /// Sengir Nosferatu's token.
    ReturnExiledNosferatu: "return exiled Nosferatu" => "return an exiled card named Sengir Nosferatu to the battlefield under its owner's control";
    /// Balduvian Warlord.
    BlocksAnother: "blocks another instead" => "remove {who} from combat. Creatures it was blocking that hadn't become blocked by another creature this combat become unblocked, then it blocks an attacking creature of your choice";
    /// Auspicious Starrix.
    ExilePermanentsPerMutation: "exile until permanents per mutation" => "exile cards from the top of your library until you exile X permanent cards, where X is the number of times this creature has mutated. Put those permanent cards onto the battlefield";
    /// Illuna, Apex of Wishes.
    ExileUntilNonlandPermanent: "exile until nonland permanent" => "exile cards from the top of your library until you exile a nonland permanent card. Put that card onto the battlefield or into your hand";
    /// Guild Feud.
    GuildFeud: "guild feud" => "{who} reveals the top three cards of their library, may put a creature card from among them onto the battlefield, then puts the rest into their graveyard. You do the same with the top three cards of your library. If two creatures are put onto the battlefield this way, those creatures fight each other";
    /// Mirror-Mad Phantasm.
    OwnerShufflesFindsName: "owner shuffles and finds its name" => "this creature's owner shuffles it into their library. If that player does, they reveal cards from the top of that library until a card named Mirror-Mad Phantasm is revealed. The player puts that card onto the battlefield and all other cards revealed this way into their graveyard";
    /// Nashi, Moon Sage's Scion.
    ExileTopsPlayOne: "exile tops play one for life" => "exile the top card of each player's library. Until end of turn, you may play one of those cards. If you cast a spell this way, pay life equal to its mana value rather than paying its mana cost";
    /// Evelyn, the Covetous: each card is noted as exiled by an ability its
    /// controller controlled (`GameState::exiled_by`).
    ExileTopsCollected: "exile tops with collection counters" => "exile the top card of each player's library with a collection counter on it";
    /// Idol of Endurance.
    ExileCheapCreaturesUntil: "exile cheap creature cards until this leaves" => "exile all creature cards with mana value 3 or less from your graveyard until this artifact leaves the battlefield";
    /// Idol of Endurance.
    CastExiledCreatureFree: "cast one exiled creature free this turn" => "until end of turn, you may cast a creature spell from among cards exiled with this artifact without paying its mana cost";
    /// The Dragon-Kami Reborn.
    HatchOneOfThree: "hatch one of top three" => "look at the top three cards of your library. Exile one of them face down with a hatching counter on it, then put the rest on the bottom of your library in any order";
    /// Thought Prison.
    PrisonImprint: "reveal hand imprint nonland" => "you may have {who} reveal their hand. If you do, choose a nonland card from it and exile that card";
    /// Altaïr Ibn-La'Ahad: `who` is the targeted card, if any.
    MemoryTokens: "exile with memory counter then token copies" => "exile {who} with a memory counter on it. Then for each creature card you own in exile with a memory counter on it, create a tapped and attacking token that's a copy of it";
    /// Resplendent Marshal: `who` is the exiled card.
    CountersOnKin: "counters on those sharing exiled type" => "put a +1/+1 counter on each creature you control other than this creature that shares a creature type with the exiled card";
    /// Search the City.
    SearchTheCity: "take namesake from the city" => "you may put one of those cards with that name into its owner's hand. Then if there are no cards exiled with this enchantment, sacrifice it. If you do, take an extra turn after this one";
    /// Godsend.
    ExileOneOpposing: "may exile one of those creatures" => "you may exile one of those creatures";
    /// Teferi, Who Slows the Sunset: about the chosen targets.
    UntapYoursTapTheirs: "untap yours tap theirs" => "untap the chosen permanents you control. Tap the chosen permanents you don't control";
    /// Pandemonium: `who` is the target.
    PowerDamageByItsController: "power damage by its controller" => "that creature's controller may have it deal damage equal to its power to {who}";
    /// Plague of Vermin.
    EachPaysLifeInTurns: "each pays life in turns" => "starting with you, each player may pay any amount of life. Repeat this process until no one pays life";
    /// Long List of the Ents.
    NoteCreatureType: "note a creature type" => "note a creature type that hasn't been noted for this Saga";
    /// Aragorn, Company Leader: the trigger's amount is the set of kinds
    /// (`GameState::counter_kinds`); `who` is the target.
    ThoseCounterKindsOn: "each of those counter kinds" => "put one of each of those kinds of counters on {who}";
    /// Rescue from the Underworld: in a delayed trigger about the targeted
    /// card (its amount names `GameState::remembered_exiles`).
    ReturnBothUnderYou: "return it and the sacrificed card" => "return that card and the sacrificed card to the battlefield under your control";
    /// Shah of Naar Isle.
    MayDrawUpToThree: "may draw up to three" => "{who} may draw up to three cards";
    /// Creepy Puppeteer: the trigger's object is the other attacker.
    OtherBecomesFourThree: "other attacker may become four three" => "you may have that creature's base power and toughness become 4/3 until end of turn";
    /// Elemental Resonance (CR 106.8 to 106.11).
    AddEnchantedCost: "add enchanted permanent's mana cost" => "add mana equal to enchanted permanent's mana cost";
    /// Yidaro, Wandering Monster (`GameState::cycled_this_game`).
    FourthCycleReturns: "shuffle this in or return it cycled four times" => "shuffle it into your library from your graveyard. If you've cycled a card named Yidaro, Wandering Monster four or more times this game, put it onto the battlefield from your graveyard instead";
    /// Inferno of the Star Mounts: a `when you do` after it triggers only
    /// if the power became 20.
    BoostTowardTwenty: "boost toward twenty" => "{this} gets +1/+0 until end of turn";
    /// Jhoira's Timebug: `who` is the target.
    TimeCounterEitherWay: "time counter off or on" => "if that permanent or card has a time counter on it, you may remove a time counter from it or put another time counter on it";
    /// Omnath, Locus of All.
    TopCardForThreeMana: "top card revealed for three mana" => "look at the top card of your library. You may reveal that card if it has three or more colored mana symbols in its mana cost. If you do, add three mana in any combination of its colors and put it into your hand. If you don't reveal it, put it into your hand";
    /// The Animus.
    ExileWithMemory: "exile with memory counter" => "exile {who} with a memory counter on it";
    /// Giant Oyster: the compiler adds what it does
    /// (`compile/one_card.rs`).
    HoldAndWither: "hold and wither while tapped" => "for as long as {this} remains tapped, {who} doesn't untap during its controller's untap step, and at the beginning of each of your draw steps, put a -1/-1 counter on that creature. When {this} leaves the battlefield or becomes untapped, remove all -1/-1 counters from the creature";
    /// Cosima, God of the Voyage: the compiler adds the ability it gains
    /// (`compile/one_card.rs`).
    SetSail: "may exile this to voyage" => "you may exile {this}. If you do, it gains \"Whenever a land you control enters, if {this} is exiled, you may put a voyage counter on it. If you don't, return {this} to the battlefield with X +1/+1 counters on it and draw X cards, where X is the number of voyage counters on it.\"";
    /// The ability Cosima gains in exile.
    Voyage: "note voyage" => "";
    /// The Omenkeel.
    PlayThoseLands: "play lands among those cards" => "you may play lands from among those cards for as long as they remain exiled";
    /// Ria Ivor, Bane of Bladehold: a shield the compiler makes
    /// (`compile/one_card.rs`).
    MitesForDamage: "next combat damage to players becomes mites" => "the next time {who} would deal combat damage to one or more players this combat, prevent that damage. If damage is prevented this way, create that many 1/1 colorless Phyrexian Mite artifact creature tokens with toxic 1 and \"This token can't block.\"";
    /// Apple of Eden, Isu Relic: the compiler adds its two delayed
    /// triggers (`compile/one_card.rs`).
    BorrowHand: "borrow hand this turn" => "look at {who}'s hand and exile those cards face down. You may play those cards this turn, and mana of any type can be spent to cast them. Until end of turn, whenever you play a land or cast a spell this way, its owner draws a card. At the beginning of the next end step, return the exiled cards to their owner's hand";
    /// The first of the Apple's delayed triggers.
    PlayedOwnerDraws: "note played owner draws" => "";
    /// The second.
    ReturnBorrowed: "note return borrowed" => "";
    /// Sen Triplets (`OneOffLists::shared_hands`).
    ShareHand: "share hand this turn" => "this turn, that player can't cast spells or activate abilities and plays with their hand revealed. You may play lands and cast spells from that player's hand this turn";
}

impl Procedure {
    /// What an `as this enters:` procedure that replaces the entering asks
    /// for (`EnterPrice`): it doesn't enter unless that is given.
    pub const fn instead(self) -> Option<EnterPrice> {
        match self {
            Procedure::EnterForTwoLands => Some(EnterPrice::Sacrifice {
                n: 2,
                untapped: true,
                kind: None,
            }),
            Procedure::EnterForPlains => Some(EnterPrice::Sacrifice {
                n: 1,
                untapped: false,
                kind: Some("Plains"),
            }),
            Procedure::EnterForIsland => Some(EnterPrice::Sacrifice {
                n: 1,
                untapped: true,
                kind: Some("Island"),
            }),
            Procedure::EnterForSwamp => Some(EnterPrice::Sacrifice {
                n: 1,
                untapped: false,
                kind: Some("Swamp"),
            }),
            Procedure::EnterForMountain => Some(EnterPrice::Sacrifice {
                n: 1,
                untapped: true,
                kind: Some("Mountain"),
            }),
            Procedure::EnterForForest => Some(EnterPrice::Sacrifice {
                n: 1,
                untapped: false,
                kind: Some("Forest"),
            }),
            Procedure::EnterForDiscardedLand => Some(EnterPrice::DiscardLand),
            _ => None,
        }
    }
}

/// `Procedure::instead`.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum EnterPrice {
    /// `n` lands, of the basic land type `kind` if there is one.
    Sacrifice {
        n: usize,
        untapped: bool,
        kind: Option<&'static str>,
    },
    /// A land card, if the player wants to.
    DiscardLand,
}

impl Procedure {
    /// What a delayed trigger with this one effect prints after its time
    /// phrase.
    #[must_use]
    pub const fn tail(self) -> &'static str {
        match self {
            Procedure::HalfCounteredCopy => {
                ". The token enters with half that many +1/+1 counters on it, rounded down"
            }
            Procedure::ThreeMoreThen => {
                " step unless that player or that planeswalker's controller pays {U} before that step"
            }
            Procedure::LosesTwoThen => " unless they pay {2} before that step",
            _ => "",
        }
    }

    /// The cost the player its delayed trigger is about may pay before then
    /// to stop it, a special action.
    #[must_use]
    pub const fn stopped_by(self) -> Option<&'static str> {
        match self {
            Procedure::ThreeMoreThen => Some("{U}"),
            Procedure::LosesTwoThen => Some("{2}"),
            _ => None,
        }
    }
}

/// Procedures that are the same but for the basic land type they name, by
/// its color's place in `Color::ALL`.
const BY_LAND: [[Procedure; 5]; 2] = [
    [
        Procedure::FloodIntoPlains,
        Procedure::FloodThatLand,
        Procedure::FloodIntoSwamp,
        Procedure::FloodIntoMountain,
        Procedure::FloodIntoForest,
    ],
    [
        Procedure::DrainFloodsPlains,
        Procedure::DrainFloods,
        Procedure::DrainFloodsSwamps,
        Procedure::DrainFloodsMountains,
        Procedure::DrainFloodsForests,
    ],
];

impl Procedure {
    /// The basic land type a text-changing effect can replace in it (CR
    /// 612.1), by its color.
    #[must_use]
    pub fn land(self) -> Option<Color> {
        BY_LAND.iter().find_map(|row| land_in(row, self))
    }

    /// The same naming the land type of `to`.
    #[must_use]
    pub fn with_land(self, to: Color) -> Self {
        with_land_in(&BY_LAND, self, to)
    }
}
