//! Stack records: what a spell or ability on the stack is and how it got
//! there. An ability object's `StackAbility`; triggers that wait for the
//! stack (`PendingTrigger`, `DelayedTrigger`); how a spell was cast
//! (`CastInfo`, `AltCast`), the mana spent on it (`SpentMana`) and the
//! cards spliced onto it (`Spliced`). The stack itself is
//! `GameState::stack`, a list of object ids. `state` re-exports
//! everything here.

use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use super::{Chosen, Zone};
use crate::card::{AbilityId, CardRef};
use crate::ids::{ObjId, PlayerId, Timestamp};

/// What an ability object on the stack is an instance of.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug)]
pub struct StackAbility {
    pub ability: AbilityId,
    /// The object the ability came from, by the id it had when it triggered
    /// (possibly no longer on the battlefield; see `GameState::lki`).
    pub source: ObjId,
    /// The source's definition at that time (a copy's copied card), for
    /// naming the ability once the source is gone.
    pub def: CardRef,
    /// The object whose action triggered it, if any.
    pub trigger_obj: Option<ObjId>,
    /// The player whose action triggered it, if any.
    pub trigger_player: Option<PlayerId>,
    /// The amount of the triggering event (damage dealt), for "that much".
    pub trigger_amount: u32,
}

/// A triggered ability that has triggered but is not yet on the stack
/// (CR 603.3).
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug)]
pub struct PendingTrigger {
    pub controller: PlayerId,
    pub ability: StackAbility,
    pub timestamp: Timestamp,
    /// A second object of the triggering event, when the ability refers to
    /// both: "that Aura" of `TriggerSpec::AuraAttachedTo` (Eriette, the
    /// Beguiler), whose triggering object is the enchanted permanent. On
    /// the stack it is kept in `GameState::trigger_others`, off
    /// `GameObject`.
    pub trigger_other: Option<ObjId>,
}

/// A delayed triggered ability (CR 603.7): created by an effect, triggers
/// once at the next matching step or event, then ceases to exist.
#[derive(Copy, Clone, Debug)]
pub struct DelayedTrigger {
    pub controller: PlayerId,
    pub ability: StackAbility,
    /// "When that creature dies this turn": ends at cleanup if it hasn't
    /// triggered (CR 603.7c).
    pub this_turn: bool,
    /// "... for the rest of the game" (paradigm, CR 702.192a): it stays
    /// after it triggers.
    pub forever: bool,
    /// "When this artifact leaves the battlefield this turn, destroy that
    /// creature" (War Barge), "Exile those tokens when Mysterio leaves the
    /// battlefield": it is about another object but its event is the
    /// source leaving the battlefield (`Effect::Delayed::watch_source`).
    pub watch_source: bool,
    /// The turn it was created in: "At the beginning of the end step on
    /// your next turn" (`TriggerSpec::OnNextTurn`) waits for a later turn.
    pub turn: u32,
    /// How long a `this_turn` one lasts past this turn's cleanup step.
    pub until: DelayedUntil,
    /// What the ability that created it chose as it resolved ("Choose a
    /// card name. Whenever a creature with the chosen name deals combat
    /// damage to a player this turn, ...", The Clone Saga): its filters'
    /// "chosen" when the source chose nothing of its own.
    pub chosen: Chosen,
}

/// `DelayedTrigger::turn` of a delayed trigger waiting for the extra turn
/// at index `i` of `GameState::extra_turns` to begin
/// (`TriggerSpec::ThatExtraTurnStep`): bound to that turn's number as it
/// begins.
#[must_use]
pub fn extra_turn_anchor(i: usize) -> u32 {
    u32::MAX - u32::try_from(i).unwrap_or(0)
}

/// `DelayedTrigger::turn` of a delayed trigger waiting for the combat phase
/// the `n`th World at War adds (`GameState::late_combats`).
#[must_use]
pub fn late_combat_anchor(n: u32) -> u32 {
    (1 << 31) + n
}

