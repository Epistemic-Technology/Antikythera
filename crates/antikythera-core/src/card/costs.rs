//! Costs (CR 118): what an activated ability or a spell's additional or
//! alternative cost asks for (`Cost` and its parts, `AltCost`, `ModeCost`,
//! `UnlessCost`), a card's permission to be cast from its graveyard for a
//! cost (`GraveyardCast`), what changes a cost (`CostChange`, `SelfCost`,
//! `ActivationReduction`) and the costs to attack or block (`CombatTax`).
//! What restricted mana may be spent on (`ManaRestriction`, `SpendWays`)
//! stays in `card.rs`, as do the amounts an effect has a player pay as it
//! resolves (`PAY_ANY_AMOUNT` and kin). Everything here is re-exported
//! from `card`, which is the path the rest of the workspace uses.

use serde::{Deserialize, Serialize};

use crate::mana::{Color, ManaCost};

use super::{
    CardType, CostPart, CostTarget, CountExpr, CounterKind, Num, ObjFilter, SpellFrom, SpellGrant,
    StaticCondition, TypeSet, Who,
};

/// What an attack or block tax applies to (`AbilityDef::CombatTax`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TaxScope {
    /// Creatures attacking the ability's controller ("Creatures can't
    /// attack you"), and with `planeswalkers` those attacking planeswalkers
    /// they control ("you or planeswalkers you control"). `those` is
    /// wording only: "for each of those creatures" rather than "for each
    /// creature they control that's attacking you".
    AttackingYou { planeswalkers: bool, those: bool },
    /// The creature this Aura enchants, attacking and/or blocking; its
    /// controller pays.
    Enchanted { attack: bool, block: bool },
    /// Each creature blocking the creature this Aura enchants ("can't be
    /// blocked unless defending player pays {3} for each creature they
    /// control that's blocking it").
    EnchantedBlocked,
    /// Every creature blocking, whoever controls it ("creatures can't
    /// block unless their controller pays {1} for each of those
    /// creatures", Archangel of Tithes): each blocker's controller pays.
    Blocking,
    /// The creature with the ability itself, attacking and/or blocking
    /// ("This creature can't attack or block unless you pay {2}.", Qal
    /// Sisma Behemoth): its controller pays.
    This { attack: bool, block: bool },
    /// Creatures attacking planeswalkers the ability's controller controls,
    /// not those attacking the player (Onakke Oathkeeper).
    AttackingPlaneswalkers,
    /// "Nonblack creatures can't attack you unless ..." (Elephant Grass).
    AttackingYouNot(Color),
    /// "... unless their controller pays {W/P} for each of those creatures"
    /// (Norn's Annex): those attacking you or planeswalkers you control,
    /// each paid with {W} or 2 life (`GameState::attack_dues`); no generic
    /// mana.
    AttackingYouPhyrexian,
    /// "Black creatures can't attack unless their controller sacrifices a
    /// land of their choice for each black creature they control that's
    /// attacking." (Reclamation): whatever they attack; no mana.
    LandForEach(Color),
    /// "This creature can't block creatures with power 3 or greater unless
    /// you pay {1}." (Hipparion).
    ThisBlockingPower(u8),
}

/// An attack or block tax (CR 508.1d, 509.1d): `generic` mana for each
/// creature in its scope, times `per` if any ("{1} for each card in your
/// hand", counted for the ability's controller as the declaration is
/// made), while `condition` (a pool condition) holds.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CombatTax {
    pub scope: TaxScope,
    pub generic: u32,
    pub per: Option<Num>,
    pub condition: Option<u16>,
}

/// What a cost does to the permanent chosen for it.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize, Default)]
pub enum ChosenCost {
    #[default]
    Sacrifice,
    Return,
    Tap,
    /// "Unattach this Equipment" (Sunforger): only one that is attached.
    /// "Unattach Leonin Bola" (with `SacCost::Granter`): the granting
    /// Equipment moves off the creature and stays on the battlefield; it
    /// doesn't matter who controls it (its rulings).
    Unattach,
    /// "Exile a creature you control" (The Soul Stone): the chosen
    /// permanent is exiled.
    Exile,
    /// "Untap a tapped creature you control" (Halo Fountain): the chosen
    /// permanents are untapped.
    Untap,
}

/// What a permanent is sacrificed for or life paid for, as far as "Players
/// can't pay life or sacrifice creatures to cast spells or activate
/// abilities." (Angel of Jubilation, Yasharn) asks.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum PaidFor {
    /// A cost of casting a spell or activating an ability.
    CastOrActivate,
    /// Anything else: a cost paid as a spell or ability resolves
    /// (cumulative upkeep), a special action (morph, CR 116.2b).
    Other,
}

/// What an activated ability's cost sacrifices (CR 602.2b, 701.21).
#[derive(Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)] // as `TriggerObj`
pub enum SacCost {
    /// "Sacrifice ~".
    This,
    /// "Sacrifice a Goblin": the player chooses a matching permanent.
    Filter(ObjFilter),
    /// "Sacrifice Blazing Torch" in an ability an Aura or Equipment grants
    /// the permanent it is attached to ("Equipped creature has '{T},
    /// Sacrifice Blazing Torch: ...'"): the granting permanent, not the
    /// one with the ability (`Recipient::Granter`). `Cost::chosen` says
    /// what the cost does to it: sacrifice it, tap it ("Tap Fishing
    /// Pole"), or unattach it ("Unattach Leonin Bola").
    Granter,
}

