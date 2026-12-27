//! Costs in the syntax tree: what a spell or ability costs (`Cost` and the
//! parts it holds), the alternative and graveyard costs a card offers, the
//! keywords whose cost isn't mana alone, and when an ability can be
//! activated (`Restrict`). Everything here is re-exported from `ast`,
//! which is the path the other modules use.

use antikythera_core::card::{CounterKind, Num, Who};
use antikythera_core::mana::ManaCost;
use serde::Serialize;

use super::{CountExpr, Filter, StaticCond};

/// What takes an activated ability's cost down (`reduced {1} each Town you
/// control`, `reduced {4}{B} if drew 3 cards this turn`).
#[derive(Clone, Eq, PartialEq, Debug, Serialize)]
pub enum ReduceBy {
    Each(CountExpr),
    /// `reduced {1} where differently named land you control`: the same
    /// reduction for each, printed "This ability costs {X} less to
    /// activate, where X is the number of ..." (Survey Mechan).
    Where(CountExpr),
    If(StaticCond),
    /// `reduced {1} if targets creature with power 3 or less`: "This
    /// ability costs {1} less to activate if it targets a creature with
    /// power 3 or less." (the first target).
    Targets(Filter),
    /// `reduced {1} each +1/+1 counter on target`, `reduced {1} each color
    /// of target`: "... for each +1/+1 counter on the creature it
    /// targets", "... for each color of the creature it targets".
    PerTarget(antikythera_core::card::PerTarget),
}

/// `alternative cost {1}, return basic land you control`, `alternative
/// cost sacrifice 2 Mountain`, `alternative cost sacrifice Mountain, if your
/// turn` (CR 118.9): mana, and `count` permanents sacrificed or returned
/// (the cost's `sacrifice` filter); the cost's condition says when it's
/// offered.
#[derive(Clone, Eq, PartialEq, Debug, Serialize)]
pub struct AltCost {
    pub cost: Cost,
    pub count: u32,
    /// `alternative cost each other player gains 6 life, if you control
    /// Forest`: "you may have each other player gain 6 life rather than
    /// pay this spell's mana cost".
    pub others_gain: u32,
    /// `an opponent gains 3 life`: "you may have an opponent gain 3 life"
    /// (Invigorate); every opponent does, the same in a two-player game.
    pub one_gains: bool,
    /// `alternative cost {B}, if on battlefield 13 creature late`: the
    /// condition printed last ("You may pay {B} rather than pay this
    /// spell's mana cost if there are thirteen or more creatures on the
    /// battlefield."); wording only.
    pub cond_late: bool,
    /// `label "Raid" alternative cost {U}, if attacked this turn`: "Raid —
    /// If you attacked this turn, you may pay {U} rather than pay this
    /// spell's mana cost." (Admiral's Order); wording only.
    pub label: Option<String>,
    /// `alternative cost flash if ...`: "... you may cast this creature
    /// without paying its mana cost and as though it had flash." (Qasali
    /// Ambusher): cast for this cost, any time an instant could be.
    pub flash: bool,
}