/// How long a delayed trigger that triggers on every matching event lasts
/// (CR 603.7c, 611.2b).
#[derive(Copy, Clone, Eq, PartialEq, Debug, Default)]
pub enum DelayedUntil {
    /// "... this turn", "Until end of turn, whenever ...": the cleanup
    /// step ends it.
    #[default]
    ThisTurn,
    /// "Until your next turn, whenever ...": ends as its controller's next
    /// turn begins.
    YourNextTurn,
    /// "Until the end of your next turn, whenever ...": ends with the
    /// cleanup step of its controller's next turn.
    EndOfYourNextTurn,
    /// "For as long as this creature remains tapped, ... at the beginning
    /// of each of your draw steps, ..." (Giant Oyster; CR 611.2b): ends as
    /// its source untaps or leaves the battlefield, or the object it is
    /// about leaves.
    WhileSourceTapped,
    /// An ability an exiled card has gained (Cosima, God of the Voyage):
    /// while its source, that card, is in exile.
    WhileSourceExiled,
}

/// How a spell was cast (on the stack; `Suspend` stays with the permanent
/// for its haste), or what an exiled card waits for.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Default, Serialize, Deserialize)]
pub enum AltCast {
    #[default]
    None,
    /// Cast from its owner's hand (rebound, CR 702.88a).
    Hand,
    /// Cast for its madness cost (CR 702.35).
    Madness,
    /// Cast for its foretell cost (CR 702.143).
    Foretell,
    /// Cast without paying its mana cost (cascade, rebound).
    Free,
    /// Cast without paying its mana cost as the last time counter was
    /// removed; a creature has haste (CR 702.62a).
    Suspend,
    /// Cast from the graveyard with escape (CR 702.138); kept by the
    /// permanent ("escapes with").
    Escape,
    /// The same with escape a permanent gives a card that has escape of its
    /// own (Underworld Breach): for its mana cost and the grant's number of
    /// other cards. The permanent it becomes keeps `Escape`.
    GrantedEscape,
    /// Cast for a harmonize cost given to a card with one of its own
    /// (Songcrafter Mage; CR 702.180a): its mana cost.
    GrantedHarmonize,
    /// Cast from the graveyard for its mayhem cost, the turn it was
    /// discarded.
    Mayhem,
    /// In exile: discarded with madness, waiting for its trigger.
    MadnessExiled,
    /// In exile: foretold, castable on a later turn.
    Foretold,
    /// In exile: plotted (CR 702.170a), castable free as a sorcery on a
    /// later turn.
    Plotted,
    /// In exile: suspended, with time counters.
    Suspended,
    /// In exile: rebounding, castable at its owner's next upkeep.
    Rebounding,
    /// Cast for its dash cost (CR 702.109a); kept by the permanent, which
    /// has haste.
    Dash,
    /// Cast for its warp cost (CR 702.185a); kept by the permanent ("if
    /// that creature was cast for its warp cost").
    Warp,
    /// Cast for its sneak cost (CR 702.190a); kept by the permanent, which
    /// enters tapped and attacking.
    Sneak,
    /// Cast for its impending cost (CR 702.176a); kept by the permanent,
    /// which enters with time counters and isn't a creature while it has
    /// one.
    Impending,
    /// Cast for its web-slinging cost (CR 702.188a); kept by the
    /// permanent ("if it was cast using web-slinging").
    WebSlinging,
    /// Cast from the graveyard for its harmonize cost (CR 702.180a); the
    /// spell is exiled as it leaves the stack (`CastInfo::flashback`).
    Harmonize,
    /// Cast for the alternative cost its own text offers (CR 118.9, "rather
    /// than pay this spell's mana cost").
    AltCost,
    /// Cast for its bestow cost (CR 702.103a): an Aura spell.
    Bestow,
    /// Cast for its mutate cost (CR 702.140a): a mutating creature spell.
    Mutate,
    /// Cast for its overload cost (CR 702.96a): "each" for "target".
    Overload,
    /// Cast for its awaken cost (CR 702.113a).
    Awaken,
    /// Cast transformed from the graveyard for its disturb cost (CR
    /// 702.146a): the spell is the back face.
    Disturb,
    /// Cast for its miracle cost (CR 702.94a), from the hand.
    Miracle,
    /// A permanent cast for its prowl cost (CR 702.76a, the card's
    /// alternative cost): "if its prowl cost was paid".
    Prowl,
    /// A permanent cast for its blitz cost (CR 702.152a, the card's
    /// alternative cost): it has haste and "When this creature dies, draw
    /// a card", and is sacrificed at the beginning of the next end step.
    Blitz,
    /// In exile: airbent (CR 701.65a), castable by its owner for {2}
    /// rather than its mana cost for as long as it remains exiled.
    Airbent,
    /// Cast for {2} rather than its mana cost after it was airbent.
    Airbend,
    /// Cast without paying its mana cost, and exiled instead of put into
    /// its owner's graveyard ("If that spell would be put into your
    /// graveyard, exile it instead", CR 614.1a).
    FreeExile,
    /// Cast from the graveyard for a flashback cost given to a card with
    /// flashback of its own (CR 702.34a); exiled as it leaves the stack
    /// (`CastInfo::flashback`). A card without its own is `None`.
    Flashback,
    /// Cast from the graveyard with retrace a permanent gives it (CR
    /// 702.81a, 113.6b): its mana cost and a land card discarded.
    Retrace,
    /// Cast from the graveyard with jump-start a permanent gives it (CR
    /// 702.133a, 113.6b): its mana cost and a card discarded; exiled as
    /// it leaves the stack (`CastInfo::flashback`).
    JumpStart,
    /// Cast from the graveyard with beam me up a permanent gives it
    /// (Scotty, Miracle Worker; CR 113.6b): its mana cost and a creature
    /// returned to its owner's hand; exiled as it leaves the stack
    /// (`CastInfo::flashback`).
    BeamMeUp,
    /// Cast from the top of the library paying life equal to its mana
    /// value rather than its mana cost (Bolas's Citadel, Gwenom; CR 118.9,
    /// 119.4): X is 0.
    PayLife,
    /// Cast from exile by an effect "by discarding a card rather than
    /// paying its mana cost" (The Infamous Cruelclaw; CR 118.9): X is 0,
    /// and a card is discarded as a cost.
    DiscardCost,
    /// Cast from exile by an effect "by paying an amount of {E} equal to
    /// its mana value rather than paying its mana cost" (Amped Raptor; CR
    /// 118.9, 107.14): X is 0, and that much energy is paid.
    PayEnergy,
    /// Cast by an effect "by paying {1} rather than paying its mana cost"
    /// (Jadzi, Oracle of Arcavios; CR 118.9): X is 0, and {1} is paid.
    PayOne,
    /// Cast for an alternative cost a static ability gives the spells its
    /// controller casts (`SpellGrant::alt`, CR 118.9: "You may pay
    /// {W}{U}{B}{R}{G} rather than pay the mana cost for spells you
    /// cast."): X is 0.
    Granted,
    /// Cast from exile "by waterbending {X} rather than paying its mana
    /// cost, where X is its mana value" (Hama, the Bloodbender; CR 118.9,
    /// 701.67a): that much generic mana, which the caster's untapped
    /// artifacts and creatures may each pay {1} of; the spell's X is 0.
    Waterbend,
}