/// Craft's materials (CR 702.167a): "Exile [materials] from among
/// permanents you control and/or cards in your graveyard".
#[derive(Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub struct Craft {
    /// One material for each filter, each a different object: "Craft
    /// with artifact" is one, "Craft with two creatures" two alike,
    /// "Craft with a Dinosaur, a Merfolk, a Pirate, and a Vampire" four
    /// different ones.
    pub materials: Vec<ObjFilter>,
    /// "Craft with one or more Dinosaurs", "four or more nonlands": any
    /// number more matching the last filter. The engine adds every other
    /// matching card in the payer's graveyard, no more permanents.
    pub or_more: bool,
}

/// The cost of an activated ability (CR 118, 602.2b).
#[derive(Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize, Default)]
#[allow(clippy::struct_excessive_bools)] // each is one independent cost part
pub struct Cost {
    pub mana: ManaCost,
    /// "X can't be 0." (Katara, Water Tribe's Hope; CR 107.3): the
    /// activation's X is chosen from 1 up.
    #[serde(default)]
    pub x_not_zero: bool,
    /// "This ability can't be copied" (Gogo, Master of Mimicry; CR
    /// 707.10): an effect that would copy the ability on the stack makes
    /// no copy.
    #[serde(default)]
    pub uncopyable: bool,
    /// "Discard this card" (cycling, CR 702.29): the source leaves the hand
    /// as the cost is paid.
    pub discard_self: bool,
    /// "Exile this card from your graveyard" (an ability activated from
    /// the graveyard).
    pub exile_self: bool,
    /// With `exile_self`: "Put this card from your graveyard on the bottom
    /// of your library" (Daniels, Temporal Agent) moves it there instead
    /// of exiling it.
    #[serde(default)]
    pub bottom_self: bool,
    /// "The embalm cost is equal to its mana cost." (CR 702.128a, a
    /// granted embalm): the source card's mana cost is paid besides
    /// `mana`.
    #[serde(default)]
    pub own_mana: bool,
    /// "{X}, {T}: ... X is the mana value of that card." (Soul Foundry,
    /// Prototype Portal; CR 107.3): X isn't chosen but is the mana value
    /// of the card exiled with the source (an {X} in that card's own cost
    /// is 0, CR 107.3b), and with no card exiled with it the ability
    /// can't be activated.
    #[serde(default)]
    pub x_exiled_mv: bool,
    /// "Exile this artifact": the permanent exiles itself from the
    /// battlefield as the cost is paid (CR 602.2b).
    #[serde(default)]
    pub exile_this: bool,
    /// "Exile this card from your hand" (Simian Spirit Guide): an ability
    /// activated from the hand, the card exiled as the cost is paid.
    #[serde(default)]
    pub exile_hand: bool,
    /// Crew N (CR 702.122): tap any number of other untapped creatures you
    /// control with total power N or more.
    pub crew: u32,
    /// With `crew`, the same tapping as a plain cost, not crewing: "Tap any
    /// number of untapped creatures you control other than this creature
    /// with total power 10 or greater" (Mossbridge Troll). Nothing is
    /// crewed, and "can't crew" and "crews as though" don't apply.
    #[serde(default)]
    pub tap_power: bool,
    /// "Remove a charge counter from this artifact" as a cost.
    pub remove_counters: Option<(CounterKind, u32)>,
    /// "Put a -1/-1 counter on this creature" (CR 118.3, 602.2b): the
    /// counters go on the source as the cost is paid; it may die to state-
    /// based actions before the ability resolves.
    #[serde(default)]
    pub put_counters: Option<(CounterKind, u32)>,
    /// "Pay {E}{E}" (CR 107.14).
    pub energy: u32,
    /// What a `SacCost::Filter` cost does to the chosen permanent:
    /// sacrifice it, return it to its owner's hand ("Return a land you
    /// control to its owner's hand"), or tap it ("Tap an untapped creature
    /// you control").
    pub chosen: ChosenCost,
    /// "Pay N life" (CR 119.4: payable only with at least that much life).
    pub life: u32,
    /// "Discard N cards" (CR 701.8); the cards are chosen as the cost is paid.
    pub discard: u32,
    /// "Discard X cards" (a spell's additional cost): X is announced as the
    /// spell is cast (CR 601.2b, 107.3) and that many cards are discarded.
    pub discard_x: bool,
    /// "Discard a card at random": the `discard` cards are chosen at
    /// random as the cost is paid, not by the player.
    pub discard_random: bool,
    /// "Discard a creature card": what the discarded card must match.
    pub discard_filter: Option<ObjFilter>,
    /// "Exile a blue card from your hand" (a pitch spell's alternative
    /// cost, CR 118.9): the `discard` cards are exiled from the hand
    /// rather than discarded.
    #[serde(default)]
    pub discard_exile: bool,
    /// "Exile a blue card with mana value X from your hand" (the Shoals,
    /// CR 118.9, 107.3): the card exiled sets the spell's X to its mana
    /// value.
    #[serde(default)]
    pub discard_x_value: bool,
    /// A loyalty ability's cost (CR 606): +N puts, −N removes that many
    /// loyalty counters; nonzero marks the ability as a loyalty ability
    /// (sorcery speed, one per planeswalker per turn, CR 606.3).
    pub loyalty: i32,
    /// "−X:" (CR 606.4, 107.3): a loyalty ability removing X loyalty
    /// counters, X announced as it is activated, at most the source's
    /// loyalty; `loyalty` is 0.
    #[serde(default)]
    pub loyalty_x: bool,
    /// A loyalty ability whatever its `loyalty`: set for every loyalty
    /// cost, so a "0:" ability (CR 606.3) is one too. Read through
    /// `ActivatedAbility::is_loyalty`.
    #[serde(default)]
    pub loyalty_ability: bool,
    /// {T}: tap the source. A creature's {T} ability needs the source to
    /// have been under its controller's control since their most recent
    /// turn began (CR 302.6).
    pub tap: bool,
    pub sacrifice: Option<SacCost>,
    /// How many permanents a `SacCost::Filter` cost chooses ("Tap two
    /// untapped creatures you control"); 0 and 1 are one. The player
    /// chooses the first and the engine the rest.
    #[serde(default)]
    pub count: u32,
    /// "Exile two cards from your graveyard", "exile a creature card from
    /// your graveyard" (CR 118.3): cards other than the source, the oldest
    /// first.
    #[serde(default)]
    pub exile_cards: Option<Box<GraveExile>>,
    /// "Exile any number of black cards from your graveyard with fifteen
    /// or more black mana symbols among their mana costs" (Baron Helmut
    /// Zemo; CR 107.4, 202.1): cards of that color, chosen one at a time
    /// by the payer, until their mana costs hold that many symbols of the
    /// color (a hybrid or Phyrexian symbol counts once), then any more
    /// they like.
    #[serde(default)]
    pub exile_pips: Option<(crate::mana::Color, u8)>,
    /// "Reveal your hand" (Land Grant's alternative cost, CR 701.20):
    /// every card left in the payer's hand becomes known.
    #[serde(default)]
    pub reveal_hand: bool,
    /// "Reveal this card from your hand" (forecast, CR 702.57a): the
    /// ability is activated from the hand and the card becomes known.
    #[serde(default)]
    pub reveal_self: bool,
    /// "Reveal the creature type you chose" (A Killer Among Us): only the
    /// player who secretly chose for the source can pay it
    /// (`GameState::secret_choosers`), and nobody if none was chosen.
    #[serde(default)]
    pub reveal_chosen: bool,
    /// "Blight N" (CR 701.68a): put N -1/-1 counters on a creature the
    /// payer controls, of their choice (unanswered, the toughest).
    #[serde(default)]
    pub blight: u32,
    /// "Behold a Kithkin" (CR 701.69a): choose a Kithkin you control or
    /// reveal a Kithkin card from your hand; "and exile it".
    #[serde(default)]
    pub behold: Option<Box<Behold>>,
    /// "Collect evidence N" (CR 701.59a): exile cards with total mana value
    /// N or greater from the payer's graveyard, each of their choice.
    /// `EVIDENCE_TARGETS`: "collect evidence X, where X is the total mana
    /// value of the permanents this spell targets" (Urgent Necropsy).
    pub evidence: u32,
    /// "Forage" (CR 701.61a): exile three cards from the payer's graveyard
    /// or sacrifice a Food, which and which ones of their choice
    /// (unanswered: the three oldest cards if there are three, else a
    /// Food).
    #[serde(default)]
    pub forage: bool,
    /// Craft's materials (CR 702.167a): "Exile another artifact you
    /// control or an artifact card from your graveyard": permanents the
    /// payer controls or cards in their graveyard matching the filters,
    /// other than the source (the engine picks, graveyard cards first).
    pub craft: Option<Box<Craft>>,
    /// "Waterbend {5}" (CR 701.67a): the generic mana of `mana` may be
    /// paid, {1} each, by tapping untapped artifacts and creatures the
    /// payer controls. Every waterbend cost is generic mana only.
    #[serde(default)]
    pub waterbend: bool,
    /// "For each mana in this ability's activation cost, you may tap an
    /// untapped creature you control rather than pay that mana." (Heirloom
    /// Epic; convoke for an activated ability, CR 702.51a by analogy): the
    /// generic mana of `mana` may be paid, {1} each, by tapping untapped
    /// creatures the payer controls.
    #[serde(default)]
    pub convoke: bool,
    /// "Exert this creature" (CR 701.43a): it won't untap during its
    /// controller's next untap step.
    #[serde(default)]
    pub exert: bool,
    /// "Discard your hand": every card in the payer's hand (none is
    /// payable too).
    #[serde(default)]
    pub discard_hand: bool,
    /// "Sacrifice all lands you control" (Tomb of Urami), "As an
    /// additional cost to cast this spell, sacrifice all creatures you
    /// control" (Soulblast; CR 118.3, 701.21): every permanent of the
    /// payer's matching the filter as the cost is paid, none chosen
    /// (payable with none).
    #[serde(default)]
    pub sacrifice_all: Option<Box<ObjFilter>>,
    /// "As an additional cost to cast this spell, pay X life" (CR 107.3,
    /// 119.4): X announced as the spell is cast; payable only with at
    /// least that much life.
    #[serde(default)]
    pub life_x: bool,
    /// "Pay half your life, rounded up" (CR 119.4, 107.1a): always
    /// payable, even with no life to pay.
    #[serde(default)]
    pub half_life: bool,
    /// "Put a -1/-1 counter on a creature you control" (Lethal Sting): the
    /// older wording of blight (CR 701.68a), the `blight` counters.
    #[serde(default)]
    pub blight_put: bool,
    /// "As an additional cost to cast this spell, blight X. X can't be
    /// greater than the greatest toughness among creatures you control."
    /// (Soul Immolation; CR 107.3, 601.2b): X announced as the spell is
    /// cast, at most that toughness, and `blight` is X.
    #[serde(default)]
    pub blight_x: bool,
    /// "Put a card an opponent owns from exile into that player's
    /// graveyard" (a processor's cost): that many cards in exile owned by
    /// the payer's opponents go to their owners' graveyards, each of the
    /// payer's choice (unanswered, the longest exiled first).
    #[serde(default)]
    pub process: u32,
    /// "Remove a +1/+1 counter from a creature you control": the
    /// `remove_counters` come off a creature the payer controls rather
    /// than the source (the engine picks the one with the most of them).
    #[serde(default)]
    pub remove_from_creature: bool,
    /// "Remove a time counter from a permanent you control or suspended
    /// card you own" (Rift Elemental): the `remove_counters` come off one
    /// of those, the payer's choice.
    #[serde(default)]
    pub remove_time: bool,
    /// "Remove two +1/+1 counters from among artifacts you control",
    /// "removing six counters from among creatures you control" (CR
    /// 118.3): the `remove_counters` come off any permanents the payer
    /// controls matching this, the source among them, together (the engine
    /// takes them from the one with the most first).
    #[serde(default)]
    pub remove_among: Option<Box<ObjFilter>>,
    /// "As an additional cost to cast this spell, sacrifice any number of
    /// creatures" (1; "you may sacrifice any number of Spirits", 2): X
    /// announced as the spell is cast (CR 601.2b, 107.3), at most the
    /// matching permanents, and X permanents matching the `sacrifice`
    /// filter sacrificed (the caster chooses each: the first with the
    /// cast, the rest as the cost is paid). 0: none. 3: the same worded with X ("sacrifice X lands",
    /// "{T}, Sacrifice X Goats:", "Tap X untapped artifacts you
    /// control"). `chosen` says what is done to them: with
    /// `ChosenCost::Tap` they are tapped ("tap any number of untapped
    /// creatures you control"). On an activated ability X is the
    /// ability's (CR 602.2b) and the player chooses each as it is paid.
    /// 4: "Sacrifice one or more artifacts" (Radiant Lotus), 3 with X at
    /// least 1. 5: "Exile one or more other artifacts you control with
    /// total mana value X" (Fabrication Foundry; `chosen` is
    /// `ChosenCost::Exile`): X is their total mana value, only a total
    /// some of them make, and the player chooses each.
    #[serde(default)]
    pub sacrifice_any: u8,
    /// "Remove X ki counters from this creature" (CR 107.3, 602.2b): the
    /// `remove_counters` count is the ability's X, announced as it is
    /// activated, at most the source's counters of that kind.
    #[serde(default)]
    pub remove_x: bool,
    /// "Remove all charge counters from this artifact" (with `remove_x`):
    /// X is every counter of that kind on the source, none included
    /// (Relic Amulet, Jar of Eyeballs).
    #[serde(default)]
    pub remove_all: bool,
    /// "Sacrifice three artifact tokens with different names"
    /// (Transmutation Font; CR 201.2): no two of the `count` chosen
    /// permanents share a name.
    #[serde(default)]
    pub different_names: bool,
    /// {Q}, the untap symbol (CR 107.6): untap the source. Payable only
    /// while it is tapped; a creature's needs it to have been controlled
    /// since the turn began (CR 302.6).
    #[serde(default)]
    pub untap: bool,
    /// "Mill a card", "Mill four cards" (CR 701.17a, 118.3): the payer
    /// mills that many; payable only with that many cards in their
    /// library.
    #[serde(default)]
    pub mill: u32,
    /// "Sacrifice a green creature, a white creature, and a blue
    /// creature", "Sacrifice this land and a creature you control" (CR
    /// 118.3, 602.2b): permanents sacrificed besides `sacrifice`, a
    /// different one the payer controls for each filter (never the source
    /// when `sacrifice` is `This`), chosen as the cost is paid
    /// (`GameState::sac_also_picks`).
    #[serde(default)]
    pub sac_also: Option<Box<Vec<ObjFilter>>>,
    /// "Exile the top ten cards of your library" (Arc-Slogger, CR 118.3):
    /// payable only with that many cards in the library.
    #[serde(default)]
    pub exile_top: u32,
    /// "Put a card from your hand on top of your library" (Leashling): the
    /// `discard` cards go on top of the payer's library instead.
    #[serde(default)]
    pub hand_to_top: bool,
    /// "Put this creature on the bottom of its owner's library"
    /// (Timestream Navigator): the source, from the battlefield (CR
    /// 401.1).
    #[serde(default)]
    pub bottom_this: bool,
    /// "Return this enchantment to its owner's hand" (Chthonian
    /// Nightmare): the source, from the battlefield (CR 602.2b).
    #[serde(default)]
    pub return_this: bool,
    /// "Pay X {E}" (Chthonian Nightmare; CR 107.3, 107.14): X announced
    /// as the ability is activated, at most the payer's energy, and that
    /// much energy paid besides `energy`.
    #[serde(default)]
    pub energy_x: bool,
    /// A part few cards ask for, paid this many times (more than once
    /// only as a cumulative upkeep, CR 702.24a).
    #[serde(default)]
    pub part: Option<(CostPart, u32)>,
}