/// `cast from graveyard [while <cond> | if <cond> | at max speed] [for
/// <mana>] [with <cost>]`: "[Max speed — ]You may cast this card from your
/// graveyard [as long as <cond> | if <cond>] [by paying <mana> rather than
/// paying its mana cost | by <cost> in addition to paying its other
/// costs]." (CR 601.3): not exiled as it leaves the stack (but with `exile instead`).
#[derive(Clone, Eq, PartialEq, Debug, Default, Serialize)]
#[allow(clippy::struct_excessive_bools)] // one per printed part
pub struct GraveyardCast {
    pub cond: Option<StaticCond>,
    /// `while`: printed "as long as".
    pub as_long_as: bool,
    /// `at max speed`: "Max speed — " first.
    pub max_speed: bool,
    /// `for {2}{W}`: rather than its mana cost.
    pub mana: Option<ManaCost>,
    /// `with discard 1 card`: in addition to its other costs.
    pub extra: Option<Cost>,
    /// `enters with counter` last: "If you do, this creature enters with a
    /// +1/+1 counter on it." (Undead Sprinter).
    pub counter: bool,
    /// `exile instead` last: "If you cast this card this way and it would
    /// be put into your graveyard, exile it instead." (Glimpse the Cosmos).
    pub exile: bool,
    /// `first` after `graveyard`: the condition leads ("As long as you
    /// control a Giant, you may cast this card ..."). Wording only.
    pub lead: bool,
    /// `more {1} count each other creature card in your graveyard`: "...
    /// if you pay {1} more to cast it for each other creature card in your
    /// graveyard" (Risen Executioner): generic mana `.0` times the count,
    /// added when cast from the graveyard.
    pub more: Option<(u32, Num)>,
    /// `only` last: ", but not from anywhere else" (Haakon, Stromgald
    /// Scourge).
    pub only: bool,
    /// `as flashback` last (with `while`, `for` and `exile instead`): "As
    /// long as an opponent has three or more poison counters and this card
    /// is in your graveyard, it has flashback {2}{G}." (Viral Spawning);
    /// `label "Corrupted"` after it prints the ability word first.
    pub flashback: bool,
    pub label: Option<String>,
}

/// One alternative of a ward cost (`Mechanic::WardAlts`): a cost, or
/// `pay count ... life` ("Pay life equal to ..."), or `get N poison
/// counters` (`you get`: "You get N poison counters").
#[derive(Clone, Eq, PartialEq, Debug, Default, Serialize)]
pub struct WardAlt {
    pub cost: Cost,
    pub life: Option<Num>,
    pub poison: u32,
    /// `you get 2 poison counters`: "You get two poison counters".
    pub you: bool,
}