impl AltCast {
    /// Whether the mana cost isn't paid, so an {X} in it is 0 (CR 107.3b).
    pub const fn x_is_zero(self) -> bool {
        matches!(
            self,
            Self::Free
                | Self::Suspend
                | Self::FreeExile
                | Self::PayLife
                | Self::PayEnergy
                | Self::PayOne
                | Self::DiscardCost
                | Self::Airbend
                | Self::Waterbend
                | Self::Granted
        )
    }

    /// The way cards ask about ("escaped"), and the permanent keeps:
    /// escape given to the card is escape (CR 702.138b).
    #[must_use]
    pub const fn kept(self) -> Self {
        match self {
            AltCast::GrantedEscape => AltCast::Escape,
            AltCast::GrantedHarmonize => AltCast::Harmonize,
            alt => alt,
        }
    }
}

#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Default)]
pub struct SpentMana {
    /// Indexed by `Color as usize`.
    pub colored: [u8; 5],
    pub colorless: u8,
    pub treasure: u8,
    /// Mana Caves made (Bat Colony).
    pub cave: u8,
    /// Mana snow permanents made ({S}, CR 107.4h).
    pub snow: u8,
    /// Mana creatures made ("mana from creatures", Inga and Esika).
    pub creature: u8,
    /// The colors of the mana snow permanents made, a bit per `Color as
    /// usize` ("if {S} of any of that spell's colors was spent", Boreal
    /// Outrider).
    pub snow_colors: u8,
}