/// One alternative of `Effect::UnlessPaysCost`: a cost paid by a player
/// other than the source's controller as an effect resolves. Of `cost`,
/// mana, life, discarded cards (of the payer's choice, any filter, or at
/// random), waterbend, sacrificed permanents (the payer chooses each),
/// collect evidence and blight are paid; `life_count` is life equal to a
/// number counted as it resolves ("Pay life equal to this creature's
/// power", CR 119.4), and `poison` poison counters the payer gets.
#[derive(Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize, Default)]
pub struct UnlessCost {
    pub cost: Cost,
    pub life_count: Option<Num>,
    /// "unless you pay an amount of {E} equal to its mana value"
    /// (Volatile Stormdrake): energy beyond `cost.energy`, as it resolves.
    #[serde(default)]
    pub energy_count: Option<Num>,
    pub poison: u32,
    /// The cost as printed ("{2}", "sacrifice a creature"), to name the
    /// choice among several.
    #[serde(default)]
    pub text: String,
}

/// `Cost::evidence` for "collect evidence X, where X is the total mana
/// value of the permanents this spell targets": paid after the targets
/// are chosen (CR 601.2h), which may only be those it can pay for.
pub const EVIDENCE_TARGETS: u32 = u32::MAX;

/// A behold cost (CR 701.69a): `n` objects matching `filter`, each a
/// permanent the payer controls or a card revealed from their hand; with
/// `exile`, "behold a Kithkin and exile it", they are exiled, linked to
/// the spell's permanent ("return the exiled card to its owner's hand",
/// CR 607.2a).
#[derive(Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)] // independent parts of the wording
pub struct Behold {
    pub filter: ObjFilter,
    pub n: u32,
    pub exile: bool,
    /// "Reveal a Kithkin card from your hand" (the older wording, CR
    /// 601.2b): a card from the hand only, never a permanent. As the
    /// spell is cast, controlling a matching permanent also counts as
    /// paid ("If you revealed a Dragon card or controlled a Dragon as you
    /// cast this spell").
    #[serde(default)]
    pub hand: bool,
    /// "Reveal X red cards from your hand" (an activated ability's cost):
    /// `n` is the ability's X, announced as it is activated, at most the
    /// matching cards.
    #[serde(default)]
    pub x: bool,
    /// "choose a creature you control or reveal a creature card from your
    /// hand" (Monstrous Emergence, behold's older wording): the one with
    /// the greatest power is chosen, the payer's best pick for "the power
    /// of the creature you chose or the card you revealed".
    #[serde(default)]
    pub strongest: bool,
    /// "choose a creature you control or a warped creature card you own
    /// in exile" (Close Encounter): with `strongest`, the cards are the
    /// payer's warped cards in exile (CR 702.185a) rather than their
    /// hand's.
    #[serde(default)]
    pub warped: bool,
}

