//! Cost parts one or two cards print (`Cost::part`): each a line of the
//! table below, the words the card language has for it after `part` and its
//! Oracle text (`{this}`: the ability's source). Whether one can be paid
//! and paying it are in `engine/casting/cost_parts.rs`.

use serde::{Deserialize, Serialize};

macro_rules! cost_parts {
    ($($(#[$doc:meta])* $name:ident: $words:literal => $text:literal;)*) => {
        /// A part of a cost that few cards ask for (CR 118, 601.2h, 602.2b).
        #[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
        pub enum CostPart {
            $($(#[$doc])* $name,)*
        }

        impl CostPart {
            pub const ALL: &'static [CostPart] = &[$(CostPart::$name),*];

            /// The card language's words, after `part`.
            pub const fn words(self) -> &'static str {
                match self {
                    $(CostPart::$name => $words,)*
                }
            }

            /// The Oracle text, capitalized as an ability's cost.
            pub const fn text(self) -> &'static str {
                match self {
                    $(CostPart::$name => $text,)*
                }
            }
        }
    };
}

cost_parts! {
    /// Void Maw, Jester's Scepter.
    ExiledCard: "exiled card to graveyard" => "Put a card exiled with {this} into its owner's graveyard";
    /// Shelob, Dread Weaver.
    ExiledCreatureCard: "exiled creature card to graveyard" => "Put a creature card exiled with {this} into its owner's graveyard";
    /// Illuminated Folio.
    RevealSharedColor: "reveal two sharing color" => "Reveal two cards from your hand that share a color";
    /// Weight of Conscience.
    TapSharedType: "tap two sharing creature type" => "Tap two untapped creatures you control that share a creature type";
    /// Battlefield Scrounger.
    BottomThree: "three graveyard cards to bottom" => "Put three cards from your graveyard on the bottom of your library";
    /// Jötun Grunt.
    BottomTwoOfOne: "two cards of one graveyard to bottom" => "Put two cards from a single graveyard on the bottom of their owner's library";
    /// Night Soil.
    ExileTwoOfOne: "exile two creature cards of one graveyard" => "Exile two creature cards from a single graveyard";
    /// Tornado.
    LifePerVelocity: "pay 3 life per velocity counter" => "Pay 3 life for each velocity counter on {this}";
    /// Nivmagus Elemental.
    ExileOwnSpell: "exile own instant or sorcery spell" => "Exile an instant or sorcery spell you control";
    /// The Capitoline Triad.
    ExileHistoric: "exile historic cards worth 30" => "Exile any number of historic cards from your graveyard with total mana value 30 or greater";
    /// Mechtitan Core: the cards are linked to the source (CR 607.2a).
    ExileMechtitan: "exile this and four others" => "Exile {this} and four other artifact creatures and/or Vehicles you control";
    /// Emrakul's Evangel.
    SacrificeNonEldrazi: "sacrifice this and any non-Eldrazi" => "Sacrifice {this} and any number of other non-Eldrazi creatures";
    /// Baba Lysaga, Night Witch.
    SacrificeUpToThree: "sacrifice up to three permanents" => "Sacrifice up to three permanents";
    /// Dusk Mangler.
    CreatureCardOrLife: "sacrifice creature or discard or pay 4 life" => "Sacrifice a creature, discard a card, or pay 4 life";
    /// Tidal Control.
    LifeOrMana: "pay 2 life or {2}" => "Pay 2 life or {2}";
    /// Foil.
    DiscardIslandAndOther: "discard Island and another card" => "Discard an Island card and another card";
    /// Rakdos Riteknife: chosen as the cost is paid, as the activation's
    /// own choice carries the granter.
    SacrificeCreature: "sacrifice creature chosen when paying" => "Sacrifice a creature";
    /// Sandstone Deadfall.
    SacrificeTwoLands: "sacrifice two lands and this" => "Sacrifice two lands and {this}";
    /// Urborg Panther.
    SacrificeNightstalkers: "sacrifice Feral Shadow Breathstealer and this" => "Sacrifice a creature named Feral Shadow, a creature named Breathstealer, and {this}";
    /// Roar of Jukai's splice cost.
    OpponentGainsFive: "opponent gains 5 life" => "An opponent gains 5 life";
    /// Tectonic Split.
    SacrificeHalfLands: "sacrifice half your lands" => "Sacrifice half the lands you control, rounded up";
    /// Ion Storm: which permanent, and which kind if it has both, chosen
    /// as the cost is paid.
    PlusOrCharge: "plus one or charge counter from permanent" => "Remove a +1/+1 counter or a charge counter from a permanent you control";
    /// Hankyu: the counters are on the Equipment granting the ability, and
    /// the number removed is the ability's X.
    AimCounters: "remove all aim counters from granter" => "Remove all aim counters from Hankyu";
    /// The Book of Vile Darkness.
    ExileVecnas: "exile this Eye and Hand of Vecna" => "Exile {this} and artifacts you control named Eye of Vecna and Hand of Vecna";
    /// Sasaya, Orochi Ascendant: the hand stays revealed until the ability
    /// has resolved, which any number of cards does (its ruling).
    RevealHand: "reveal hand" => "Reveal your hand";
    /// Hand of Vecna's equip.
    LifePerHandCard: "pay 1 life per card in hand" => "Pay 1 life for each card in your hand";
    /// Heart of Kiran's other crew cost.
    PlaneswalkerLoyalty: "loyalty counter from planeswalker" => "Remove a loyalty counter from a planeswalker you control";
    /// Light Up the Night's flashback: X is the spell's, at least 1.
    LoyaltyX: "remove X loyalty counters from planeswalkers" => "Remove X loyalty counters from among planeswalkers you control";
    /// Back from the Brink: X in the mana cost is 0, and a card without
    /// one can't be paid for (CR 107.3b, 118.6).
    ExileAndPay: "exile creature card from graveyard paying its mana cost" => "Exile a creature card from your graveyard and pay its mana cost";
}