impl SpentMana {
    /// How much of the spent mana was of this kind.
    pub fn count(&self, kind: crate::card::SpentKind) -> u32 {
        use crate::card::SpentKind;
        match kind {
            SpentKind::Color(c) => u32::from(self.colored[c as usize]),
            SpentKind::Treasure => u32::from(self.treasure),
            SpentKind::Snow => u32::from(self.snow),
            SpentKind::Creature => u32::from(self.creature),
            // Judged with the spell's colors (`condition_for`).
            SpentKind::SnowOfItsColors => u32::from(self.snow_colors != 0),
            SpentKind::Colorless => u32::from(self.colorless),
            SpentKind::SameColor => u32::from(self.colored.iter().copied().max().unwrap_or(0)),
            SpentKind::Colors => self.colors(),
            SpentKind::Total => {
                self.colored.iter().map(|n| u32::from(*n)).sum::<u32>() + u32::from(self.colorless)
            }
        }
    }

    /// The number of colors among the spent mana (converge).
    pub fn colors(&self) -> u32 {
        u32::try_from(self.colored.iter().filter(|n| **n > 0).count()).unwrap_or(0)
    }

    /// Add what a payment took from the pool: `before` less `after`.
    pub fn add_paid(&mut self, before: &crate::mana::ManaPool, after: &crate::mana::ManaPool) {
        for (i, slot) in self.colored.iter_mut().enumerate() {
            let n = before.colored[i].saturating_sub(after.colored[i]);
            *slot = slot.saturating_add(u8::try_from(n).unwrap_or(u8::MAX));
        }
        let n = before.colorless.saturating_sub(after.colorless);
        self.colorless = self
            .colorless
            .saturating_add(u8::try_from(n).unwrap_or(u8::MAX));
    }

    /// Take out what wasn't mana (`GameState::helped`).
    pub fn take_out(&mut self, helped: &crate::mana::ManaPool) {
        let less = |a: u8, n: u32| a.saturating_sub(u8::try_from(n).unwrap_or(u8::MAX));
        for (slot, n) in self.colored.iter_mut().zip(helped.colored) {
            *slot = less(*slot, n);
        }
        self.colorless = less(self.colorless, helped.colorless);
    }
}

/// A spell's chosen mode (CR 700.2, the low six bits) and cast flags:
/// kicked (CR 702.33c; kept by the permanent it becomes, for "if it was
/// kicked") and cast with flashback (CR 702.34a; exiled as it leaves the
/// stack), then how many times its multikicker cost and its replicate cost
/// were paid. `GameObject` stays within its size bound.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Default, Serialize, Deserialize)]
pub struct CastInfo(u32, u8, u8);