/// A cost that exiles cards from its payer's graveyard: `n` of them (X,
/// announced as the spell is cast, with `x`), each matching `filter`.
#[derive(Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub struct GraveExile {
    pub n: u32,
    pub x: bool,
    pub filter: Option<ObjFilter>,
    /// "the top three black cards of your graveyard": the most recent
    /// matching cards rather than the oldest.
    #[serde(default)]
    pub top: bool,
    /// "Exile a Fungus card from a graveyard" (Thelon of Havenwood): a
    /// card from any player's graveyard, not only the payer's.
    #[serde(default)]
    pub any: bool,
}

/// A card's permission to be cast from its owner's graveyard
/// (`CardDef::graveyard_cast`).
#[derive(Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize, Default)]
#[allow(clippy::struct_excessive_bools)] // one per clause of the text
pub struct GraveyardCast {
    /// Offered only while this holds ("as long as you control a Zombie",
    /// "if you gained life this turn"; "Max speed —").
    pub condition: Option<u16>,
    /// Printed "as long as" rather than "if".
    pub as_long_as: bool,
    /// Printed "Max speed — " first (the condition is max speed).
    pub max_speed: bool,
    /// The cost's mana replaces the mana cost ("by paying {2}{W} rather
    /// than paying its mana cost"); otherwise it is the mana cost and the
    /// rest is paid in addition.
    pub alt_mana: bool,
    /// "If you do, this creature enters with a +1/+1 counter on it."
    /// (Undead Sprinter; two on Worldheart Phoenix, a finality counter on
    /// Storied Veteran; CR 614.1c): the counters a permanent spell cast by
    /// this permission enters with, and by no other from the graveyard.
    #[serde(default)]
    pub counter: Option<(super::CounterKind, u32)>,
    /// "If you cast this card this way and it would be put into your
    /// graveyard, exile it instead." (Glimpse the Cosmos): exiled as it
    /// leaves the stack, as with flashback (CR 702.34a's wording aside).
    #[serde(default)]
    pub exile: bool,
    /// "You may cast this card from your graveyard, but not from anywhere
    /// else." (Haakon, Stromgald Scourge): no cast of it from another zone,
    /// an effect's included.
    #[serde(default)]
    pub only: bool,
    /// Printed as the card's flashback under a condition: "As long as an
    /// opponent has three or more poison counters and this card is in your
    /// graveyard, it has flashback {2}{G}." (Viral Spawning; CR 702.34a),
    /// with `alt_mana` and `exile`. It has flashback for "with flashback".
    #[serde(default)]
    pub flashback: bool,
}