/// A cost (CR 118): of an activated ability or the additional cost of a
/// spell.
#[derive(Clone, Eq, PartialEq, Debug, Default, Serialize)]
#[allow(clippy::struct_excessive_bools)] // each is one printed cost part
pub struct Cost {
    pub mana: ManaCost,
    /// `x can't be 0` (with the restrictions): "X can't be 0.", printed
    /// after the effects, before "Activate only ...".
    pub x_not_zero: bool,
    /// `x is exiled mana value` (with the restrictions): "X is the mana
    /// value of that card.", printed after the effects (Soul Foundry; core
    /// `Cost::x_exiled_mv`).
    pub x_exiled_mv: bool,
    /// `x is exiled card mana value`: the same, worded "X is the mana
    /// value of the exiled card." (Elite Arcanist). Wording only.
    pub x_exiled_card: bool,
    /// `uncopyable` (with the restrictions): "This ability can't be
    /// copied." (joined with "X can't be 0": "This ability can't be copied
    /// and X can't be 0.", Gogo, Master of Mimicry).
    pub uncopyable: bool,
    pub tap: bool,
    pub life: u32,
    pub discard: u32,
    /// `discard X cards` (a spell's additional cost): "Discard X cards",
    /// X announced as the spell is cast (CR 601.2b).
    pub discard_x: bool,
    /// `discard 1 card at random`: "Discard a card at random".
    pub discard_random: bool,
    /// `discard a creature card`: what the discarded card must match.
    pub discard_filter: Option<Filter>,
    /// `exile blue card from hand`, `exile 2 white cards from hand`: the
    /// `discard` cards are exiled from the hand instead ("Exile a blue
    /// card from your hand", a pitch spell's alternative cost).
    pub discard_exile: bool,
    /// `exile blue card with mana value X from hand`: the card exiled
    /// sets X to its mana value (the Shoals).
    pub discard_x_value: bool,
    /// A loyalty ability's cost (CR 606).
    pub loyalty: Option<i32>,
    /// `loyalty -X`: "−X" (with `loyalty` `Some(0)`), X announced as the
    /// ability is activated.
    pub loyalty_x: bool,
    pub sacrifice: Option<SacCost>,
    /// "Activate only as a sorcery."
    pub sorcery: bool,
    /// "Discard this card" (cycling): the source leaves the hand as the
    /// cost is paid.
    pub discard_self: bool,
    /// Activated from the graveyard (unearth's expansion).
    pub from_graveyard: bool,
    /// `from exile`: activated from exile by the card's owner (printed
    /// nowhere; the effect or restriction says "this card").
    pub from_exile: bool,
    /// `from graveyard or battlefield`: with `from_graveyard`, activated
    /// from the battlefield too ("Activate only if this is on the
    /// battlefield or in your graveyard.", Skyblade's Boon).
    pub also_battlefield: bool,
    /// `exile this from graveyard`: "Exile this card from your graveyard"
    /// (activated from the graveyard).
    pub exile_self: bool,
    /// `put this from graveyard on bottom of library` (with `exile_self`):
    /// "Put this card from your graveyard on the bottom of your library".
    pub bottom_self: bool,
    /// `exile this`: "Exile this artifact" (from the battlefield).
    pub exile_this: bool,
    /// `exile this from hand`: "Exile this card from your hand" (an
    /// ability activated from the hand).
    pub exile_hand: bool,
    /// `exile 2 cards from graveyard and this`: "Exile two cards from
    /// your graveyard and this creature" (with `exile_this`), one cost
    /// part.
    pub exile_this_joined: bool,
    /// `exile this and 2 named this cards from graveyard`: "Exile this
    /// card and two other cards named Say Its Name from your graveyard"
    /// (with `exile_self` and `exile_cards`), one cost part.
    pub exile_self_joined: bool,
    /// Crew's cost (from its expansion); `tap power 10` (with
    /// `tap_power`): "Tap any number of untapped creatures you control
    /// other than this creature with total power 10 or greater" (Mossbridge
    /// Troll).
    pub crew: u32,
    /// `crew` as a plain cost (`Cost::tap_power`).
    pub tap_power: bool,
    /// `pay 2 energy`: "Pay {E}{E}".
    pub energy: u32,
    /// `remove 1 charge counter from this`: "Remove a charge counter from
    /// this artifact".
    pub remove_counters: Option<(CounterKind, u32)>,
    /// `put 1 -1/-1 counter on this`: "Put a -1/-1 counter on this
    /// creature".
    pub put_counters: Option<(CounterKind, u32)>,
    /// `return land you control` / `tap untapped creature you control`:
    /// what the `sacrifice` filter's chosen permanent pays.
    pub chosen: antikythera_core::card::ChosenCost,
    /// `tap 2 untapped Beast you control`: how many permanents the
    /// `sacrifice` filter chooses; 0 and 1 are one.
    pub count: u32,
    /// `exile 2 cards from graveyard`, `exile creature card from
    /// graveyard`, `exile X creature cards from graveyard`.
    pub exile_cards: Option<Box<ExileCards>>,
    /// "Activate only once each turn."
    pub per_turn: u8,
    /// `reduced {1} each Town you control`: "This ability costs {1} less to
    /// activate for each Town you control."
    pub reduce: Option<Box<(ManaCost, ReduceBy)>>,
    /// `if <condition>`, `during your upkeep`: "Activate only if ..."
    /// (CR 602.5b).
    pub conditions: Vec<StaticCond>,
    /// `once ever`: "Activate only once." (for as long as the source is the
    /// same object).
    pub once_ever: bool,
    /// `any player`: "Any player may activate this ability."; `opponents
    /// only`: "Only your opponents may activate this ability." (CR 602.1).
    pub activators: Option<Who>,
    /// The restrictions (`sorcery`, `once`, conditions) in the order
    /// written; printed as one sentence in that order. Empty: sorcery,
    /// then once.
    pub restrict: Vec<Restrict>,
    /// `boast {1}{W}: ...`, `exhaust`, `power-up`: the keyword printed
    /// before the cost ("Boast — {1}{W}: ..."), which adds its rules.
    pub keyword: Option<antikythera_core::card::ActivatedKeyword>,
    /// The order the parts were written in, which is the order printed
    /// (Oracle has no fixed one); empty means mana, tap, sacrifice,
    /// discard, life.
    pub order: Vec<CostItem>,
    /// `reveal hand`: "reveal your hand" (an alternative cost).
    pub reveal_hand: bool,
    /// `reveal this`: "Reveal this card from your hand" (forecast, CR
    /// 702.57a): the ability is activated from the hand.
    pub reveal_this: bool,
    /// `blight 1`: "Blight 1" (CR 701.68a).
    pub blight: u32,
    /// `behold Kithkin`, `behold and exile Elf`, `behold 3 Elemental`,
    /// `may behold Dragon` (CR 701.69a).
    pub behold: Option<Box<Behold>>,
    /// `collect evidence 3`: "Collect evidence 3" (CR 701.59a).
    pub evidence: u32,
    /// `forage`: "Forage" (CR 701.61a).
    pub forage: bool,
    /// `waterbend {3}`: "Waterbend {3}" (CR 701.67a): the mana's generic
    /// part may be paid by tapping artifacts and creatures.
    pub waterbend: bool,
    /// `convoke` (an activated ability's): "For each mana in this
    /// ability's activation cost, you may tap an untapped creature you
    /// control rather than pay that mana." (Heirloom Epic), printed after
    /// the effects.
    pub convoke: bool,
    /// `exert this`: "Exert this creature" (CR 701.43a).
    pub exert: bool,
    /// `discard hand`: "Discard your hand".
    pub discard_hand: bool,
    /// `sacrifice all land you control`: "Sacrifice all lands you
    /// control", the `sacrifice` filter's every permanent (Tomb of Urami,
    /// Soulblast).
    pub sacrifice_all: bool,
    /// `pay x life`: "pay X life" (a spell's additional cost, X announced
    /// as it is cast).
    pub life_x: bool,
    /// `pay half life`: "Pay half your life, rounded up".
    pub half_life: bool,
    /// `put 1 -1/-1 counter on creature you control`: "Put a -1/-1 counter
    /// on a creature you control", blight's older wording.
    pub blight_put: bool,
    /// `blight X` (a spell's additional cost): "blight X. X can't be
    /// greater than the greatest toughness among creatures you control."
    pub blight_x: bool,
    /// `put 1 card an opponent owns from exile into graveyard`: "Put a
    /// card an opponent owns from exile into that player's graveyard".
    pub process: u32,
    /// `remove 1 +1/+1 counter from creature you control`: the
    /// `remove_counters` from a creature the payer controls.
    pub remove_from_creature: bool,
    /// `remove 1 time counter from permanent you control or suspended card
    /// you own` (Rift Elemental).
    pub remove_time: bool,
    /// `remove 2 +1/+1 counters from among artifact you control`,
    /// `remove 6 counters from among creature you control`: the
    /// `remove_counters` from among the payer's matching permanents.
    pub remove_among: Option<Filter>,
    /// `remove 1 counter from a permanent you control`: "Remove a counter
    /// from a permanent you control" (Power Conduit), the same as `remove
    /// 1 counter from among permanent you control`; wording only.
    pub remove_from_one: bool,
    /// `sacrifice any number creature` (1): "sacrifice any number of
    /// creatures"; `may sacrifice any number Spirit` (2): "you may
    /// sacrifice any number of Spirits".
    pub sacrifice_any: u8,
    /// `remove X ki counters from this`: "Remove X ki counters from this
    /// creature", X the ability's.
    pub remove_x: bool,
    /// `sacrifice 3 artifact token with different names`: "Sacrifice three
    /// artifact tokens with different names".
    pub different_names: bool,
    /// `remove any number +1/+1 counters from this` (with `remove_x`):
    /// "Remove any number of +1/+1 counters from ~", the ability's X
    /// called "that many" in its effects. Wording only.
    pub remove_any: bool,
    /// `remove one or more +1/+1 counters from this` (with `remove_x` and
    /// `x_not_zero`): "Remove one or more +1/+1 counters from ~". Wording
    /// only.
    pub remove_one_or_more: bool,
    /// `remove all charge counters from this`: "Remove all charge
    /// counters from this artifact", the ability's X every counter of
    /// that kind on it (CR 602.2b), called "that much" in its effects and
    /// counted by `charge counters removed this way`.
    pub remove_all: bool,
    /// `{Q}`: the untap symbol.
    pub untap: bool,
    /// `mill 1 card`: "Mill a card" (CR 701.17a).
    pub mill: u32,
    /// `sacrifice green creature plus white creature plus blue creature`,
    /// `sacrifice this plus creature you control`: the other permanents
    /// the one sacrifice part takes ("Sacrifice a green creature, a white
    /// creature, and a blue creature", "Sacrifice this land and a creature
    /// you control"); with `sac_also_part`, a part of its own after a
    /// permanent part of another kind (`tap 2 untapped creature you
    /// control, sacrifice this`: "Tap two untapped creatures you control,
    /// Sacrifice this land").
    pub sac_also: Vec<Filter>,
    pub sac_also_part: bool,
    /// `exile top 10 cards of library`: "Exile the top ten cards of your
    /// library".
    pub exile_top: u32,
    /// `put 1 card from hand on top of library` (with `discard` 1): "Put a
    /// card from your hand on top of your library".
    pub hand_to_top: bool,
    /// `put this on bottom of library`: "Put this creature on the bottom
    /// of its owner's library".
    pub bottom_this: bool,
    /// `return this to hand`: "Return this enchantment to its owner's
    /// hand" (Chthonian Nightmare).
    pub return_this: bool,
    /// `pay X energy`: "Pay X {E}" (Chthonian Nightmare).
    pub energy_x: bool,
}