impl CastInfo {
    /// Cast with its offspring cost paid (CR 702.175a); kept by the
    /// permanent, for its trigger.
    const OFFSPRING: u32 = 0x100;
    /// Bargained (CR 702.166b); kept by the permanent ("if it was
    /// bargained").
    const BARGAINED: u32 = 0x200;
    /// Cast paying the second of its two additional costs ("sacrifice a
    /// creature or pay {3}", CR 601.2b).
    const OTHER_COST: u32 = 0x8000;
    /// Conspired (CR 702.78a): two creatures are tapped with its costs,
    /// and it is copied.
    const CONSPIRED: u32 = 0x2000;
    /// A copy of a spell (CR 707.10): not cast, and ceases to exist as it
    /// leaves the stack (CR 704.5e).
    const COPY: u32 = 0x4000;
    /// Cast any time a sorcery couldn't have been (CR 307.1), by a card
    /// whose permanent is then sacrificed at the next cleanup step (Spider
    /// Climb).
    const INSTANT_TIMING: u32 = 0x1_0000;
    /// The definition's `cast_snapshot` condition held as it was cast.
    const AS_CAST: u32 = 0x2_0000;
    /// Cast using teamwork: creatures with enough total power tapped with
    /// its costs (an optional additional cost, CR 601.2b).
    const TEAMWORK: u32 = 0x8_0000;
    /// Its optional additional cost (`CardDef::optional_cost`) paid; kept
    /// by the permanent ("if evidence was collected").
    const OPTIONAL_PAID: u32 = 0x1000_0000;
    /// Its behold cost was paid ("If a Dragon was beheld", CR 701.69).
    const BEHELD: u32 = 0x2000_0000;
    /// `BEHELD` only because its caster controlled such a permanent as it
    /// was cast ("if you revealed a Dragon card or controlled a Dragon as
    /// you cast this spell"): not so of a copy.
    const CONTROLLED: u32 = 0x4_0000;
    const KICKED: u32 = 0x40;
    const FLASHBACK: u32 = 0x80;
    /// Cast as an adventure (CR 715.3) on the stack; "on an adventure" in
    /// exile.
    const ADVENTURE: u32 = 0x20;
    /// Cast with its buyback cost paid (CR 702.27): to its owner's hand as
    /// it resolves.
    const BUYBACK: u32 = 0x10;
    /// Cast for its evoke cost (CR 702.74); kept by the permanent.
    const EVOKED: u32 = 0x08;
    const MODE: u32 = 0x07;
    /// The mode's fourth bit (modes 8 to 15: pawprint combinations, CR
    /// 700.2i).
    const MODE_HIGH: u32 = 0x4000_0000;
    /// The mode's fifth bit (modes 16 to 31: "choose one or more" with
    /// five modes, Casualties of War).
    const MODE_TOP: u32 = 0x8000_0000;
    /// The mode's sixth bit (thirty-five sets of modes: Planewide
    /// Celebration).
    const MODE_SIXTH: u32 = 0x10_0000;
    /// Cast at all, and from where (CR 601.2a); kept by the permanent ("if
    /// you cast it from your hand").
    const CAST_MASK: u32 = 0x1C00;
    const CAST_HAND: u32 = 0x0400;
    const CAST_GRAVEYARD: u32 = 0x0800;
    const CAST_ELSEWHERE: u32 = 0x1000;
    /// Not cast: a permanent put onto the battlefield from a graveyard, or
    /// from exile ("if it entered from a graveyard", CR 603.6a). Two of
    /// `CAST_MASK`'s unused combinations, so no bit of their own.
    const ENTERED_GRAVEYARD: u32 = Self::CAST_HAND | Self::CAST_GRAVEYARD;
    const ENTERED_EXILE: u32 = Self::CAST_HAND | Self::CAST_ELSEWHERE;
    /// Cast from a library (the top card: "you may cast spells from the
    /// top of your library"), another unused combination.
    const CAST_LIBRARY: u32 = Self::CAST_GRAVEYARD | Self::CAST_ELSEWHERE;
    /// A card put into a graveyard from the battlefield ("that was put
    /// there from the battlefield this turn"), the last unused
    /// combination: what the card in the graveyard remembers (CR 400.7).
    const FROM_BATTLEFIELD: u32 = Self::CAST_MASK;
    /// Not cast: a permanent put onto the battlefield from a library ("if
    /// it entered from your library", Fblthp, the Lost). The same bits as
    /// `FROM_BATTLEFIELD`, which only a card in a graveyard is asked about;
    /// a permanent's are set as it enters.
    const ENTERED_LIBRARY: u32 = Self::FROM_BATTLEFIELD;