/// A modal spell's entwine or escalate cost that isn't mana alone
/// (`CardDef::mode_cost`). `costs[k]` is what is paid with `k + 1` modes
/// beyond the first (escalate, CR 702.120a: the cost once for each);
/// entwine (CR 702.42a) has one, paid with the set of every mode.
#[derive(Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub struct ModeCost {
    pub entwine: bool,
    pub costs: Vec<Cost>,
}

impl ModeCost {
    /// `cost` once, or (escalate) once for each mode beyond the first, for
    /// up to `modes - 1` of them: the counts of cards, permanents, life,
    /// and energy multiplied. No mana: the DSL rejects a mana part.
    #[must_use]
    pub fn new(cost: &Cost, entwine: bool, modes: usize) -> ModeCost {
        let n = if entwine {
            1
        } else {
            modes.saturating_sub(1).max(1)
        };
        let costs = (1..=n)
            .map(|k| {
                let k = u32::try_from(k).unwrap_or(1);
                let mut c = cost.clone();
                c.discard *= k;
                c.life *= k;
                c.energy *= k;
                if c.sacrifice.is_some() {
                    c.count = u32::try_from(cost.chosen_count()).unwrap_or(1) * k;
                }
                c
            })
            .collect();
        ModeCost { entwine, costs }
    }
}