/// `behold Kithkin`: "behold a Kithkin" (CR 701.69a); `and exile`: "and
/// exile it"; `may` (a spell's additional cost): "you may behold a
/// Dragon", an optional additional cost.
#[derive(Clone, Eq, PartialEq, Debug, Serialize)]
#[allow(clippy::struct_excessive_bools)] // independent wording flags
pub struct Behold {
    pub filter: Filter,
    pub n: u32,
    pub exile: bool,
    pub optional: bool,
    /// `reveal Kithkin card`: "reveal a Kithkin card from your hand", a
    /// card from the hand only.
    pub reveal: bool,
    /// `reveal X red cards`: "Reveal X red cards from your hand", X the
    /// ability's.
    pub x: bool,
    /// `reveal blue card in hand`: "Reveal a blue card in your hand"
    /// (Dragon's Eye Savants) for "from your hand". Wording only.
    pub in_hand: bool,
    /// `choose or reveal creature`: "choose a creature you control or
    /// reveal a creature card from your hand" (`Behold::strongest`).
    pub choose: bool,
    /// `choose or warped exiled creature`: "choose a creature you control
    /// or a warped creature card you own in exile" (`Behold::warped`).
    pub warped: bool,
}

/// A cost exiling cards from the graveyard: `n` (or X) cards matching
/// `filter`.
#[derive(Clone, Eq, PartialEq, Debug, Serialize)]
#[allow(clippy::struct_excessive_bools)] // independent cost options
pub struct ExileCards {
    pub n: u32,
    pub x: bool,
    pub filter: Option<Filter>,
    /// `exile top 3 black cards from graveyard`: "the top three black
    /// cards of your graveyard".
    pub top: bool,
    /// `exile any number black cards from graveyard with 15 symbols`:
    /// "Exile any number of black cards from your graveyard with fifteen
    /// or more black mana symbols among their mana costs" (Baron Helmut
    /// Zemo; `Cost::exile_pips`, of the filter's color); `n` is 0.
    pub pips: Option<u8>,
    /// `exile one or more creature cards from graveyard` (with `x`):
    /// "Exile one or more creature cards from your graveyard"
    /// (Corpseweft), X at least 1 (`Cost::x_not_zero`).
    pub one_or_more: bool,
    /// `exile Fungus card from a graveyard`: "Exile a Fungus card from a
    /// graveyard" (Thelon of Havenwood), any player's.
    pub any: bool,
}