    /// A card put into a graveyard from a library, and one that was milled
    /// (CR 701.13a). The bits of a permanent that entered from a graveyard
    /// or from exile: only a card in a graveyard is asked about these.
    const FROM_LIBRARY: u32 = Self::ENTERED_GRAVEYARD;
    const MILLED: u32 = Self::ENTERED_EXILE;

    /// Whether a card in a graveyard was put there from a library.
    pub const fn from_library(self) -> bool {
        matches!(self.0 & Self::CAST_MASK, Self::FROM_LIBRARY | Self::MILLED)
    }

    /// Whether a card in a graveyard was milled.
    pub const fn milled(self) -> bool {
        self.0 & Self::CAST_MASK == Self::MILLED
    }

    /// A card put into a graveyard from a library, by milling or not.
    pub fn set_from_library(&mut self, milled: bool) {
        let bits = if milled {
            Self::MILLED
        } else {
            Self::FROM_LIBRARY
        };
        self.0 = (self.0 & !Self::CAST_MASK) | bits;
    }

    /// The zone the spell was cast from, `None` if it wasn't cast (a copy,
    /// a permanent put onto the battlefield); zones other than the hand,
    /// a graveyard and a library read as `Zone::Exile`.
    pub const fn cast_from(self) -> Option<Zone> {
        match self.0 & Self::CAST_MASK {
            Self::CAST_HAND => Some(Zone::Hand),
            Self::CAST_GRAVEYARD => Some(Zone::Graveyard),
            Self::CAST_LIBRARY => Some(Zone::Library),
            Self::CAST_ELSEWHERE => Some(Zone::Exile),
            _ => None,
        }
    }

    /// The zone a permanent was put onto the battlefield from without
    /// being cast: a graveyard, exile or a library (`None` otherwise, and
    /// for one that was cast; CR 400.7, a new object remembers only this).
    /// Asked of a permanent only: a card in a graveyard put there from the
    /// battlefield reads as from a library.
    pub const fn entered_from(self) -> Option<Zone> {
        match self.0 & Self::CAST_MASK {
            Self::ENTERED_GRAVEYARD => Some(Zone::Graveyard),
            Self::ENTERED_EXILE => Some(Zone::Exile),
            Self::ENTERED_LIBRARY => Some(Zone::Library),
            _ => None,
        }
    }

    /// Whether a card in a graveyard was put there from the battlefield.
    pub const fn from_battlefield(self) -> bool {
        self.0 & Self::CAST_MASK == Self::FROM_BATTLEFIELD
    }

    /// A permanent entering from `zone` without being cast: graveyard,
    /// exile and a library are remembered, other zones nothing; a card put
    /// into a graveyard from the battlefield remembers that.
    pub fn set_entered_from(&mut self, zone: Zone) {
        let bits = match zone {
            Zone::Graveyard => Self::ENTERED_GRAVEYARD,
            Zone::Exile => Self::ENTERED_EXILE,
            Zone::Library => Self::ENTERED_LIBRARY,
            Zone::Battlefield => Self::FROM_BATTLEFIELD,
            _ => 0,
        };
        self.0 = (self.0 & !Self::CAST_MASK) | bits;
    }

    pub fn set_cast_from(&mut self, zone: Zone) {
        let bit = match zone {
            Zone::Hand => Self::CAST_HAND,
            Zone::Graveyard => Self::CAST_GRAVEYARD,
            Zone::Library => Self::CAST_LIBRARY,
            _ => Self::CAST_ELSEWHERE,
        };
        self.0 = (self.0 & !Self::CAST_MASK) | bit;
    }

    pub const fn as_cast(self) -> bool {
        self.0 & Self::AS_CAST != 0
    }

    pub fn set_as_cast(&mut self) {
        self.0 |= Self::AS_CAST;
    }

    pub const fn instant_timing(self) -> bool {
        self.0 & Self::INSTANT_TIMING != 0
    }

    pub fn set_instant_timing(&mut self) {
        self.0 |= Self::INSTANT_TIMING;
    }

    pub const fn offspring(self) -> bool {
        self.0 & Self::OFFSPRING != 0
    }