/// "You may pay {1} and return a basic land you control to its owner's hand
/// rather than pay this spell's mana cost" (CR 118.9): mana and one chosen
/// permanent to sacrifice or return (`cost.sacrifice`, `cost.chosen`),
/// `count` of them ("sacrifice two Mountains"), offered only while the
/// pool's condition `condition` holds ("If it's your turn, ...").
#[derive(Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub struct AltCost {
    pub cost: Cost,
    pub count: u32,
    pub condition: Option<u16>,
    /// "you may have each other player gain 6 life rather than pay this
    /// spell's mana cost": paid by each other player gaining this much
    /// life. It can't be paid while one of them can't gain life (CR 119.7).
    pub others_gain: u32,
    /// "Evoke—Exile a white card from your hand." (CR 702.74a): the
    /// card's evoke cost, which isn't mana alone; a spell cast for it is
    /// evoked (`CastInfo::evoked`).
    #[serde(default)]
    pub evoke: bool,
    /// "you may cast this creature without paying its mana cost and as
    /// though it had flash" (Qasali Ambusher): cast for this cost, any
    /// time its caster could cast an instant (CR 702.8a).
    #[serde(default)]
    pub flash: bool,
}

impl AltCost {
    /// The cost with every permanent it takes ("sacrifice four Eldrazi
    /// Spawn"): `cost` names one of `count`.
    #[must_use]
    pub fn whole_cost(&self) -> Cost {
        Cost {
            count: self.count,
            ..self.cost.clone()
        }
    }
}

/// Beam me up's cost besides its mana: "return a creature you control to
/// its owner's hand" (the creature chosen as the cost is paid; one that
/// can't be beamed up isn't offered).
#[must_use]
pub fn beam_me_up_cost() -> Cost {
    Cost {
        sacrifice: Some(SacCost::Filter(ObjFilter {
            who: Some(Who::You),
            types: TypeSet::of([CardType::Creature]),
            ..ObjFilter::default()
        })),
        chosen: ChosenCost::Return,
        ..Cost::default()
    }
}

impl Cost {
    /// Whether a number is chosen for it as the ability is activated (CR
    /// 601.2b, 602.2b): X, or how many to sacrifice.
    #[must_use]
    pub fn asks_x(&self) -> bool {
        self.mana.has_x()
            || self.remove_x
            || self.sacrifice_any > 0
            || self.loyalty_x
            || self.energy_x
            || self.discard_x
            || self.behold.as_ref().is_some_and(|b| b.x)
            || self.exile_cards.as_ref().is_some_and(|g| g.x)
    }

    /// Whether it takes a card of a stated quality from the payer's hand,
    /// a hidden zone (CR 118.8c): "reveal a creature card from your hand",
    /// "discard a land card".
    #[must_use]
    pub fn asks_hidden_quality(&self) -> bool {
        self.discard > 0 && self.discard_filter.is_some() || self.behold.is_some()
    }

    /// Whether it takes something that could pay its mana instead
    /// (`GameState::ability_held`): life, a permanent or card given up, a
    /// counter. Not a plain {T}.
    #[must_use]
    pub fn takes_beside_mana(&self) -> bool {
        self.life > 0
            || self.life_x
            || self.discard > 0
            || self.discard_x
            || self.exile_this
            || self.return_this
            || self.remove_from_creature
            || self.remove_time
            || self.sac_also.is_some()
            || self.craft.is_some()
            || match &self.sacrifice {
                Some(SacCost::This) => true,
                Some(SacCost::Filter(_)) => self.gives_up_chosen(),
                _ => false,
            }
    }

    /// Whether paying it moves a card to or from a library, so that no
    /// ability with it is a mana ability (CR 605.1a).
    pub fn moves_library_card(&self) -> bool {
        self.mill > 0 || self.exile_top > 0 || self.hand_to_top || self.bottom_this
    }

    /// `paid_for` if the permanents chosen for it are sacrificed, or
    /// `None` if they are returned, tapped, exiled and so on, which
    /// nothing about sacrificing forbids.
    pub fn sacrifices_for(&self, paid_for: PaidFor) -> Option<PaidFor> {
        (self.chosen == ChosenCost::Sacrifice).then_some(paid_for)
    }

    pub fn parse(mana: &str) -> Cost {
        Cost {
            mana: ManaCost::parse(mana).unwrap_or_else(|e| panic!("{mana}: {e}")),
            x_not_zero: false,
            uncopyable: false,
            discard_self: false,
            exile_self: false,
            bottom_self: false,
            own_mana: false,
            x_exiled_mv: false,
            exile_this: false,
            exile_hand: false,
            crew: 0,
            tap_power: false,
            remove_counters: None,
            put_counters: None,
            energy: 0,
            chosen: ChosenCost::Sacrifice,
            life: 0,
            discard: 0,
            discard_x: false,
            discard_random: false,
            discard_filter: None,
            discard_exile: false,
            discard_x_value: false,
            loyalty: 0,
            loyalty_x: false,
            loyalty_ability: false,
            tap: false,
            sacrifice: None,
            count: 0,
            exile_cards: None,
            exile_pips: None,
            reveal_hand: false,
            reveal_self: false,
            reveal_chosen: false,
            blight: 0,
            behold: None,
            evidence: 0,
            forage: false,
            craft: None,
            waterbend: false,
            convoke: false,
            exert: false,
            discard_hand: false,
            sacrifice_all: None,
            life_x: false,
            half_life: false,
            blight_put: false,
            blight_x: false,
            process: 0,
            remove_from_creature: false,
            remove_time: false,
            remove_among: None,
            sacrifice_any: 0,
            remove_x: false,
            remove_all: false,
            different_names: false,
            untap: false,
            mill: 0,
            sac_also: None,
            exile_top: 0,
            hand_to_top: false,
            bottom_this: false,
            return_this: false,
            energy_x: false,
            part: None,
        }
    }

    /// How many permanents the `SacCost::Filter` part chooses.
    pub fn chosen_count(&self) -> usize {
        self.count.max(1) as usize
    }