#[derive(Copy, Clone, Eq, PartialEq, Debug, Serialize)]
pub enum CostItem {
    /// `exile 2 cards from graveyard`.
    ExileCards,
    RemoveCounters,
    PutCounters,
    /// `from graveyard`: activated from the graveyard (printed nowhere;
    /// the effect says "this card from your graveyard").
    FromGraveyard,
    /// `from exile`: activated from exile (printed nowhere).
    FromExile,
    Energy,
    Exile,
    Mana,
    Tap,
    /// `{Q}`.
    Untap,
    Sacrifice,
    Discard,
    Life,
    /// `reveal hand`: "reveal your hand".
    RevealHand,
    /// `reveal this`: "Reveal this card from your hand".
    RevealThis,
    /// `reveal this card`: "Reveal this card from your hand" on a creature
    /// card, for `reveal this`'s "this creature" (Sky Hussar).
    RevealThisCard,
    /// `blight 1`.
    Blight,
    /// `behold Kithkin`.
    Behold,
    /// `collect evidence 3`.
    Evidence,
    /// `forage`.
    Forage,
    /// `exert this`.
    Exert,
    /// `discard hand`.
    DiscardHand,
    /// `put 1 card an opponent owns from exile into graveyard`.
    Process,
    /// `reveal chosen type`: "Reveal the creature type you chose" (A
    /// Killer Among Us): the secret choice is shown to every player.
    RevealChosen,
    /// `mill 1 card`.
    Mill,
    /// `exile top 10 cards of library`.
    ExileTop,
    /// `put 1 card from hand on top of library`.
    HandToTop,
    /// `put this on bottom of library`.
    BottomThis,
    /// `return this to hand`.
    ReturnThis,
    /// `tap power 10`.
    TapPower,
    /// `sacrifice this` after a permanent part of another kind
    /// (`Cost::sac_also_part`).
    SacAlso,
    /// `part <words>`: a part few cards ask for.
    Part(antikythera_core::card::CostPart),
}

