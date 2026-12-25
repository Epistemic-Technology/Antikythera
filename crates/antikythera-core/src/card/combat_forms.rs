//! Combat forms one or two cards print: trigger events
//! (`TriggerSpec::Combat`), each a line of the table below with the card
//! language's words for it (after `whenever`) and its Oracle text.
//! `{this}` in a text is the source. What each matches is
//! `GameState::combat_trigger` in `engine/triggers.rs`.

use serde::{Deserialize, Serialize};

macro_rules! combat_triggers {
    ($($(#[$doc:meta])* $name:ident: $words:literal => $text:literal;)*) => {
        /// A combat event only a card or two triggers on.
        #[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
        pub enum CombatTrigger {
            $($(#[$doc])* $name,)*
        }

        impl CombatTrigger {
            pub const ALL: &'static [CombatTrigger] = &[$(CombatTrigger::$name),*];

            /// The card language's words, after `when` or `whenever`.
            pub const fn words(self) -> &'static str {
                match self {
                    $(CombatTrigger::$name => $words,)*
                }
            }

            /// The Oracle text after "when" or "whenever".
            pub const fn text(self) -> &'static str {
                match self {
                    $(CombatTrigger::$name => $text,)*
                }
            }
        }
    };
}

combat_triggers! {
    /// Hezrou (CR 509.3c), once for each declaration of blockers.
    GroupBlocked: "one or more creatures you control become blocked" => "one or more creatures you control become blocked";
    /// Neyith of the Dire Hunt (CR 509.3c, 701.14).
    GroupFightsOrBlocked: "one or more creatures you control fight or become blocked" => "one or more creatures you control fight or become blocked";
    /// Coveted Jewel (CR 509.1h): the attacking player is "that player".
    GroupUnblocked: "one or more creatures an opponent controls attack you and aren't blocked" => "one or more creatures an opponent controls attack you and aren't blocked";
    /// Vengeful Pharaoh: once for you and once for each planeswalker dealt
    /// damage at once (its rulings), whoever controls the creatures.
    DamageToYouOrPlaneswalker: "combat damage is dealt to you or a planeswalker you control" => "combat damage is dealt to you or a planeswalker you control";
    /// Witch-king of Angmar.
    GroupDamagesYou: "one or more creatures deal combat damage to you" => "one or more creatures deal combat damage to you";
    /// Zurgo and Ojutai: once for each player or battle (its rulings).
    DragonsDamage: "one or more dragons you control deal combat damage to a player or battle" => "one or more Dragons you control deal combat damage to a player or battle";
    /// Smaug the Impenetrable: once for the damage dealt at once.
    NoncombatDamageToThis: "this is dealt noncombat damage" => "{this} is dealt noncombat damage";
    /// Raphael, Tag Team Tough.
    FirstCombatDamage: "this deals combat damage to a player for the first time each turn" => "{this} deals combat damage to a player for the first time each turn";
    /// Arni Metalbrow (CR 508.4: a creature put onto the battlefield
    /// attacking never "attacks").
    AttacksOrEntersAttacking: "creature you control attacks or enters attacking" => "a creature you control attacks or enters attacking";
    /// Portal Mage, Portal Manipulator, Windshaper Planetar.
    EntersDuringAttackers: "this enters during declare attackers" => "{this} enters during the declare attackers step";
}

impl CombatTrigger {
    /// Triggers once for everything that happens at once (CR 603.2c).
    pub const fn batched(self) -> bool {
        matches!(
            self,
            CombatTrigger::GroupBlocked
                | CombatTrigger::GroupFightsOrBlocked
                | CombatTrigger::GroupUnblocked
                | CombatTrigger::GroupDamagesYou
        )
    }

    /// About all the damage dealt at once to its object or player.
    pub const fn per_damage(self) -> bool {
        matches!(
            self,
            CombatTrigger::DamageToYouOrPlaneswalker
                | CombatTrigger::NoncombatDamageToThis
                | CombatTrigger::FirstCombatDamage
        )
    }

    /// Once for each player (or battle) dealt damage at once, keeping the
    /// creatures that dealt it ("one of those Dragons").
    pub const fn per_player(self) -> bool {
        matches!(self, CombatTrigger::DragonsDamage)
    }

    /// Its event has an object, for "it" and "that creature".
    pub const fn has_object(self) -> bool {
        matches!(
            self,
            CombatTrigger::NoncombatDamageToThis
                | CombatTrigger::FirstCombatDamage
                | CombatTrigger::AttacksOrEntersAttacking
                | CombatTrigger::EntersDuringAttackers
        )
    }

    /// The events it looks at (`TriggerSpec::watch_mask`).
    pub const fn watch(self) -> u32 {
        use super::{WATCH_ACT, WATCH_ATTACK, WATCH_BLOCK, WATCH_DAMAGE, WATCH_ZONE_CHANGE};
        match self {
            CombatTrigger::GroupBlocked | CombatTrigger::GroupUnblocked => WATCH_BLOCK,
            CombatTrigger::GroupFightsOrBlocked => WATCH_BLOCK | WATCH_ACT,
            CombatTrigger::DamageToYouOrPlaneswalker
            | CombatTrigger::GroupDamagesYou
            | CombatTrigger::DragonsDamage
            | CombatTrigger::NoncombatDamageToThis
            | CombatTrigger::FirstCombatDamage => WATCH_DAMAGE,
            CombatTrigger::AttacksOrEntersAttacking => WATCH_ATTACK | WATCH_ACT,
            CombatTrigger::EntersDuringAttackers => WATCH_ZONE_CHANGE,
        }
    }
}

impl super::AttackRequirement {
    pub const ALL: &'static [super::AttackRequirement] = &[
        super::AttackRequirement::EnchantedController,
        super::AttackRequirement::AtLeastOneYou,
        super::AttackRequirement::AtLeastOne,
        super::AttackRequirement::OpponentsAllAttack,
        super::AttackRequirement::ThisAlsoAttacks,
        super::AttackRequirement::YoursAttackWithThis,
    ];

    /// The card language's words, after `requirement`.
    pub const fn words(self) -> &'static str {
        match self {
            Self::EnchantedController => "all creatures attack enchanted controller",
            Self::AtLeastOneYou => "each opponent attacks you with at least one creature",
            Self::AtLeastOne => "each opponent attacks with at least one creature",
            Self::OpponentsAllAttack => {
                "if creature an opponent controls attacks all of theirs attack"
            }
            Self::ThisAlsoAttacks => "if creature you control attacks this attacks",
            Self::YoursAttackWithThis => "if this attacks all creatures you control attack",
        }
    }

    /// The Oracle text; `{this}` is the source.
    pub const fn text(self) -> &'static str {
        match self {
            Self::EnchantedController => {
                "All creatures attack enchanted creature's controller each combat if able."
            }
            Self::AtLeastOneYou => {
                "Each opponent must attack you or a planeswalker you control with at least one creature each combat if able."
            }
            Self::AtLeastOne => {
                "Each opponent must attack with at least one creature each combat if able."
            }
            Self::OpponentsAllAttack => {
                "If a creature an opponent controls attacks, all creatures that opponent controls attack if able."
            }
            Self::ThisAlsoAttacks => {
                "If a creature you control attacks, {this} also attacks if able."
            }
            Self::YoursAttackWithThis => {
                "If {this} attacks, all creatures you control attack if able."
            }
        }
    }
}