    /// Paying this takes several permanents or hand cards of the player's
    /// choice ("Sacrifice two Goblins", "Tap X untapped artifacts you
    /// control", "Discard two cards"):
    /// each after the first is asked as the cost is paid (CR 601.2h), a
    /// question in the middle of an action
    /// (`GameState::may_need_mid_decision`).
    pub fn picks_many(&self) -> bool {
        (matches!(self.sacrifice, Some(SacCost::Filter(_)))
            && (self.count > 1 || self.sacrifice_any > 0))
            // "Discard two cards", "exile two white cards from your hand".
            || ((self.discard > 1 || self.discard_x) && !self.discard_random)
            // "Remove a +1/+1 counter from a creature you control": which
            // creature is asked as the cost is paid.
            || (self.remove_from_creature && self.remove_among.is_none())
            || self.remove_time
            // "Remove a counter from this creature": which kind is asked.
            || matches!(self.remove_counters, Some((CounterKind::Any, _)))
            // Craft's materials among permanents (`GameState::craft_picks`).
            || self.craft.is_some()
            // "Exile any number of black cards ...": each asked.
            || self.exile_pips.is_some()
            // "Sacrifice a Swamp and a Forest": each asked.
            || self.sac_also.is_some()
            // "Exile two cards from your graveyard": each asked.
            || self.exile_cards.is_some()
            // Crew and saddle: which creatures are tapped (CR 702.122a).
            || self.crew > 0
            // Which creature is blighted, what is beheld or revealed,
            // which cards are collected as evidence or foraged, which
            // exiled cards a processor puts back (CR 601.2h).
            || self.blight > 0
            || self.blight_x
            || self.behold.is_some()
            || self.evidence > 0
            || self.forage
            || self.process > 0
            || self.part.is_some()
    }

    /// "Sacrifice a creature you control with mana value X" (Sidisi,
    /// Regent of the Mire): with no X of its own elsewhere in the cost, X
    /// is the mana value of the one permanent chosen (CR 107.3, 601.2b).
    pub fn sacrifice_sets_x(&self) -> bool {
        matches!(&self.sacrifice, Some(SacCost::Filter(f)) if f.status.mana_value_x)
            && self.sacrifice_any == 0
            && self.count <= 1
            && !self.mana.has_x()
    }

    /// "Discard a card with mana value X" (Kozilek, the Great Distortion):
    /// with no X of its own elsewhere in the cost, X is the mana value of
    /// the card discarded, chosen as the ability is activated (CR 107.3,
    /// 601.2b).
    pub fn discard_sets_x(&self) -> bool {
        self.discard == 1
            && self
                .discard_filter
                .as_ref()
                .is_some_and(|f| f.status.mana_value_x)
            && !self.mana.has_x()
            && !self.sacrifice_sets_x()
    }

    /// "{X}, Discard a card with mana value X" (Knollspine Invocation): the
    /// mana paid and the card discarded have the same X.
    pub fn discards_mana_value_x(&self) -> bool {
        self.mana.has_x()
            && self.discard == 1
            && self
                .discard_filter
                .as_ref()
                .is_some_and(|f| f.status.mana_value_x)
    }

    /// Whether the permanents chosen for `sacrifice` leave the battlefield:
    /// sacrificed, returned or exiled.
    pub fn gives_up_chosen(&self) -> bool {
        matches!(
            self.chosen,
            ChosenCost::Sacrifice | ChosenCost::Return | ChosenCost::Exile
        ) && matches!(self.sacrifice, Some(SacCost::Filter(_)))
    }

    /// "Return a tapped creature you control to its owner's hand" (Urban
    /// Retreat).
    /// "Untap two tapped creatures you control" (Halo Fountain) likewise.
    pub fn returns_tapped(&self) -> bool {
        matches!(self.chosen, ChosenCost::Return | ChosenCost::Untap)
            && matches!(&self.sacrifice, Some(SacCost::Filter(f)) if f.tapped == Some(true))
    }

    /// "Tap an untapped creature you control": the chosen permanents are
    /// tapped, before any mana is paid, so they don't also tap for mana.
    pub fn taps_chosen(&self) -> bool {
        self.chosen == ChosenCost::Tap && matches!(self.sacrifice, Some(SacCost::Filter(_)))
    }

    /// "Sacrifice a creature": permanents of the payer's choice.
    pub fn sacrifices_chosen(&self) -> bool {
        self.chosen == ChosenCost::Sacrifice && matches!(self.sacrifice, Some(SacCost::Filter(_)))
    }

    /// "Return a tapped creature you control to its owner's hand", which
    /// with mana is a web-slinging cost where it is a granted alternative
    /// cost (CR 702.188a).
    pub fn web_slinging(&self) -> bool {
        self.chosen == ChosenCost::Return
            && self.count <= 1
            && matches!(&self.sacrifice, Some(SacCost::Filter(f))
                if f.tapped == Some(true))
    }

    #[must_use]
    pub fn loyalty(mut self, n: i32) -> Cost {
        self.loyalty = n;
        self
    }

    #[must_use]
    pub fn life(mut self, n: u32) -> Cost {
        self.life = n;
        self
    }

    #[must_use]
    pub fn discard(mut self, n: u32) -> Cost {
        self.discard = n;
        self
    }

    /// Whether paying needs a choice from the player (what to sacrifice or
    /// discard) beyond mana.
    pub fn needs_choice(&self) -> bool {
        matches!(self.sacrifice, Some(SacCost::Filter(_))) || self.discard > 0 || self.discard_x
    }

    #[must_use]
    pub fn tap(mut self) -> Cost {
        self.tap = true;
        self
    }

    #[must_use]
    pub fn sacrifice(mut self, what: SacCost) -> Cost {
        self.sacrifice = Some(what);
        self
    }
}