#[derive(Clone, Eq, PartialEq, Debug, Serialize)]
#[allow(clippy::large_enum_variant)] // a syntax tree, not a hot structure
pub enum SacCost {
    This,
    Filter(Filter),
    /// `sacrifice granter`: "Sacrifice Blazing Torch", the Aura or
    /// Equipment granting the ability.
    Granter,
}

/// Craft's materials (`Mechanic::Craft`, CR 702.167a).
#[derive(Clone, Eq, PartialEq, Debug, Serialize)]
pub struct CraftMaterials {
    /// One material for each filter (`count` of each when there is one
    /// filter); none is any object ("one or more").
    pub filters: Vec<Filter>,
    /// How many of the single filter: `2 creature` is two.
    pub count: u8,
    /// "or more": any number more like the last.
    pub more: bool,
}

/// A keyword whose cost isn't mana alone (`Mechanic::KeywordCost`):
/// "Evoke—Exile a white card from your hand.", "Entwine—Sacrifice three
/// lands.", "Escalate—Discard a card.", "Freerunning—Return a blue
/// creature you control to its owner's hand."
#[derive(Clone, Copy, Eq, PartialEq, Debug, Serialize)]
pub enum CostKeyword {
    Evoke,
    Entwine,
    Escalate,
    Freerunning,
    /// "Eternalize—{2}{W}{W}, Discard a card." (CR 702.129a, Sunscourge
    /// Champion): written `eternalize {2}{W}{W}, discard 1 card`.
    Eternalize,
    /// "Replicate—Pay {E}{E}{E}." (Reiterating Bolt): energy only.
    Replicate,
}