    pub fn set_offspring(&mut self, on: bool) {
        self.0 = if on {
            self.0 | Self::OFFSPRING
        } else {
            self.0 & !Self::OFFSPRING
        };
    }

    pub const fn other_cost(self) -> bool {
        self.0 & Self::OTHER_COST != 0
    }

    pub fn set_other_cost(&mut self, on: bool) {
        self.0 = if on {
            self.0 | Self::OTHER_COST
        } else {
            self.0 & !Self::OTHER_COST
        };
    }

    pub const fn bargained(self) -> bool {
        self.0 & Self::BARGAINED != 0
    }

    pub fn set_bargained(&mut self, on: bool) {
        self.0 = if on {
            self.0 | Self::BARGAINED
        } else {
            self.0 & !Self::BARGAINED
        };
    }

    pub const fn optional_paid(self) -> bool {
        self.0 & Self::OPTIONAL_PAID != 0
    }

    pub fn set_optional_paid(&mut self, on: bool) {
        self.0 = if on {
            self.0 | Self::OPTIONAL_PAID
        } else {
            self.0 & !Self::OPTIONAL_PAID
        };
    }

    pub const fn teamwork(self) -> bool {
        self.0 & Self::TEAMWORK != 0
    }

    pub fn set_teamwork(&mut self, on: bool) {
        self.0 = if on {
            self.0 | Self::TEAMWORK
        } else {
            self.0 & !Self::TEAMWORK
        };
    }

    /// The most times a multikicker or replicate cost can be paid.
    pub const MOST_TIMES: u32 = u8::MAX as u32;

    /// How many times its replicate cost was paid (CR 702.56a).
    pub const fn replicated(self) -> u32 {
        self.2 as u32
    }

    pub fn set_replicated(&mut self, n: u32) {
        self.2 = u8::try_from(n).unwrap_or(u8::MAX);
    }

    /// How many times it was kicked with its multikicker (CR 702.33d);
    /// kept by the permanent ("for each time it was kicked").
    pub const fn kicks(self) -> u32 {
        self.1 as u32
    }

    /// "the number of times it was kicked" (CR 702.33e): the multikicker
    /// count, or with two kickers (`two`, CR 702.33f) how many of them
    /// were paid; a single kicker counts once.
    pub const fn times_kicked(self, two: bool) -> u32 {
        if two {
            self.kicks().count_ones()
        } else if self.kicks() == 0 && self.kicked() {
            1
        } else {
            self.kicks()
        }
    }

    /// Kicked `n` times with its multikicker; kicked at all if `n > 0`
    /// (CR 702.33d).
    pub fn set_kicks(&mut self, n: u32) {
        self.1 = u8::try_from(n).unwrap_or(u8::MAX);
        self.set_kicked(n > 0);
    }

    pub const fn conspired(self) -> bool {
        self.0 & Self::CONSPIRED != 0
    }

    pub fn set_conspired(&mut self, on: bool) {
        self.0 = if on {
            self.0 | Self::CONSPIRED
        } else {
            self.0 & !Self::CONSPIRED
        };
    }

    pub const fn copy(self) -> bool {
        self.0 & Self::COPY != 0
    }

    /// The cast info of a copy of a spell with this one (CR 707.10: the
    /// choices made casting it, but not cast).
    #[must_use]
    pub const fn copied(self) -> CastInfo {
        // (Also marks a copy of a card cast from exile, cipher's.)
        // It wasn't cast, so what was so "as you cast this spell" is not
        // so of it (CR 707.10).
        let controlled = if self.0 & Self::CONTROLLED != 0 {
            Self::CONTROLLED | Self::BEHELD
        } else {
            0
        };
        CastInfo(
            (self.0 & !(Self::CAST_MASK | Self::CONSPIRED | Self::AS_CAST | controlled))
                | Self::COPY,
            self.1,
            self.2,
        )
    }

    pub const fn evoked(self) -> bool {
        self.0 & Self::EVOKED != 0
    }

    pub fn set_evoked(&mut self, on: bool) {
        self.0 = if on {
            self.0 | Self::EVOKED
        } else {
            self.0 & !Self::EVOKED
        };
    }

