//! Questions about players and who is attacking whom that a few cards ask,
//! each a line of a table: the card language's words and the Oracle text
//! (`CountExpr::Seat`, `StaticCondition::Seat`, `TriggerSpec::Seat`).
//!
//! The answers are in `engine/seats.rs`. The game has no commanders (CR
//! 903.3), so what counts or asks about one is 0 or false.

use serde::{Deserialize, Serialize};

macro_rules! seats {
    ($(#[$outer:meta])* $table:ident; $($(#[$doc:meta])* $name:ident: $words:literal => $($text:literal),+;)*) => {
        $(#[$outer])*
        #[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
        pub enum $table {
            $($(#[$doc])* $name,)*
        }

        impl $table {
            pub const ALL: &'static [$table] = &[$($table::$name),*];

            /// The card language's words.
            pub const fn words(self) -> &'static str {
                match self {
                    $($table::$name => $words,)*
                }
            }

            /// The Oracle text.
            pub const fn text(self) -> &'static [&'static str] {
                match self {
                    $($table::$name => &[$($text),+],)*
                }
            }
        }
    };
}

seats! {
    /// A number: the text as "for each ...", then as a number ("X is ...").
    SeatCount;
    /// Korok, Liberated Rage; judged by players, not planeswalkers (CR
    /// 508.1b).
    AttackedThisTurn: "opponents attacked this turn" => "for each opponent you attacked this turn", "the number of opponents you attacked this turn";
    /// Rose, Cutthroat Raider: the same, at end of combat.
    Attacked: "opponents you attacked" => "for each opponent you attacked", "the number of opponents you attacked";
    /// Custodi Soulcaller.
    AttackedThisCombat: "players attacked this combat" => "for each player you attacked this combat", "the number of players you attacked this combat";
    /// Pack Attack, Apothecary White: by anyone, in the current combat.
    BeingAttacked: "players being attacked" => "for each player being attacked", "the number of players being attacked";
    /// Heidegger, Shinra Executive.
    MoreCreatures: "opponents with more creatures" => "for each opponent who controls more creatures than you", "the number of opponents who control more creatures than you";
    /// Wolfcaller's Howl.
    HandFour: "opponents with 4 or more cards in hand" => "for each opponent with four or more cards in hand", "the number of your opponents with four or more cards in hand";
    /// Delightful Discovery.
    OpponentsSpells: "spells opponents cast this turn" => "for each spell your opponents have cast this turn", "the number of spells your opponents have cast this turn";
    /// Jyoti, Moag Ancient.
    CommanderCasts: "times cast your commander" => "for each time you've cast your commander from the command zone this game", "the number of times you've cast your commander from the command zone this game";
    /// Jirina Kudro.
    ACommanderCasts: "times cast a commander" => "for each time you've cast a commander from the command zone this game", "the number of times you've cast a commander from the command zone this game";
    /// Cloudkill.
    CommanderManaValue: "greatest mana value of a commander you own" => "", "the greatest mana value of a commander you own on the battlefield or in the command zone";
    /// Cactus Preserve.
    CommandersManaValue: "greatest mana value among your commanders" => "", "the greatest mana value among your commanders";
}

seats! {
    /// A condition: the text after "if", "as long as" or "unless".
    SeatCond;
    /// Bountiful Promenade.
    TwoOpponents: "you have 2 or more opponents" => "you have two or more opponents";
    /// Nemesis Phoenix.
    AttackingTwo: "you're attacking 2 or more opponents" => "you're attacking two or more opponents";
    /// Loyal Drake.
    YourCommander: "you control your commander" => "you control your commander";
    /// Mad Dog, at the end of its controller's turn.
    IdleHere: "this didn't attack or enter this turn" => "this creature didn't attack or come under your control this turn";
    /// Of the player the triggering creature attacked (Sword Coast Sailor).
    NoneRicher: "no opponent has more life than that player" => "no opponent has more life than that player";
    /// Of the player the triggering creature attacks (Jin Sakai, Ghost of
    /// Tsushima).
    NoOtherAttackers: "no other creatures are attacking that player" => "no other creatures are attacking that player";
}

seats! {
    /// Players attacking and attacked (CR 508.1): the text of the event.
    /// Each triggers once for a declaration of attackers, or once for each
    /// player attacked where the attacked player is named by the event.
    SeatTrigger;
    /// Horizon Explorer: "that player" is the one attacked.
    YouAttackPlayer: "you attack a player" => "whenever you attack a player";
    /// Archnemesis: "that player" is the one attacked.
    YouAttackEnchanted: "you attack enchanted player" => "whenever you attack enchanted player";
    /// Archnemesis, Mirkwood Trapper: "that player" is the attacker.
    AttacksYou: "a player attacks you" => "whenever a player attacks you";
    /// Lulu, Stern Guardian: "that player" is the attacker.
    OpponentAttacksYou: "an opponent attacks you" => "whenever an opponent attacks you";
    /// Cunning Rhetoric: once for the declaration; "that player" is the
    /// attacker.
    OpponentAttacksYouOrWalkers: "an opponent attacks you andor planeswalkers you control" => "whenever an opponent attacks you and/or one or more planeswalkers you control";
    /// Curse of Chaos: "that player" is the attacker.
    AttacksEnchanted: "a player attacks enchanted player with one or more creatures" => "whenever a player attacks enchanted player with one or more creatures";
    /// Curse of Verbosity: "that player" is the one attacked.
    EnchantedAttacked: "enchanted player is attacked" => "whenever enchanted player is attacked";
    /// Combat Calligrapher: "that player" is the one attacked.
    AttacksYourOpponent: "a player attacks one of your opponents" => "whenever a player attacks one of your opponents";
    /// Mirkwood Trapper: "that player" is the attacker. No creature starts
    /// attacking you between the event and the resolution, so the
    /// intervening "if" (CR 603.4) is judged once.
    AttacksNotYou: "a player attacks if not attacking you" => "whenever a player attacks, if they aren't attacking you";
    /// Norn's Decree: "that player" is the attacker.
    AttacksPoisoned: "a player attacks if any attacked are poisoned" => "whenever a player attacks, if one or more players being attacked are poisoned";
    /// Suppressor Skyguard: "that player" is the attacker.
    AttacksYouNotAnother: "a player attacks you but not another opponent" => "whenever a player attacks you, if that player has another opponent who isn't being attacked";
    /// Jocasta, Automaton Avenger, from the graveyard: never.
    WithCommander: "you attack with your commander" => "whenever you attack with your commander";
}