impl CostKeyword {
    /// The DSL word, `evoke`.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            CostKeyword::Evoke => "evoke",
            CostKeyword::Entwine => "entwine",
            CostKeyword::Escalate => "escalate",
            CostKeyword::Freerunning => "freerunning",
            CostKeyword::Eternalize => "eternalize",
            CostKeyword::Replicate => "replicate",
        }
    }

    /// The printed keyword, "Evoke".
    #[must_use]
    pub fn oracle(self) -> &'static str {
        match self {
            CostKeyword::Evoke => "Evoke",
            CostKeyword::Entwine => "Entwine",
            CostKeyword::Escalate => "Escalate",
            CostKeyword::Freerunning => "Freerunning",
            CostKeyword::Eternalize => "Eternalize",
            CostKeyword::Replicate => "Replicate",
        }
    }

    #[must_use]
    pub fn from_word(w: &str) -> Option<CostKeyword> {
        Some(match w {
            "evoke" => CostKeyword::Evoke,
            "entwine" => CostKeyword::Entwine,
            "escalate" => CostKeyword::Escalate,
            "freerunning" => CostKeyword::Freerunning,
            "eternalize" => CostKeyword::Eternalize,
            "replicate" => CostKeyword::Replicate,
            _ => return None,
        })
    }
}

/// An activation restriction, in the order written and printed ("Activate
/// only if ... and only as a sorcery").
#[derive(Copy, Clone, Eq, PartialEq, Debug, Serialize)]
pub enum Restrict {
    Sorcery,
    /// `instant`: "Activate only as an instant." on a mana ability (Diamond
    /// Lion): not while a cost is being paid (CR 605.3a), only with
    /// priority. Only on a mana ability payment doesn't use (one that
    /// discards the hand, say), which the engine offers only with priority
    /// anyway; wording only.
    Instant,
    Once,
    /// `once ever`: "only once" (not each turn).
    OnceEver,
    /// `Cost::conditions[i]`.
    Cond(usize),
}

/// `Ability::ActivatedOr`'s second cost: `cost` with its last part (a
/// sacrifice, a discard, or life) replaced by `other` (one such part).
/// `None` when either isn't of that shape.
pub fn or_cost_second(cost: &Cost, other: &Cost) -> Option<Cost> {
    fn part_only(c: &Cost) -> Option<CostItem> {
        let [item] = c.order.as_slice() else {
            return None;
        };
        let bare = Cost {
            order: c.order.clone(),
            sacrifice: c.sacrifice.clone(),
            chosen: c.chosen,
            discard: c.discard,
            discard_filter: c.discard_filter.clone(),
            discard_random: c.discard_random,
            life: c.life,
            ..Cost::default()
        };
        (matches!(
            item,
            CostItem::Sacrifice | CostItem::Discard | CostItem::Life
        ) && bare == *c)
            .then_some(*item)
    }
    // "{3}, {T} or {U}, {T}: ..." (Crystal Shard): two whole costs of mana
    // and {T}, the second the other ability's.
    let mana_tap = |c: &Cost| {
        c.order.first() == Some(&CostItem::Mana)
            && *c
                == Cost {
                    mana: c.mana.clone(),
                    tap: c.tap,
                    order: c.order.clone(),
                    ..Cost::default()
                }
    };
    if mana_tap(cost) && mana_tap(other) {
        return Some(other.clone());
    }
    part_only(other)?;
    let mut out = cost.clone();
    match out.order.pop()? {
        CostItem::Sacrifice => {
            out.sacrifice = None;
            out.chosen = antikythera_core::card::ChosenCost::default();
        }
        CostItem::Discard => {
            out.discard = 0;
            out.discard_filter = None;
            out.discard_random = false;
        }
        CostItem::Life => out.life = 0,
        _ => return None,
    }
    if other.sacrifice.is_some() {
        if out.sacrifice.is_some() {
            return None;
        }
        out.sacrifice.clone_from(&other.sacrifice);
        out.chosen = other.chosen;
    }
    if other.discard > 0 {
        if out.discard > 0 {
            return None;
        }
        out.discard = other.discard;
        out.discard_filter.clone_from(&other.discard_filter);
        out.discard_random = other.discard_random;
    }
    out.life += other.life;
    out.order.extend(other.order.iter().copied());
    Some(out)
}