    pub const fn bought_back(self) -> bool {
        self.0 & Self::BUYBACK != 0
    }

    pub fn set_bought_back(&mut self, on: bool) {
        self.0 = if on {
            self.0 | Self::BUYBACK
        } else {
            self.0 & !Self::BUYBACK
        };
    }

    pub const fn mode(self) -> u8 {
        let high = if self.0 & Self::MODE_HIGH != 0 { 8 } else { 0 };
        let top = if self.0 & Self::MODE_TOP != 0 { 16 } else { 0 };
        let sixth = if self.0 & Self::MODE_SIXTH != 0 {
            32
        } else {
            0
        };
        (self.0 & Self::MODE) as u8 | high | top | sixth
    }

    /// The chosen mode, 0 to 63.
    pub fn set_mode(&mut self, mode: u8) {
        debug_assert!(mode < 64, "at most sixty-four modes");
        let high = if mode & 8 != 0 { Self::MODE_HIGH } else { 0 };
        let top = if mode & 16 != 0 { Self::MODE_TOP } else { 0 };
        let sixth = if mode & 32 != 0 { Self::MODE_SIXTH } else { 0 };
        self.0 = (self.0 & !(Self::MODE | Self::MODE_HIGH | Self::MODE_TOP | Self::MODE_SIXTH))
            | (u32::from(mode) & Self::MODE)
            | high
            | top
            | sixth;
    }

    pub const fn beheld(self) -> bool {
        self.0 & Self::BEHELD != 0
    }

    pub fn set_beheld(&mut self) {
        self.0 |= Self::BEHELD;
    }

    /// Nothing was revealed, but its caster controlled such a permanent.
    pub fn set_beheld_controlled(&mut self) {
        self.0 |= Self::BEHELD | Self::CONTROLLED;
    }

    pub const fn kicked(self) -> bool {
        self.0 & Self::KICKED != 0
    }

    pub fn set_kicked(&mut self, kicked: bool) {
        self.0 = if kicked {
            self.0 | Self::KICKED
        } else {
            self.0 & !Self::KICKED
        };
    }

    pub const fn adventure(self) -> bool {
        self.0 & Self::ADVENTURE != 0
    }

    pub fn set_adventure(&mut self, adventure: bool) {
        self.0 = if adventure {
            self.0 | Self::ADVENTURE
        } else {
            self.0 & !Self::ADVENTURE
        };
    }

    pub const fn flashback(self) -> bool {
        self.0 & Self::FLASHBACK != 0
    }

    pub fn set_flashback(&mut self, flashback: bool) {
        self.0 = if flashback {
            self.0 | Self::FLASHBACK
        } else {
            self.0 & !Self::FLASHBACK
        };
    }

    /// What a permanent keeps of its spell's cast info (CR 702.33c).
    #[must_use]
    pub const fn kept_by_permanent(self) -> CastInfo {
        CastInfo(
            self.0
                & (Self::KICKED
                    | Self::EVOKED
                    | Self::OFFSPRING
                    | Self::BARGAINED
                    | Self::OPTIONAL_PAID
                    | Self::BEHELD
                    // "When this Aura enters, if you cast it during your
                    // main phase" (Sentinel's Mark).
                    | Self::AS_CAST
                    | Self::CAST_MASK),
            self.1,
            0,
        )
    }
}

/// An Arcane spell with cards spliced onto it (CR 702.47a): the cards
/// revealed from hand (and their definitions, whose effects the spell
/// has even if the cards leave the hand, CR 702.47b), and all the
/// spell's targets, its own first, then each spliced card's in order.
#[derive(Clone, Debug)]
pub struct Spliced {
    pub spell: ObjId,
    pub cards: SmallVec<[(ObjId, crate::card::CardRef); 2]>,
    pub targets: Vec<crate::card::TargetSpec>,
    /// How many of `targets` are the spell's own. A variable group among
    /// them ("X target creature cards") stands as one entry until it is
    /// chosen, then as one for each target chosen
    /// (`GameState::end_target_group`).
    pub own: usize,
}