/// What an activated ability's own text takes off its cost: `by` once for
/// each of `each`, or once if `condition` holds ("This ability costs
/// {4}{B} less to activate if you've drawn three or more cards this
/// turn"), judged from the activating player.
#[derive(Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub struct ActivationReduction {
    pub by: ManaCost,
    pub each: Option<CountExpr>,
    pub condition: Option<StaticCondition>,
    /// "This ability costs {1} less to activate if it targets a creature
    /// with power 3 or less": `by` once if the first target matches (CR
    /// 601.2f comes after the targets are chosen, 601.2c).
    #[serde(default)]
    pub target: Option<ObjFilter>,
    /// "This ability costs {1} less to activate for each +1/+1 counter on
    /// the creature it targets" / "for each color of the creature it
    /// targets": `by` once for each, judged on the first target.
    #[serde(default)]
    pub per_target: Option<PerTarget>,
}

/// What an activation reduction counts on its first target
/// (`ActivationReduction::per_target`).
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum PerTarget {
    /// Its counters of this kind.
    Counters(CounterKind),
    /// Its colors (CR 105.2).
    Colors,
}

/// A count of a `CostChange` judged against the spell whose cost it
/// changes (CR 601.2f).
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum PerSpell {
    /// "for each card with the same name as that spell in your graveyard"
    /// (Locket of Yesterdays): the cards in the source's controller's
    /// graveyard with the spell's name, the card being cast aside.
    SameNameInGraveyard,
    /// "for each card type they share with cards exiled with this
    /// creature" (Cemetery Prowler; CR 607.2a): the spell's card types
    /// that some card exiled with the source has.
    TypesSharedWithExiled,
}

/// A static ability changing the generic part of spells' costs (CR
/// 601.2f): `generic` below zero is "cost {N} less", above is "more".
#[derive(Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)] // independent qualities of the change
pub struct CostChange {
    /// What the spell must be, judged on its characteristics.
    pub spells: ObjFilter,
    /// `per` counted for the spell's caster rather than the source's
    /// controller ("for each artifact its controller controls", Hum of the
    /// Radix).
    #[serde(default)]
    pub per_caster: bool,
    /// Whose spells, from the source's controller.
    pub whose: Who,
    pub generic: i32,
    /// Only while this pooled condition holds for the source's controller
    /// ("During turns other than yours, spells you cast cost {1} less").
    #[serde(default)]
    pub cond: Option<u16>,
    /// "Spells you cast have delve" (`generic` 0): what the matching
    /// spells have besides.
    #[serde(default)]
    pub grant: Option<Box<SpellGrant>>,
    /// "... cost {1} less to cast for each creature you control with
    /// power 4 or greater": `generic` this many times, counted for the
    /// source's controller as the cost is determined.
    #[serde(default)]
    pub per: Option<Num>,
    /// `generic` this many times, counted against the spell being cast
    /// (`PerSpell`), in place of `per`.
    #[serde(default)]
    pub per_spell: Option<PerSpell>,
    /// "The first creature spell you cast each turn costs {2} less": only
    /// while its caster hasn't cast a matching spell this turn.
    #[serde(default)]
    pub first: bool,
    /// "Spells you cast from your graveyard cost {2} less", "Noncreature
    /// spells you cast from exile have convoke": only spells cast from
    /// there (judged where the card is, or on the stack where it was cast
    /// from).
    #[serde(default)]
    pub from: SpellFrom,
    /// "Each spell that would cost less than three mana to cast costs
    /// three mana to cast." (Trinisphere): after every other change (CR
    /// 601.2f), a matching spell's total cost below this much gets generic
    /// mana up to it. 0: none.
    #[serde(default)]
    pub floor: u8,
    /// "Each spell costs {3} more to cast except during its controller's
    /// turn." (Defense Grid): not while its caster is the active player.
    #[serde(default)]
    pub off_turn: bool,
    /// "Spells you cast cost {W}{U}{B}{R}{G} less to cast. (This can
    /// reduce generic costs.)" (Aang, Master of Elements; CR 601.2f,
    /// 118.7b): one mana of each of these colors less, generic mana where
    /// the cost has none of that color.
    #[serde(default)]
    pub less_colors: crate::mana::ColorSet,
    /// "Black spells you cast cost {B} more to cast." (Derelor; CR
    /// 601.2f): one mana of each of these colors more, besides `generic`.
    #[serde(default)]
    pub more_colors: crate::mana::ColorSet,
    /// With `less_colors`: "This effect reduces only the amount of colored
    /// mana you pay." (Morophon, the Boundless): no generic mana where the
    /// cost has none of a color.
    #[serde(default)]
    pub less_colored_only: bool,
    /// "Spells your opponents cast that target this creature cost {2}
    /// more to cast.", "Spells you cast cost {1} less to cast for each
    /// target.": only a spell with such a target (CR 601.2f: the cost is
    /// determined after the targets are chosen).
    #[serde(default)]
    pub target: Option<Box<CostTarget>>,
    /// "As an additional cost to cast white permanent spells, you may pay
    /// 2 life. Those spells cost {W} less to cast if you paid life this
    /// way." (Defiler of Faith): one mana symbol of each of these colors
    /// in a matching spell's cost may be paid with 2 life instead, as a
    /// Phyrexian symbol is (CR 107.4f, 601.2b); with `pay_life_all`, every
    /// such symbol, in the costs of the controller's activated abilities
    /// too ("For each {B} in a cost, you may pay 2 life rather than pay
    /// that mana.", K'rrik, Son of Yawgmoth).
    #[serde(default)]
    pub pay_life: crate::mana::ColorSet,
    #[serde(default)]
    pub pay_life_all: bool,
}

/// "This spell costs {1} less to cast for each artifact you control"
/// (affinity, CR 702.41): `per` generic mana less, `times` times.
#[derive(Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub struct SelfCost {
    pub per: u32,
    pub times: Num,
    /// "This effect can't reduce the amount of mana this spell costs by
    /// more than {5}." (Valiant Changeling): the most generic mana it
    /// takes off; 0: no cap.
    #[serde(default)]
    pub max: u32,
}
